//! The invoke pipeline, shared by REST and MCP:
//! resolve -> authn -> rate limit -> validate args -> billing gate ->
//! execute (timeout) -> charge/refund -> audit + metrics -> envelope.

use crate::api::{ClientIp, RequestId};
use crate::billing::{self, x402};
use crate::error::{ApiError, ArgError};
use crate::exec::{self, ExecError};
use crate::obs::{write_audit, write_payment, AuditRow};
use crate::ratelimit;
use crate::state::AppState;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde_json::{json, Map, Value};
use std::net::IpAddr;
use std::time::Instant;

pub const ARGS_LIMIT_BYTES: usize = 64 * 1024;
pub const RESULT_CAP_BYTES: usize = 256 * 1024;

pub struct InvokeCtx {
    pub source: &'static str, // "rest" | "mcp"
    pub bearer: Option<String>,
    pub payment_header: Option<String>,
    pub ip: IpAddr,
    pub base_url: String,
    pub request_id: String,
}

impl InvokeCtx {
    pub fn from_parts(
        source: &'static str,
        headers: &HeaderMap,
        ip: IpAddr,
        request_id: String,
    ) -> InvokeCtx {
        let bearer = headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .map(|v| v.trim().to_string());
        let payment_header = headers
            .get("x-payment")
            .and_then(|v| v.to_str().ok())
            .map(|v| v.to_string());
        let scheme = headers
            .get("x-forwarded-proto")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("http");
        let host = headers
            .get(axum::http::header::HOST)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("localhost:8402");
        InvokeCtx {
            source,
            bearer,
            payment_header,
            ip,
            base_url: format!("{}://{}", scheme, host),
            request_id,
        }
    }
}

pub struct InvokeSuccess {
    pub result: Value,
    pub credits_micro: i64,
    pub latency_ms: u64,
    pub request_id: String,
    pub payment_response_b64: Option<String>,
}

enum PayMode {
    Key { key_id: String },
    X402 {
        payment: x402::DecodedPayment,
        requirements: Value,
    },
}

fn map_exec_error(e: ExecError, timeout_ms: u64) -> ApiError {
    match e {
        ExecError::Timeout => ApiError::Timeout { timeout_ms },
        ExecError::Upstream {
            status,
            message,
            body_snippet,
        } => ApiError::Upstream {
            message,
            upstream_status: status,
            body_snippet,
        },
        ExecError::Execution(msg) => ApiError::ExecutionError(msg),
        ExecError::Internal(msg) => ApiError::Internal(anyhow::anyhow!(msg)),
    }
}

