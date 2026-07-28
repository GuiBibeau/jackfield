//! Axum integration tests against the full router with the fixture catalog:
//! /v1/health, /v1/tools, plus an end-to-end key -> topup -> invoke loop.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use jackfield::catalog::Catalog;
use jackfield::config::Config;
use jackfield::state::AppState;
use serde_json::Value;
use tower::ServiceExt;

async fn test_state() -> (AppState, common::TestPg) {
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/catalog");
    let (catalog, report) = Catalog::load(&fixtures);
    assert!(
        report.problems.is_empty(),
        "fixture catalog problems: {:?}",
        report.problems
    );
    let (db, pg) = common::ephemeral_db().await;
    let state = AppState::build_with_db(Config::for_tests(pg.url.clone()), catalog, db)
        .expect("state");
    (state, pg)
}

async fn body_json(resp: axum::response::Response) -> Value {
    let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .expect("read body");
    serde_json::from_slice(&bytes).expect("json body")
}

#[tokio::test]
async fn health_and_tools() {
    let (state, pg) = test_state().await;
    let app = jackfield::api::router(state);

    // /v1/health
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/health")
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(resp.headers().contains_key("x-request-id"));
    let body = body_json(resp).await;
    assert_eq!(body["ok"], Value::Bool(true));
    assert_eq!(body["status"], "ok");
    assert_eq!(body["version"], "0.1.0");
    assert_eq!(body["tools"], 4);

    // /v1/tools
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/tools")
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    assert_eq!(body["ok"], Value::Bool(true));
    assert_eq!(body["total"], 4);
    let names: Vec<&str> = body["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(names.contains(&"text_upper"));
    assert!(names.contains(&"math_eval"));

    // search filter
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/tools?q=uppercase")
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    let body = body_json(resp).await;
    assert_eq!(body["total"], 1);
    assert_eq!(body["tools"][0]["name"], "text_upper");

    // tool detail
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/tools/text_upper")
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    assert_eq!(body["tool"]["executor_kind"], "builtin");
    assert_eq!(body["tool"]["params_schema"]["type"], "object");

    // unknown tool -> unknown_tool envelope
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/tools/nope_tool")
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let body = body_json(resp).await;
    assert_eq!(body["error"]["code"], "unknown_tool");

    // categories
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/categories")
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    let body = body_json(resp).await;
    let cats = body["categories"].as_array().expect("categories");
    assert!(cats.iter().any(|c| c["name"] == "text" && c["count"] == 1));

    common::drop_db(pg).await;
}

#[tokio::test]
async fn invoke_end_to_end_with_key() {
    let (state, pg) = test_state().await;
    let app = jackfield::api::router(state);

    // Anonymous invoke -> 402 with the x402 challenge body.
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/tools/text_upper/invoke")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"args":{"text":"hi"}}"#))
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(resp.status(), StatusCode::PAYMENT_REQUIRED);
    let body = body_json(resp).await;
    assert_eq!(body["x402Version"], 1);
    assert_eq!(body["error"]["code"], "payment_required");
    assert_eq!(body["accepts"][0]["maxAmountRequired"], "100");

    // Create a key (dev mode: open).
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/keys")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"label":"itest"}"#))
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(resp.status(), StatusCode::CREATED);
    let body = body_json(resp).await;
    let key = body["key"].as_str().expect("key").to_string();
    assert!(key.starts_with("jf_sk_"));

    // Key with zero balance -> 402 insufficient_credits.
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/tools/text_upper/invoke")
                .header("authorization", format!("Bearer {}", key))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"args":{"text":"hi"}}"#))
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(resp.status(), StatusCode::PAYMENT_REQUIRED);
    let body = body_json(resp).await;
    assert_eq!(body["error"]["code"], "insufficient_credits");

    // Dev topup.
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/credits/topup")
                .header("authorization", format!("Bearer {}", key))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"credits":100,"dev":true}"#))
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    assert_eq!(body["receipt"]["network"], "dev");
    assert_eq!(body["balance_micro"], 100_000_000);

    // Invoke text_upper.
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/tools/text_upper/invoke")
                .header("authorization", format!("Bearer {}", key))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"args":{"text":"patch it in"}}"#))
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()
            .get("x-credits-charged")
            .and_then(|v| v.to_str().ok()),
        Some("1000000")
    );
    let body = body_json(resp).await;
    assert_eq!(body["ok"], Value::Bool(true));
    assert_eq!(body["result"]["text"], "PATCH IT IN");
    assert_eq!(body["usage"]["credits_micro"], 1_000_000);

    // Invalid args -> 400 with per-path errors.
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/tools/text_upper/invoke")
                .header("authorization", format!("Bearer {}", key))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"args":{"text":42}}"#))
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let body = body_json(resp).await;
    assert_eq!(body["error"]["code"], "invalid_args");
    assert!(body["error"]["details"]["errors"].as_array().map(|a| !a.is_empty()).unwrap_or(false));

    // math_eval through the pipeline.
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/tools/math_eval/invoke")
                .header("authorization", format!("Bearer {}", key))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"args":{"expression":"2^10 - 24"}}"#))
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    assert_eq!(body["result"]["result"], 1000.0);

    // Usage reflects the invocations.
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/usage")
                .header("authorization", format!("Bearer {}", key))
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    let summary = &body["summary"];
    assert_eq!(summary["ok_count"], 2);
    assert_eq!(summary["credits_spent_micro"], 2_000_000);

    // MCP tools/list + tools/call over the same pipeline.
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/mcp")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
                ))
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    assert_eq!(body["result"]["tools"].as_array().map(|a| a.len()), Some(4));

    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/mcp")
                .header("authorization", format!("Bearer {}", key))
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"text_upper","arguments":{"text":"mcp"}}}"#,
                ))
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    assert_eq!(body["result"]["isError"], Value::Bool(false));
    assert!(body["result"]["content"][0]["text"]
        .as_str()
        .expect("text")
        .contains("MCP"));

    // GET /mcp -> 405.
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/mcp")
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(resp.status(), StatusCode::METHOD_NOT_ALLOWED);

    // /openapi.json includes the per-tool invoke path.
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/openapi.json")
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    assert!(body["paths"]["/v1/tools/text_upper/invoke"]["post"].is_object());

    // /metrics renders prometheus text with our counters.
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/metrics")
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .expect("metrics body");
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("invocations_total{tool=\"text_upper\",status=\"ok\"}"));
    assert!(text.contains("invoke_latency_ms_bucket"));
    assert!(text.contains("jackfield_uptime_seconds"));

    common::drop_db(pg).await;
}
