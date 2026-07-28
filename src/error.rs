//! ApiError -> the exact error envelope from API_CONTRACT.md.

use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;
use serde_json::{json, Value};

/// One argument-validation problem, surfaced in `details.errors`.
#[derive(Debug, Clone, Serialize)]
pub struct ArgError {
    pub path: String,
    pub message: String,
}

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("invalid arguments")]
    InvalidArgs { errors: Vec<ArgError> },

    #[error("unknown tool: {0}")]
    UnknownTool(String),

    #[error("{0}")]
    Unauthorized(String),

    /// 402. `challenge` is the x402 challenge (`x402Version` + `accepts`),
    /// merged with the error envelope so `error.code` can distinguish
    /// `payment_required` from `insufficient_credits` (per API_CONTRACT.md).
    #[error("payment required")]
    PaymentRequired {
        code: &'static str, // "payment_required" | "insufficient_credits"
        message: String,
        challenge: Value,
    },

    #[error("rate limited")]
    RateLimited,

    #[error("tool timed out after {timeout_ms} ms")]
    Timeout { timeout_ms: u64 },

    #[error("upstream error: {message}")]
    Upstream {
        message: String,
        upstream_status: Option<u16>,
        body_snippet: Option<String>,
    },

    #[error("{0}")]
    ExecutionError(String),

    #[error("payload too large (limit {limit_bytes} bytes)")]
    PayloadTooLarge { limit_bytes: usize },

    #[error("not found")]
    NotFound,

    #[error("{0}")]
    BadRequest(String),

    #[error("internal error")]
    Internal(#[from] anyhow::Error),
}

impl ApiError {
    pub fn code(&self) -> &'static str {
        match self {
            ApiError::InvalidArgs { .. } => "invalid_args",
            ApiError::UnknownTool(_) => "unknown_tool",
            ApiError::Unauthorized(_) => "unauthorized",
            ApiError::PaymentRequired { code, .. } => code,
            ApiError::RateLimited => "rate_limited",
            ApiError::Timeout { .. } => "timeout",
            ApiError::Upstream { .. } => "upstream_error",
            ApiError::ExecutionError(_) => "execution_error",
            ApiError::PayloadTooLarge { .. } => "payload_too_large",
            ApiError::NotFound => "not_found",
            ApiError::BadRequest(_) => "bad_request",
            ApiError::Internal(_) => "internal",
        }
    }

    pub fn status(&self) -> StatusCode {
        match self {
            ApiError::InvalidArgs { .. } => StatusCode::BAD_REQUEST,
            ApiError::UnknownTool(_) => StatusCode::NOT_FOUND,
            ApiError::Unauthorized(_) => StatusCode::UNAUTHORIZED,
            ApiError::PaymentRequired { .. } => StatusCode::PAYMENT_REQUIRED,
            ApiError::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            ApiError::Timeout { .. } => StatusCode::REQUEST_TIMEOUT,
            ApiError::Upstream { .. } => StatusCode::BAD_GATEWAY,
            ApiError::ExecutionError(_) => StatusCode::INTERNAL_SERVER_ERROR,
            ApiError::PayloadTooLarge { .. } => StatusCode::PAYLOAD_TOO_LARGE,
            ApiError::NotFound => StatusCode::NOT_FOUND,
            ApiError::BadRequest(_) => StatusCode::BAD_REQUEST,
            ApiError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    /// Status string for the `invocations` audit table
    /// (ok|error|invalid_args|payment_required|timeout|upstream_error).
    pub fn audit_status(&self) -> &'static str {
        match self {
            ApiError::InvalidArgs { .. } => "invalid_args",
            ApiError::PaymentRequired { .. } => "payment_required",
            ApiError::Timeout { .. } => "timeout",
            ApiError::Upstream { .. } => "upstream_error",
            _ => "error",
        }
    }

    fn details(&self) -> Value {
        match self {
            ApiError::InvalidArgs { errors } => json!({ "errors": errors }),
            ApiError::Timeout { timeout_ms } => json!({ "timeout_ms": timeout_ms }),
            ApiError::Upstream {
                upstream_status,
                body_snippet,
                ..
            } => json!({ "upstream_status": upstream_status, "body": body_snippet }),
            ApiError::PayloadTooLarge { limit_bytes } => json!({ "limit_bytes": limit_bytes }),
            _ => Value::Null,
        }
    }

    /// The error envelope body (without the x402 merge).
    pub fn envelope(&self) -> Value {
        json!({
            "ok": false,
            "error": {
                "code": self.code(),
                "message": self.to_string(),
                "details": self.details(),
            }
        })
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = self.status();
        match self {
            ApiError::PaymentRequired {
                code,
                message,
                mut challenge,
            } => {
                // x402 challenge body merged with the error envelope: agents loop on
                // `x402Version`/`accepts`; API consumers read `error.code`.
                if let Some(obj) = challenge.as_object_mut() {
                    obj.insert("ok".into(), json!(false));
                    obj.insert(
                        "error".into(),
                        json!({ "code": code, "message": message, "details": null }),
                    );
                }
                (status, Json(challenge)).into_response()
            }
            ApiError::RateLimited => {
                let mut resp = (status, Json(self.envelope())).into_response();
                resp.headers_mut()
                    .insert("retry-after", HeaderValue::from_static("1"));
                resp
            }
            ApiError::Internal(ref e) => {
                tracing::error!(error = %e, "internal error");
                (status, Json(self.envelope())).into_response()
            }
            _ => (status, Json(self.envelope())).into_response(),
        }
    }
}
