//! Router assembly + request middleware (request_id, metrics, tracing span).

pub mod credits;
pub mod invoke;
pub mod openapi;
pub mod tools;
pub mod usage;

use crate::state::AppState;
use axum::extract::{ConnectInfo, MatchedPath, Request, State};
use axum::http::HeaderValue;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::json;

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use tower_http::cors::CorsLayer;
use tracing::Instrument;

/// Request id, stashed as an extension by the middleware.
#[derive(Clone)]
pub struct RequestId(pub String);

/// Client IP, stashed as an extension (127.0.0.1 when connect info is absent,
/// e.g. in tests).
#[derive(Clone, Copy)]
pub struct ClientIp(pub IpAddr);

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/v1/health", get(health))
        .route("/v1/tools", get(tools::list))
        .route("/v1/tools/{name}", get(tools::get_tool))
        .route("/v1/tools/{name}/invoke", post(invoke::invoke_rest))
        .route("/v1/categories", get(tools::categories))
        .route("/v1/keys", post(credits::create_key))
        .route("/v1/keys/me", get(credits::me))
        .route("/v1/credits/topup", post(credits::topup))
        .route("/v1/usage", get(usage::usage))
        .route("/v1/usage/timeseries", get(usage::timeseries))
        .route("/v1/admin/stats", get(usage::admin_stats))
        .route("/openapi.json", get(openapi::serve))
        .route("/metrics", get(metrics))
        .route("/mcp", post(crate::mcp::handle).get(crate::mcp::method_not_allowed))
        .fallback(crate::portal::serve)
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            request_middleware,
        ))
        .layer(CorsLayer::permissive())
        .layer(axum::extract::DefaultBodyLimit::max(1024 * 1024))
        .with_state(state)
}

async fn request_middleware(
    State(state): State<AppState>,
    mut req: Request,
    next: Next,
) -> Response {
    let request_id = uuid::Uuid::now_v7().to_string();
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map(|m| m.as_str().to_string())
        .unwrap_or_else(|| "portal".to_string());
    let ip = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ci| ci.0.ip())
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
    req.extensions_mut().insert(RequestId(request_id.clone()));
    req.extensions_mut().insert(ClientIp(ip));
    let span = tracing::info_span!(
        "request",
        request_id = %request_id,
        method = %req.method(),
        path = %req.uri().path(),
    );
    let mut resp = next.run(req).instrument(span).await;
    state.metrics.record_http(&route, resp.status().as_u16());
    if let Ok(hv) = HeaderValue::from_str(&request_id) {
        resp.headers_mut().insert("x-request-id", hv);
    }
    resp
}

async fn health(State(state): State<AppState>) -> impl IntoResponse {
    Json(json!({
        "ok": true,
        "status": "ok",
        "version": crate::VERSION,
        "tools": state.catalog.tools.len(),
        "uptime_s": state.uptime_s(),
    }))
}

async fn metrics(State(state): State<AppState>) -> impl IntoResponse {
    let body = state.metrics.render(state.uptime_s());
    (
        [(
            axum::http::header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        body,
    )
}
