//! OpenAPI 3.1 generated from the catalog at startup, cached as a string.

use crate::catalog::Catalog;
use crate::config::Config;
use crate::state::AppState;
use axum::extract::State;
use axum::response::IntoResponse;
use serde_json::{json, Map};

pub fn generate(_config: &Config, catalog: &Catalog) -> String {
    let error_envelope = json!({
        "type": "object",
        "properties": {
            "ok": { "type": "boolean", "const": false },
            "error": {
                "type": "object",
                "properties": {
                    "code": { "type": "string" },
                    "message": { "type": "string" },
                    "details": {}
                }
            }
        }
    });
    let success_envelope = json!({
        "type": "object",
        "properties": {
            "ok": { "type": "boolean", "const": true },
            "result": {},
            "usage": {
                "type": "object",
                "properties": {
                    "credits": { "type": "number" },
                    "credits_micro": { "type": "integer" },
                    "latency_ms": { "type": "integer" },
                    "request_id": { "type": "string" }
                }
            }
        }
    });

    let mut paths = Map::new();
    paths.insert(
        "/v1/health".into(),
        json!({ "get": {
            "operationId": "health",
            "summary": "Service health",
            "responses": { "200": { "description": "Health, version, tool count, uptime." } }
        }}),
    );
    paths.insert(
        "/v1/tools".into(),
        json!({ "get": {
            "operationId": "list_tools",
            "summary": "List tools",
            "parameters": [
                { "name": "q", "in": "query", "schema": { "type": "string" }, "description": "Substring match on name/title/description/tags." },
                { "name": "category", "in": "query", "schema": { "type": "string" } },
                { "name": "limit", "in": "query", "schema": { "type": "integer", "maximum": 500, "default": 500 } },
                { "name": "offset", "in": "query", "schema": { "type": "integer", "default": 0 } }
            ],
            "responses": { "200": { "description": "Tool summaries." } }
        }}),
    );
    paths.insert(
        "/v1/tools/{name}".into(),
        json!({ "get": {
            "operationId": "get_tool",
            "summary": "Tool detail (params schema, examples, pricing)",
            "parameters": [ { "name": "name", "in": "path", "required": true, "schema": { "type": "string" } } ],
            "responses": {
                "200": { "description": "Tool detail." },
                "404": { "description": "unknown_tool", "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Error" } } } }
            }
        }}),
    );
    paths.insert(
        "/v1/categories".into(),
        json!({ "get": {
            "operationId": "list_categories",
            "summary": "Categories with tool counts",
            "responses": { "200": { "description": "Categories sorted by name." } }
        }}),
    );
    paths.insert(
        "/v1/keys".into(),
        json!({ "post": {
            "operationId": "create_key",
            "summary": "Create an API key (dev mode: open; else admin token)",
            "requestBody": { "content": { "application/json": { "schema": {
                "type": "object", "properties": { "label": { "type": "string" } }
            } } } },
            "responses": { "201": { "description": "Plaintext key, shown once." } }
        }}),
    );
    paths.insert(
        "/v1/keys/me".into(),
        json!({ "get": {
            "operationId": "key_me",
            "summary": "Key info + totals",
            "security": [ { "bearer": [] } ],
            "responses": { "200": { "description": "Key info." }, "401": { "description": "unauthorized" } }
        }}),
    );
    paths.insert(
        "/v1/credits/topup".into(),
        json!({ "post": {
            "operationId": "topup",
            "summary": "Top up credits (x402, or dev grant in dev mode)",
            "security": [ { "bearer": [] } ],
            "requestBody": { "content": { "application/json": { "schema": {
                "type": "object",
                "properties": { "credits": { "type": "integer", "minimum": 1 }, "dev": { "type": "boolean" } },
                "required": ["credits"]
            } } } },
            "responses": {
                "200": { "description": "Credited." },
                "402": { "description": "x402 challenge — pay and retry with X-PAYMENT." }
            }
        }}),
    );
    paths.insert(
        "/v1/usage".into(),
        json!({ "get": {
            "operationId": "usage",
            "summary": "Recent invocations + summary",
            "security": [ { "bearer": [] } ],
            "parameters": [
                { "name": "limit", "in": "query", "schema": { "type": "integer", "default": 50 } },
                { "name": "since", "in": "query", "schema": { "type": "string", "format": "date-time" } }
            ],
            "responses": { "200": { "description": "Usage." } }
        }}),
    );
    paths.insert(
        "/v1/usage/timeseries".into(),
        json!({ "get": {
            "operationId": "usage_timeseries",
            "summary": "Hourly invocation buckets (zero-filled)",
            "security": [ { "bearer": [] } ],
            "parameters": [ { "name": "hours", "in": "query", "schema": { "type": "integer", "default": 24 } } ],
            "responses": { "200": { "description": "Timeseries points." } }
        }}),
    );

    for tool in &catalog.tools {
        let m = &tool.manifest;
        let path = format!("/v1/tools/{}/invoke", m.name);
        let op = json!({ "post": {
            "operationId": format!("invoke_{}", m.name),
            "summary": m.title,
            "description": format!("{} (cost: {} credits)", m.description, m.price_credits),
            "tags": [m.category],
            "requestBody": {
                "required": true,
                "content": { "application/json": { "schema": {
                    "type": "object",
                    "properties": { "args": m.params_schema },
                    "required": ["args"]
                } } }
            },
            "responses": {
                "200": { "description": "Success envelope.", "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Success" } } } },
                "400": { "description": "invalid_args", "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Error" } } } },
                "402": { "description": "Payment required — x402 challenge body." },
                "408": { "description": "timeout" },
                "429": { "description": "rate_limited" },
                "502": { "description": "upstream_error" }
            }
        }});
        paths.insert(path, op);
    }

    let doc = json!({
        "openapi": "3.1.0",
        "info": {
            "title": "jackfield",
            "version": crate::VERSION,
            "description": "jackfield — the patchbay for AI agents. Jack in once. Reach every tool. One HTTPS endpoint (REST or MCP) routing to a metered tool catalog; pay with prepaid credits or per call in USDC over x402.",
            "contact": { "url": "https://jackfield.dev" }
        },
        "servers": [ { "url": "/" } ],
        "paths": paths,
        "components": {
            "schemas": {
                "Error": error_envelope,
                "Success": success_envelope
            },
            "securitySchemes": {
                "bearer": { "type": "http", "scheme": "bearer", "description": "API key: jf_sk_..." }
            }
        }
    });
    serde_json::to_string_pretty(&doc).unwrap_or_else(|_| "{}".to_string())
}

pub async fn serve(State(state): State<AppState>) -> impl IntoResponse {
    (
        [(axum::http::header::CONTENT_TYPE, "application/json")],
        state.openapi.as_str().to_string(),
    )
}