/// Run the whole pipeline. Every terminal outcome (past tool resolution)
/// writes an audit row and bumps metrics.
pub async fn run_invoke(
    state: &AppState,
    tool_name: &str,
    args: Value,
    ctx: &InvokeCtx,
) -> Result<InvokeSuccess, ApiError> {
    let start = Instant::now();
    let tool = state
        .catalog
        .by_name
        .get(tool_name)
        .cloned()
        .ok_or_else(|| ApiError::UnknownTool(tool_name.to_string()))?;
    let manifest = &tool.manifest;
    let args_bytes = serde_json::to_vec(&args).map(|v| v.len()).unwrap_or(0);

    struct Auditor<'a> {
        state: &'a AppState,
        tool_name: &'a str,
        args_bytes: usize,
        source: &'static str,
        request_id: &'a str,
        start: Instant,
    }
    impl Auditor<'_> {
        async fn finish_err(&self, key_id: Option<&str>, err: ApiError, charged: i64) -> ApiError {
            let latency_ms = self.start.elapsed().as_millis() as u64;
            let status = err.audit_status();
            write_audit(
                &self.state.db,
                &AuditRow {
                    key_id,
                    tool: self.tool_name,
                    status,
                    http_status: err.status().as_u16(),
                    credits_micro: charged,
                    latency_ms,
                    error_code: Some(err.code()),
                    source: self.source,
                    args_bytes: self.args_bytes,
                    result_bytes: 0,
                    request_id: self.request_id,
                },
            )
            .await;
            self.state.metrics.record_invocation(
                self.tool_name,
                status,
                latency_ms as f64,
                charged.max(0) as u64,
            );
            err
        }
    }
    let auditor = Auditor {
        state,
        tool_name,
        args_bytes,
        source: ctx.source,
        request_id: &ctx.request_id,
        start,
    };

    if args_bytes > ARGS_LIMIT_BYTES {
        return Err(auditor.finish_err(
            None,
            ApiError::PayloadTooLarge {
                limit_bytes: ARGS_LIMIT_BYTES,
            },
            0,
        ).await);
    }

    // authn: Bearer key (if provided it must be valid)
    let mut key: Option<billing::ApiKeyRecord> = None;
    if let Some(bearer) = &ctx.bearer {
        match billing::lookup_key(&state.db, bearer).await {
            Ok(Some(k)) => key = Some(k),
            Ok(None) => {
                return Err(auditor.finish_err(
                    None,
                    ApiError::Unauthorized("unknown or malformed API key".into()),
                    0,
                ).await)
            }
            Err(e) => return Err(auditor.finish_err(None, ApiError::Internal(e), 0).await),
        }
    }

    // rate limit: per key, else per IP
    let allowed = match &key {
        Some(k) => state.rate.check(
            &format!("k:{}", k.id),
            ratelimit::KEY_RATE,
            ratelimit::KEY_BURST,
        ),
        None => state.rate.check(
            &format!("ip:{}", ctx.ip),
            ratelimit::ANON_RATE,
            ratelimit::ANON_BURST,
        ),
    };
    let key_id_owned = key.as_ref().map(|k| k.id.clone());
    let key_id = key_id_owned.as_deref();
    if !allowed {
        return Err(auditor.finish_err(key_id, ApiError::RateLimited, 0).await);
    }

    // validate args against the manifest schema; collect all errors
    let errors: Vec<ArgError> = tool
        .validator
        .iter_errors(&args)
        .map(|e| ArgError {
            path: e.instance_path.to_string(),
            message: e.to_string(),
        })
        .collect();
    if !errors.is_empty() {
        return Err(auditor.finish_err(key_id, ApiError::InvalidArgs { errors }, 0).await);
    }

    // billing gate
    let price_micro = manifest.price_credits as i64 * billing::MICRO_PER_CREDIT;
    let resource = format!("{}/v1/tools/{}/invoke", ctx.base_url, tool_name);
    let description = format!("Invoke {} ({} credits)", tool_name, manifest.price_credits);
    let challenge = || x402::challenge_body(state, manifest.price_credits, &resource, &description);

    let pay_mode: PayMode = if let Some(k) = &key {
        match billing::charge(&state.db, &k.id, price_micro, tool_name, &ctx.request_id).await {
            Ok(true) => PayMode::Key { key_id: k.id.clone() },
            Ok(false) => {
                return Err(auditor.finish_err(
                    key_id,
                    ApiError::PaymentRequired {
                        code: "insufficient_credits",
                        message: format!(
                            "Insufficient credits: balance {} µcr, need {} µcr. Top up via POST /v1/credits/topup or pay per call via x402.",
                            k.balance_micro, price_micro
                        ),
                        challenge: challenge(),
                    },
                    0,
                ).await)
            }
            Err(e) => return Err(auditor.finish_err(key_id, ApiError::Internal(e), 0).await),
        }
    } else if let Some(header) = &ctx.payment_header {
        let requirements =
            x402::build_requirements(state, manifest.price_credits, &resource, &description);
        let payment = match x402::decode_payment(header) {
            Ok(p) => p,
            Err(reason) => {
                state.metrics.record_payment("unknown", "invalid");
                return Err(auditor.finish_err(
                    None,
                    ApiError::PaymentRequired {
                        code: "payment_required",
                        message: format!("invalid payment: {}", reason),
                        challenge: challenge(),
                    },
                    0,
                ).await);
            }
        };
        match x402::verify(state, &payment, &requirements).await {
            Ok(()) => {
                state.metrics.record_payment(&payment.network, "verified");
                PayMode::X402 {
                    payment,
                    requirements,
                }
            }
            Err(reason) => {
                state.metrics.record_payment(&payment.network, "invalid");
                write_payment(&state.db, &payment.network, "invalid", "0", None, &resource).await;
                return Err(auditor.finish_err(
                    None,
                    ApiError::PaymentRequired {
                        code: "payment_required",
                        message: format!("invalid payment: {}", reason),
                        challenge: challenge(),
                    },
                    0,
                ).await);
            }
        }
    } else {
        return Err(auditor.finish_err(
            None,
            ApiError::PaymentRequired {
                code: "payment_required",
                message: x402::payment_required_message(manifest.price_credits),
                challenge: challenge(),
            },
            0,
        ).await);
    };

    // execute (timeout enforced inside)
    let exec_result = exec::execute_tool(state, &tool, &args).await;
    let latency_ms = start.elapsed().as_millis() as u64;

    match exec_result {
        Ok(result) => {
            // Tier-0 output cap: 256 KiB, truncate + flag.
            let serialized = serde_json::to_string(&result).unwrap_or_default();
            let result_bytes = serialized.len();
            let result = if result_bytes > RESULT_CAP_BYTES {
                let (prefix, _) =
                    crate::exec::builtin::truncate_str(&serialized, RESULT_CAP_BYTES);
                json!({ "truncated": true, "result_text": prefix })
            } else {
                result
            };

            // x402: settle after successful execution.
            let mut payment_response_b64 = None;
            if let PayMode::X402 {
                payment,
                requirements,
            } = &pay_mode
            {
                let atomic = x402::credits_to_usdc_atomic(manifest.price_credits).to_string();
                match x402::settle(state, payment, requirements).await {
                    Ok(settle_result) => {
                        let tx = settle_result
                            .get("transaction")
                            .and_then(|t| t.as_str())
                            .map(|s| s.to_string());
                        let ok = settle_result
                            .get("success")
                            .and_then(|b| b.as_bool())
                            .unwrap_or(false);
                        let outcome = if ok { "settled" } else { "settle_failed" };
                        state.metrics.record_payment(&payment.network, outcome);
                        write_payment(
                            &state.db,
                            &payment.network,
                            outcome,
                            &atomic,
                            tx.as_deref(),
                            &resource,
                        )
                        .await;
                        payment_response_b64 =
                            Some(x402::encode_payment_response(&settle_result));
                    }
                    Err(reason) => {
                        state.metrics.record_payment(&payment.network, "settle_failed");
                        write_payment(&state.db, &payment.network, "settle_failed", &atomic, None, &resource).await;
                        payment_response_b64 = Some(x402::encode_payment_response(&json!({
                            "success": false,
                            "error": reason,
                        })));
                    }
                }
            }

            write_audit(
                &state.db,
                &AuditRow {
                    key_id,
                    tool: tool_name,
                    status: "ok",
                    http_status: 200,
                    credits_micro: price_micro,
                    latency_ms,
                    error_code: None,
                    source: ctx.source,
                    args_bytes,
                    result_bytes,
                    request_id: &ctx.request_id,
                },
            )
            .await;
            state
                .metrics
                .record_invocation(tool_name, "ok", latency_ms as f64, price_micro as u64);
            Ok(InvokeSuccess {
                result,
                credits_micro: price_micro,
                latency_ms,
                request_id: ctx.request_id.clone(),
                payment_response_b64,
            })
        }
        Err(e) => {
            // Refund the reservation; the caller pays nothing for failures.
            if let PayMode::Key { key_id } = &pay_mode {
                if let Err(re) =
                    billing::refund(&state.db, key_id, price_micro, tool_name, &ctx.request_id).await
                {
                    tracing::error!(error = %re, key_id = %key_id, "refund failed");
                }
            }
            Err(auditor.finish_err(key_id, map_exec_error(e, manifest.timeout_ms), 0).await)
        }
    }
}

