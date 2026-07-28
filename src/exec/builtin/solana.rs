//! solana family: solana_rpc (op-fanout over JSON-RPC), address validation,
//! lamports conversion. (solana_keygen manifests reuse the ed25519_keygen handler.)

use super::{arg_f64, arg_str};
use crate::exec::http::substitute_json_template;
use crate::exec::ExecError;
use crate::state::AppState;
use serde_json::{json, Map, Value};

const LAMPORTS_PER_SOL: f64 = 1_000_000_000.0;

/// POST to JF_RPC_URL with the config's method and templated params.
/// Result: the RPC `result` field verbatim -> `{ "result": ... }`.
pub async fn rpc(state: &AppState, config: &Value, args: &Value) -> Result<Value, ExecError> {
    let method = config
        .get("method")
        .and_then(|v| v.as_str())
        .ok_or_else(|| ExecError::Internal("solana_rpc config missing method".into()))?;
    let empty = Map::new();
    let args_map = args.as_object().unwrap_or(&empty);
    let params = match config.get("params") {
        Some(tpl) if !tpl.is_null() => substitute_json_template(tpl, args_map)
            .map_err(ExecError::execution)?
            .unwrap_or_else(|| json!([])),
        _ => json!([]),
    };
    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": method,
        "params": params,
    });
    let resp = state
        .http
        .post(&state.config.rpc_url)
        .json(&body)
        .send()
        .await
        .map_err(|e| ExecError::Upstream {
            status: None,
            message: format!("solana rpc request failed: {}", e),
            body_snippet: None,
        })?;
    let status = resp.status().as_u16();
    let payload: Value = resp.json().await.map_err(|e| ExecError::Upstream {
        status: Some(status),
        message: format!("solana rpc returned non-JSON: {}", e),
        body_snippet: None,
    })?;
    if let Some(err) = payload.get("error").filter(|e| !e.is_null()) {
        let code = err.get("code").and_then(|c| c.as_i64()).unwrap_or(0);
        let message = err
            .get("message")
            .and_then(|m| m.as_str())
            .unwrap_or("unknown RPC error");
        return Err(ExecError::Upstream {
            status: Some(status),
            message: format!("RPC error {}: {}", code, message),
            body_snippet: Some(err.to_string()),
        });
    }
    Ok(json!({ "result": payload.get("result").cloned().unwrap_or(Value::Null) }))
}

pub fn address_validate(args: &Value) -> Result<Value, ExecError> {
    let address = arg_str(args, "address")?.trim();
    match bs58::decode(address).into_vec() {
        Ok(bytes) => {
            let length_ok = bytes.len() == 32;
            let on_curve = if length_ok {
                let arr: [u8; 32] = bytes.as_slice().try_into().expect("len checked");
                // Decompression succeeds only for points on the ed25519 curve.
                json!(ed25519_dalek::VerifyingKey::from_bytes(&arr).is_ok())
            } else {
                Value::Null
            };
            Ok(json!({
                "valid_base58": true,
                "length_ok": length_ok,
                "on_curve": on_curve,
            }))
        }
        Err(_) => Ok(json!({
            "valid_base58": false,
            "length_ok": false,
            "on_curve": Value::Null,
        })),
    }
}

pub fn lamports_convert(args: &Value) -> Result<Value, ExecError> {
    let value = arg_f64(args, "value")?;
    let direction = arg_str(args, "direction")?;
    let result = match direction {
        "sol_to_lamports" => (value * LAMPORTS_PER_SOL).round(),
        "lamports_to_sol" => value / LAMPORTS_PER_SOL,
        other => {
            return Err(ExecError::execution(format!(
                "direction must be 'sol_to_lamports' or 'lamports_to_sol', got '{}'",
                other
            )))
        }
    };
    Ok(json!({ "result": result }))
}
