//! MCP streamable-HTTP endpoint (stateless, one JSON-RPC message per POST).

use crate::api::invoke::{run_invoke, InvokeCtx};
use crate::api::{ClientIp, RequestId};
use crate::error::ApiError;
use crate::state::AppState;
use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};

const PROTOCOL_VERSION_DEFAULT: &str = "2025-03-26";

#[derive(Deserialize, Default)]
pub struct McpQuery {
    pub key: Option<String>,
}

pub async fn method_not_allowed() -> impl IntoResponse {
    (
        StatusCode::METHOD_NOT_ALLOWED,
        Json(json!({
            "ok": false,
            "error": {
                "code": "bad_request",
                "message": "POST a single JSON-RPC message to /mcp (streamable HTTP, stateless).",
                "details": null,
            }
        })),
    )
}

fn rpc_error(id: Value, code: i64, message: &str) -> Json<Value> {
    Json(json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message },
    }))
}

fn rpc_result(id: Value, result: Value) -> Json<Value> {
    Json(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

pub async fn handle(
    State(state): State<AppState>,
    Extension(RequestId(request_id)): Extension<RequestId>,
    Extension(ClientIp(ip)): Extension<ClientIp>,
    Query(query): Query<McpQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let msg: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => {
            return rpc_error(Value::Null, -32700, &format!("parse error: {}", e)).into_response()
        }
    };
    let id = msg.get("id").cloned().unwrap_or(Value::Null);
    let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

    match method {
        "initialize" => {
            let protocol = params
                .get("protocolVersion")
                .and_then(|p| p.as_str())
                .unwrap_or(PROTOCOL_VERSION_DEFAULT);
            let session_id = uuid::Uuid::new_v4().to_string();
            let mut resp = rpc_result(
                id,
                json!({
                    "protocolVersion": protocol,
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "jackfield", "version": crate::VERSION },
                }),
            )
            .into_response();
            if let Ok(hv) = axum::http::HeaderValue::from_str(&session_id) {
                resp.headers_mut().insert("mcp-session-id", hv);
            }
            resp
        }
        "notifications/initialized" => StatusCode::ACCEPTED.into_response(),
        "ping" => rpc_result(id, json!({})).into_response(),
        "tools/list" => {
            let tools: Vec<Value> = state
                .catalog
                .tools
                .iter()
                .map(|t| {
                    let m = &t.manifest;
                    json!({
                        "name": m.name,
                        "description": format!(
                            "{} — {} (cost: {} credits)",
                            m.title, m.description, m.price_credits
                        ),
                        "inputSchema": m.params_schema,
                    })
                })
                .collect();
            rpc_result(id, json!({ "tools": tools })).into_response()
        }
        "tools/call" => {
            let name = match params.get("name").and_then(|n| n.as_str()) {
                Some(n) => n.to_string(),
                None => {
                    return rpc_error(id, -32602, "params.name is required").into_response()
                }
            };
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let mut ctx = InvokeCtx::from_parts("mcp", &headers, ip, request_id);
            // MCP also accepts the key via ?key= query parameter.
            if ctx.bearer.is_none() {
                ctx.bearer = query.key;
            }
            match run_invoke(&state, &name, arguments, &ctx).await {
                Ok(success) => {
                    let pretty = serde_json::to_string_pretty(&success.result)
                        .unwrap_or_else(|_| success.result.to_string());
                    rpc_result(
                        id,
                        json!({
                            "content": [ { "type": "text", "text": pretty } ],
                            "isError": false,
                        }),
                    )
                    .into_response()
                }
                Err(err) => {
                    let text = error_text(&err);
                    rpc_result(
                        id,
                        json!({
                            "content": [ { "type": "text", "text": text } ],
                            "isError": true,
                        }),
                    )
                    .into_response()
                }
            }
        }
        "" => rpc_error(id, -32600, "missing method").into_response(),
        other => rpc_error(id, -32601, &format!("method not found: {}", other)).into_response(),
    }
}

fn error_text(err: &ApiError) -> String {
    match err {
        ApiError::PaymentRequired { code, message, .. } if *code == "insufficient_credits" => {
            format!(
                "insufficient_credits: {} Top up: POST /v1/credits/topup with your key and {{\"credits\": 1000}} (dev mode: add \"dev\": true), or pay per call via the X-PAYMENT header (x402, USDC on Solana).",
                message
            )
        }
        ApiError::PaymentRequired { message, .. } => {
            format!(
                "payment_required: {} Provide 'Authorization: Bearer <jf_sk_ key>' (create one: POST /v1/keys) or pay per call via the X-PAYMENT header (x402).",
                message
            )
        }
        ApiError::InvalidArgs { errors } => {
            let details: Vec<String> = errors
                .iter()
                .map(|e| format!("{}: {}", if e.path.is_empty() { "/" } else { &e.path }, e.message))
                .collect();
            format!("invalid_args: {}", details.join("; "))
        }
        other => format!("{}: {}", other.code(), other),
    }
}
