//! x402 (HTTP 402) machinery: challenge builder, X-PAYMENT decoding,
//! facilitator client, and the honest dev facilitator.

use crate::state::AppState;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde_json::{json, Value};

/// USDC mint on Solana mainnet (6 decimals) — per API_CONTRACT.md.
pub const USDC_ASSET: &str = "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v";

/// price_credits -> USDC atomic units (6 decimals): 1 USDC = 10_000 credits,
/// so 1 credit = 100 atomic units.
pub fn credits_to_usdc_atomic(credits: u64) -> u64 {
    credits * 100
}

/// "500" atomic -> "0.0005" for human-facing strings.
pub fn usdc_display(atomic: u64) -> String {
    let whole = atomic / 1_000_000;
    let frac = atomic % 1_000_000;
    if frac == 0 {
        return whole.to_string();
    }
    let s = format!("{}.{:06}", whole, frac);
    s.trim_end_matches('0').to_string()
}

/// The single `accepts` entry (also the paymentRequirements sent to the facilitator).
pub fn build_requirements(
    state: &AppState,
    price_credits: u64,
    resource: &str,
    description: &str,
) -> Value {
    let atomic = credits_to_usdc_atomic(price_credits);
    json!({
        "scheme": "exact",
        "network": state.config.network,
        "maxAmountRequired": atomic.to_string(),
        "resource": resource,
        "description": description,
        "mimeType": "application/json",
        "payTo": state.config.payto,
        "asset": USDC_ASSET,
        "maxTimeoutSeconds": 60,
        "extra": { "decimals": 6, "pricing": "1 USDC = 10000 credits" },
    })
}

/// The x402 challenge body (merged with the error envelope in error.rs).
pub fn challenge_body(
    state: &AppState,
    price_credits: u64,
    resource: &str,
    description: &str,
) -> Value {
    json!({
        "x402Version": 1,
        "accepts": [build_requirements(state, price_credits, resource, description)],
    })
}

pub fn payment_required_message(price_credits: u64) -> String {
    format!(
        "Payment required: {} USDC",
        usdc_display(credits_to_usdc_atomic(price_credits))
    )
}

#[derive(Debug, Clone)]
pub struct DecodedPayment {
    pub raw: Value,
    pub scheme: String,
    pub network: String,
    pub payload: Value,
}

pub fn decode_payment(header: &str) -> Result<DecodedPayment, String> {
    let bytes = B64
        .decode(header.trim())
        .map_err(|_| "X-PAYMENT is not valid base64".to_string())?;
    let raw: Value =
        serde_json::from_slice(&bytes).map_err(|_| "X-PAYMENT is not valid JSON".to_string())?;
    let version = raw.get("x402Version").and_then(|v| v.as_i64()).unwrap_or(0);
    if version != 1 {
        return Err(format!("unsupported x402Version {}", version));
    }
    let scheme = raw
        .get("scheme")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let network = raw
        .get("network")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let payload = raw.get("payload").cloned().unwrap_or(Value::Null);
    Ok(DecodedPayment {
        raw,
        scheme,
        network,
        payload,
    })
}

/// Verify a payment. Uses the configured facilitator when set; otherwise, in
/// dev mode, the built-in dev facilitator (payload.devToken must match the
/// boot-printed dev pay token).
pub async fn verify(
    state: &AppState,
    payment: &DecodedPayment,
    requirements: &Value,
) -> Result<(), String> {
    if let Some(base) = &state.config.facilitator_url {
        let url = format!("{}/verify", base.trim_end_matches('/'));
        let body = json!({
            "paymentPayload": payment.raw,
            "paymentRequirements": requirements,
        });
        let resp = state
            .http
            .post(&url)
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("facilitator verify failed: {}", e))?;
        let v: Value = resp
            .json()
            .await
            .map_err(|e| format!("facilitator verify returned non-JSON: {}", e))?;
        if v.get("isValid").and_then(|b| b.as_bool()).unwrap_or(false) {
            Ok(())
        } else {
            let reason = v
                .get("invalidReason")
                .and_then(|r| r.as_str())
                .unwrap_or("facilitator rejected the payment");
            Err(reason.to_string())
        }
    } else if state.config.dev_mode {
        // Dev facilitator: honest local loop for demoing 402 -> pay -> 200.
        if payment.scheme != "exact" {
            return Err(format!("scheme must be 'exact', got '{}'", payment.scheme));
        }
        let token = payment
            .payload
            .get("devToken")
            .and_then(|t| t.as_str())
            .unwrap_or_default();
        if token == state.config.dev_pay_token {
            Ok(())
        } else {
            Err("devToken does not match the dev pay token printed at boot".to_string())
        }
    } else {
        Err("no payment facilitator configured (set JF_FACILITATOR_URL)".to_string())
    }
}

/// Settle after successful execution. Returns the settle result JSON
/// (encoded into the X-PAYMENT-RESPONSE header by the caller).
pub async fn settle(
    state: &AppState,
    payment: &DecodedPayment,
    requirements: &Value,
) -> Result<Value, String> {
    if let Some(base) = &state.config.facilitator_url {
        let url = format!("{}/settle", base.trim_end_matches('/'));
        let body = json!({
            "paymentPayload": payment.raw,
            "paymentRequirements": requirements,
        });
        let resp = state
            .http
            .post(&url)
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("facilitator settle failed: {}", e))?;
        resp.json()
            .await
            .map_err(|e| format!("facilitator settle returned non-JSON: {}", e))
    } else if state.config.dev_mode {
        Ok(json!({
            "success": true,
            "transaction": format!("dev-{}", uuid::Uuid::new_v4()),
            "network": payment.network,
        }))
    } else {
        Err("no payment facilitator configured".to_string())
    }
}

pub fn encode_payment_response(settle_result: &Value) -> String {
    B64.encode(settle_result.to_string())
}