/// POST /v1/tools/{name}/invoke
pub async fn invoke_rest(
    State(state): State<AppState>,
    Path(name): Path<String>,
    Extension(RequestId(request_id)): Extension<RequestId>,
    Extension(ClientIp(ip)): Extension<ClientIp>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    if body.len() > ARGS_LIMIT_BYTES {
        return Err(ApiError::PayloadTooLarge {
            limit_bytes: ARGS_LIMIT_BYTES,
        });
    }
    let args: Value = if body.is_empty() {
        json!({})
    } else {
        let parsed: Value = serde_json::from_slice(&body)
            .map_err(|e| ApiError::BadRequest(format!("request body is not valid JSON: {}", e)))?;
        match parsed.get("args") {
            Some(a) if a.is_object() => a.clone(),
            Some(Value::Null) | None => Value::Object(Map::new()),
            Some(_) => {
                return Err(ApiError::BadRequest("'args' must be a JSON object".into()))
            }
        }
    };
    let ctx = InvokeCtx::from_parts("rest", &headers, ip, request_id);
    let success = run_invoke(&state, &name, args, &ctx).await?;

    let envelope = json!({
        "ok": true,
        "result": success.result,
        "usage": {
            "credits": success.credits_micro as f64 / billing::MICRO_PER_CREDIT as f64,
            "credits_micro": success.credits_micro,
            "latency_ms": success.latency_ms,
            "request_id": success.request_id,
        }
    });
    let mut resp = (StatusCode::OK, Json(envelope)).into_response();
    if let Ok(hv) = HeaderValue::from_str(&success.credits_micro.to_string()) {
        resp.headers_mut().insert("x-credits-charged", hv);
    }
    if let Some(pr) = &success.payment_response_b64 {
        if let Ok(hv) = HeaderValue::from_str(pr) {
            resp.headers_mut().insert("x-payment-response", hv);
        }
    }
    Ok(resp)
}
