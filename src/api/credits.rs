//! /v1/keys, /v1/keys/me, /v1/credits/topup.

use crate::billing::{self, x402};
use crate::error::ApiError;
use crate::state::AppState;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

fn bearer(headers: &HeaderMap) -> Option<String> {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(|v| v.trim().to_string())
}

fn base_url(headers: &HeaderMap) -> String {
    let scheme = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("http");
    let host = headers
        .get(axum::http::header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("localhost:8402");
    format!("{}://{}", scheme, host)
}

async fn require_key(state: &AppState, headers: &HeaderMap) -> Result<billing::ApiKeyRecord, ApiError> {
    let token = bearer(headers)
        .ok_or_else(|| ApiError::Unauthorized("missing Authorization: Bearer <key>".into()))?;
    billing::lookup_key(&state.db, &token)
        .await
        .map_err(ApiError::Internal)?
        .ok_or_else(|| ApiError::Unauthorized("unknown or malformed API key".into()))
}

/// POST /v1/keys — open in dev mode, else admin token required.
pub async fn create_key(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Option<Json<Value>>,
) -> Result<Response, ApiError> {
    if !state.config.dev_mode {
        let token = bearer(&headers)
            .ok_or_else(|| ApiError::Unauthorized("admin token required".into()))?;
        if token != state.config.admin_token {
            return Err(ApiError::Unauthorized("admin token required".into()));
        }
    }
    let label = body
        .as_ref()
        .and_then(|Json(v)| v.get("label"))
        .and_then(|l| l.as_str())
        .unwrap_or("unnamed")
        .to_string();
    let (plaintext, record) = billing::create_key(&state.db, &label).await.map_err(ApiError::Internal)?;
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "ok": true,
            "key": plaintext,
            "key_id": record.id,
            "label": record.label,
            "balance_micro": record.balance_micro,
        })),
    )
        .into_response())
}

/// GET /v1/keys/me
pub async fn me(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let key = require_key(&state, &headers).await?;
    let (invocations, spent) =
        billing::key_totals(&state.db, &key.id).await.map_err(ApiError::Internal)?;
    Ok(Json(json!({
        "ok": true,
        "key_id": key.id,
        "label": key.label,
        "key_prefix": key.key_prefix,
        "balance_micro": key.balance_micro,
        "balance_credits": key.balance_micro as f64 / billing::MICRO_PER_CREDIT as f64,
        "created_at": crate::db::fmt_ts(key.created_at),
        "totals": {
            "invocations": invocations,
            "credits_spent_micro": spent,
        }
    })))
}

/// POST /v1/credits/topup
pub async fn topup(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Option<Json<Value>>,
) -> Result<Response, ApiError> {
    let key = require_key(&state, &headers).await?;
    let body = body.map(|Json(v)| v).unwrap_or_else(|| json!({}));
    let credits = body
        .get("credits")
        .and_then(|c| c.as_i64())
        .ok_or_else(|| ApiError::BadRequest("'credits' must be a positive integer".into()))?;
    if credits < 1 || credits > 100_000_000 {
        return Err(ApiError::BadRequest(
            "'credits' must be in 1..=100000000".into(),
        ));
    }
    let credited_micro = credits * billing::MICRO_PER_CREDIT;
    let resource = format!("{}/v1/credits/topup", base_url(&headers));
    let description = format!("Top up {} credits", credits);

    // Dev instant grant.
    let dev_flag = body.get("dev").and_then(|d| d.as_bool()).unwrap_or(false);
    if dev_flag {
        if !state.config.dev_mode {
            return Err(ApiError::BadRequest(
                "dev topup is only available in dev mode".into(),
            ));
        }
        let balance = billing::credit(&state.db, &key.id, credited_micro, "topup", "dev topup")
            .await
            .map_err(ApiError::Internal)?;
        state.metrics.record_payment("dev", "settled");
        crate::obs::write_payment(&state.db, "dev", "settled", &x402::credits_to_usdc_atomic(credits as u64).to_string(), Some("dev"), &resource).await;
        return Ok(Json(json!({
            "ok": true,
            "credited_micro": credited_micro,
            "balance_micro": balance,
            "receipt": { "network": "dev", "tx": "dev", "settled": true },
        }))
        .into_response());
    }

    let payment_header = headers
        .get("x-payment")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let requirements =
        x402::build_requirements(&state, credits as u64, &resource, &description);
    let challenge = x402::challenge_body(&state, credits as u64, &resource, &description);

    let header = match payment_header {
        Some(h) => h,
        None => {
            return Err(ApiError::PaymentRequired {
                code: "payment_required",
                message: x402::payment_required_message(credits as u64),
                challenge,
            })
        }
    };
    let payment = x402::decode_payment(&header).map_err(|reason| ApiError::PaymentRequired {
        code: "payment_required",
        message: format!("invalid payment: {}", reason),
        challenge: challenge.clone(),
    })?;
    x402::verify(&state, &payment, &requirements)
        .await
        .map_err(|reason| {
            state.metrics.record_payment(&payment.network, "invalid");
            ApiError::PaymentRequired {
                code: "payment_required",
                message: format!("invalid payment: {}", reason),
                challenge: challenge.clone(),
            }
        })?;
    let settle_result = x402::settle(&state, &payment, &requirements)
        .await
        .map_err(|reason| ApiError::PaymentRequired {
            code: "payment_required",
            message: format!("invalid payment: settle failed: {}", reason),
            challenge: challenge.clone(),
        })?;
    let settled = settle_result
        .get("success")
        .and_then(|b| b.as_bool())
        .unwrap_or(false);
    let tx = settle_result
        .get("transaction")
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .to_string();
    let atomic = x402::credits_to_usdc_atomic(credits as u64).to_string();
    let outcome = if settled { "settled" } else { "settle_failed" };
    state.metrics.record_payment(&payment.network, outcome);
    crate::obs::write_payment(&state.db, &payment.network, outcome, &atomic, Some(&tx), &resource).await;
    if !settled {
        return Err(ApiError::PaymentRequired {
            code: "payment_required",
            message: "invalid payment: settlement did not succeed".into(),
            challenge,
        });
    }
    let balance = billing::credit(&state.db, &key.id, credited_micro, "topup", "x402 topup")
        .await
        .map_err(ApiError::Internal)?;
    let mut resp = Json(json!({
        "ok": true,
        "credited_micro": credited_micro,
        "balance_micro": balance,
        "receipt": { "network": payment.network, "tx": tx, "settled": settled },
    }))
    .into_response();
    if let Ok(hv) = axum::http::HeaderValue::from_str(&x402::encode_payment_response(&settle_result)) {
        resp.headers_mut().insert("x-payment-response", hv);
    }
    Ok(resp)
}
