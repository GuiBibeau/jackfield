//! Core unit tests: math_eval, template substitution, solana param template,
//! SSRF detection, charge/refund ledger, x402 dev verify, manifest validation.

mod common;

use jackfield::billing;
use jackfield::catalog::Catalog;
use jackfield::exec::http::{
    deny_reason, substitute_json_template, substitute_string, SubstOutcome,
};
use serde_json::{json, Map, Value};
use sqlx::Row;
use std::collections::HashMap;
use std::net::IpAddr;
use std::path::PathBuf;

fn scratch_path(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join("jackfield-tests");
    std::fs::create_dir_all(&dir).expect("create test tmp dir");
    dir.join(format!("{}-{}", uuid::Uuid::new_v4(), name))
}

fn args_map(v: Value) -> Map<String, Value> {
    v.as_object().expect("object").clone()
}

// ---- math_eval -------------------------------------------------------------

#[test]
fn math_eval_cases() {
    use jackfield::exec::builtin::mathx::eval_expression;
    let no_vars = HashMap::new();
    let cases: Vec<(&str, f64)> = vec![
        ("1+2*3", 7.0),
        ("(1+2)*3", 9.0),
        ("2^10", 1024.0),
        ("2^3^2", 512.0),           // right-assoc
        ("-2^2", -4.0),             // unary minus binds looser than ^
        ("10 % 3", 1.0),
        ("min(3, 5) + max(2, 7)", 10.0),
        ("pow(2, 8)", 256.0),
        ("sqrt(16) + cbrt(27)", 7.0),
        ("abs(-5.5)", 5.5),
        ("floor(2.9) + ceil(2.1) + round(2.5)", 8.0),
        ("ln(e)", 1.0),
        ("log10(1000)", 3.0),
        ("log2(8)", 3.0),
        ("2e3 + 1", 2001.0),
        ("--3", 3.0),
    ];
    for (expr, expected) in cases {
        let got = eval_expression(expr, &no_vars).unwrap_or_else(|e| panic!("{}: {}", expr, e));
        assert!(
            (got - expected).abs() < 1e-9,
            "{} => {} (expected {})",
            expr,
            got,
            expected
        );
    }
    // trig
    let got = eval_expression("sin(pi/2)", &no_vars).unwrap();
    assert!((got - 1.0).abs() < 1e-12);
    // variables
    let mut vars = HashMap::new();
    vars.insert("x".to_string(), 4.0);
    vars.insert("y".to_string(), 0.5);
    assert_eq!(eval_expression("x^2 + y", &vars).unwrap(), 16.5);
    // div by zero -> inf per IEEE
    assert!(eval_expression("1/0", &no_vars).unwrap().is_infinite());
    // parse errors
    assert!(eval_expression("2 +", &no_vars).is_err());
    assert!(eval_expression("foo(1)", &no_vars).is_err());
    assert!(eval_expression("2 @ 3", &no_vars).is_err());
    assert!(eval_expression("unknownvar", &no_vars).is_err());
    // expression cap
    let long = "1+".repeat(300) + "1";
    assert!(eval_expression(&long, &no_vars).is_err());
}

// ---- http template substitution ---------------------------------------------

#[test]
fn http_template_substitution() {
    let args = args_map(json!({
        "latitude": 46.8,
        "longitude": -71.2,
        "city": "Québec City",
        "days": 3,
    }));

    // URL substitution URL-encodes values and renders numbers via JSON.
    let out = substitute_string(
        "https://api.example.com/v1?lat={latitude}&lon={longitude}&q={city}",
        &args,
        true,
    )
    .unwrap();
    match out {
        SubstOutcome::Value(v) => {
            assert_eq!(
                v,
                "https://api.example.com/v1?lat=46.8&lon=-71.2&q=Qu%C3%A9bec%20City"
            );
        }
        _ => panic!("expected value"),
    }

    // Optional present.
    match substitute_string("{days?}", &args, false).unwrap() {
        SubstOutcome::Value(v) => assert_eq!(v, "3"),
        _ => panic!("expected value"),
    }

    // Optional absent -> query entry dropped entirely.
    let no_days = args_map(json!({ "latitude": 1 }));
    match substitute_string("{days?}", &no_days, false).unwrap() {
        SubstOutcome::DropEntry => {}
        _ => panic!("expected DropEntry"),
    }

    // Optional with default.
    match substitute_string("{base?EUR}", &no_days, false).unwrap() {
        SubstOutcome::Value(v) => assert_eq!(v, "EUR"),
        _ => panic!("expected default"),
    }

    // Absent optional renders as empty string in a mixed template.
    match substitute_string("x={days?}&lat={latitude}", &no_days, false).unwrap() {
        SubstOutcome::Value(v) => assert_eq!(v, "x=&lat=1"),
        _ => panic!("expected value"),
    }

    // Missing required -> error.
    assert!(substitute_string("{missing}", &no_days, false).is_err());

    // Body template: exact placeholder preserves JSON type.
    let body_tpl = json!({
        "coords": { "lat": "{latitude}", "lon": "{longitude}" },
        "label": "point {city}",
        "opts": { "days": "{days?}" }
    });
    let rendered = substitute_json_template(&body_tpl, &args).unwrap().unwrap();
    assert_eq!(rendered["coords"]["lat"], json!(46.8));
    assert_eq!(rendered["label"], json!("point Québec City"));
    assert_eq!(rendered["opts"]["days"], json!(3));

    // Absent optional in body: the whole {"days": ...} object drops.
    let rendered = substitute_json_template(&body_tpl, &args_map(json!({
        "latitude": 1, "longitude": 2, "city": "x"
    })))
    .unwrap()
    .unwrap();
    assert!(rendered.get("opts").is_none());
}

// ---- solana_rpc param template -------------------------------------------------

#[test]
fn solana_rpc_param_template() {
    let tpl = json!(["{address}", { "commitment": "{commitment?finalized}" }]);

    // Default applies when the optional arg is absent.
    let args = args_map(json!({ "address": "So11111111111111111111111111111111111111112" }));
    let params = substitute_json_template(&tpl, &args).unwrap().unwrap();
    assert_eq!(
        params,
        json!(["So11111111111111111111111111111111111111112", { "commitment": "finalized" }])
    );

    // Explicit value wins.
    let args = args_map(json!({ "address": "abc", "commitment": "processed" }));
    let params = substitute_json_template(&tpl, &args).unwrap().unwrap();
    assert_eq!(params[1], json!({ "commitment": "processed" }));

    // Optional trailing param object drops entirely when absent (no default).
    let tpl = json!(["{address}", { "limit": "{limit?}" }]);
    let args = args_map(json!({ "address": "abc" }));
    let params = substitute_json_template(&tpl, &args).unwrap().unwrap();
    assert_eq!(params, json!(["abc"]));

    // Numeric arg keeps its JSON type via exact-placeholder rule.
    let args = args_map(json!({ "address": "abc", "limit": 25 }));
    let params = substitute_json_template(&tpl, &args).unwrap().unwrap();
    assert_eq!(params, json!(["abc", { "limit": 25 }]));

    // Missing required param -> error.
    let tpl = json!(["{address}"]);
    assert!(substitute_json_template(&tpl, &args_map(json!({}))).is_err());
}

// ---- SSRF private-range detection ------------------------------------------------

#[test]
fn ssrf_private_range_detection() {
    let denied: &[&str] = &[
        "127.0.0.1",
        "127.8.9.10",
        "10.0.0.1",
        "172.16.0.1",
        "172.31.255.255",
        "192.168.1.1",
        "169.254.169.254", // cloud metadata
        "100.64.0.1",      // CGNAT
        "100.127.255.254",
        "0.0.0.0",
        "224.0.0.1",       // multicast
        "255.255.255.255",
        "240.0.0.1",
        "::1",
        "::",
        "fc00::1",
        "fd12:3456::1",
        "fe80::1",
        "ff02::1",
        "::ffff:192.168.0.1", // v4-mapped private
        "::ffff:127.0.0.1",
    ];
    for ip in denied {
        let parsed: IpAddr = ip.parse().expect(ip);
        assert!(
            deny_reason(parsed).is_some(),
            "{} should be denied",
            ip
        );
    }
    let allowed: &[&str] = &[
        "1.1.1.1",
        "8.8.8.8",
        "93.184.216.34",
        "172.15.0.1",
        "172.32.0.1",
        "100.63.0.1",
        "100.128.0.1",
        "2606:4700:4700::1111",
        "::ffff:8.8.8.8",
    ];
    for ip in allowed {
        let parsed: IpAddr = ip.parse().expect(ip);
        assert!(
            deny_reason(parsed).is_none(),
            "{} should be allowed (got {:?})",
            ip,
            deny_reason(parsed)
        );
    }
}

// ---- atomic charge / refund ledger ---------------------------------------------------

#[tokio::test]
async fn charge_and_refund_ledger() {
    let (db, pg) = common::ephemeral_db().await;
    let (plaintext, record) = billing::create_key(&db, "test").await.expect("create key");
    assert!(plaintext.starts_with("jf_sk_"));
    assert_eq!(plaintext.len(), "jf_sk_".len() + 26);

    // Key lookup round-trips through the sha256 hash.
    let found = billing::lookup_key(&db, &plaintext).await.expect("lookup").expect("found");
    assert_eq!(found.id, record.id);
    assert!(billing::lookup_key(&db, "jf_sk_bogus").await.expect("lookup").is_none());

    // Credit 10 credits.
    let balance = billing::credit(&db, &record.id, 10_000_000, "topup", "test").await.expect("credit");
    assert_eq!(balance, 10_000_000);

    // Charge 3 credits -> ok.
    assert!(billing::charge(&db, &record.id, 3_000_000, "text_upper", "req-1").await.expect("charge"));
    assert_eq!(billing::balance(&db, &record.id).await.expect("balance"), 7_000_000);

    // Charging more than the balance fails atomically and changes nothing.
    assert!(!billing::charge(&db, &record.id, 8_000_000, "text_upper", "req-2").await.expect("charge"));
    assert_eq!(billing::balance(&db, &record.id).await.expect("balance"), 7_000_000);

    // Refund restores the reservation.
    billing::refund(&db, &record.id, 3_000_000, "text_upper", "req-1").await.expect("refund");
    assert_eq!(billing::balance(&db, &record.id).await.expect("balance"), 10_000_000);

    // Ledger rows: topup(+10), charge(-3), refund(+3); the failed charge left no row.
    let rows: Vec<(String, i64)> =
        sqlx::query("SELECT kind, amount_micro FROM ledger WHERE key_id = $1 ORDER BY id")
            .bind(&record.id)
            .fetch_all(db.pool())
            .await
            .expect("ledger rows")
            .iter()
            .map(|r| (r.get(0), r.get(1)))
            .collect();
    assert_eq!(
        rows,
        vec![
            ("topup".to_string(), 10_000_000),
            ("charge".to_string(), -3_000_000),
            ("refund".to_string(), 3_000_000),
        ]
    );
    // Ledger sums to the balance.
    let sum: i64 = rows.iter().map(|(_, a)| a).sum();
    assert_eq!(sum, billing::balance(&db, &record.id).await.expect("balance"));

    common::drop_db(pg).await;
}

// ---- x402 dev verify --------------------------------------------------------------------

#[tokio::test]
async fn x402_dev_verify() {
    use base64::engine::general_purpose::STANDARD as B64;
    use base64::Engine;
    use jackfield::billing::x402;
    use jackfield::config::Config;
    use jackfield::state::AppState;

    let (db, pg) = common::ephemeral_db().await;
    let config = Config::for_tests(pg.url.clone());
    let dev_token = config.dev_pay_token.clone();
    let state = AppState::build_with_db(config, Catalog::default(), db).expect("state");

    let reqs = x402::build_requirements(&state, 5, "http://localhost/v1/tools/t/invoke", "Invoke t (5 credits)");
    assert_eq!(reqs["maxAmountRequired"], json!("500"));
    assert_eq!(reqs["scheme"], json!("exact"));
    assert_eq!(reqs["asset"], json!("EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v"));
    assert_eq!(x402::payment_required_message(5), "Payment required: 0.0005 USDC");

    let make_header = |token: &str| {
        B64.encode(
            json!({
                "x402Version": 1,
                "scheme": "exact",
                "network": "solana",
                "payload": { "devToken": token },
            })
            .to_string(),
        )
    };

    // Valid dev payment verifies and settles.
    let payment = x402::decode_payment(&make_header(&dev_token)).expect("decode");
    x402::verify(&state, &payment, &reqs).await.expect("verify ok");
    let settle = x402::settle(&state, &payment, &reqs).await.expect("settle");
    assert_eq!(settle["success"], json!(true));
    assert!(settle["transaction"].as_str().unwrap_or("").starts_with("dev-"));

    // Wrong token is rejected.
    let bad = x402::decode_payment(&make_header("wrong")).expect("decode");
    assert!(x402::verify(&state, &bad, &reqs).await.is_err());

    // Wrong scheme is rejected.
    let hdr = B64.encode(
        json!({
            "x402Version": 1,
            "scheme": "upto",
            "network": "solana",
            "payload": { "devToken": dev_token },
        })
        .to_string(),
    );
    let wrong_scheme = x402::decode_payment(&hdr).expect("decode");
    assert!(x402::verify(&state, &wrong_scheme, &reqs).await.is_err());

    // Garbage headers fail to decode.
    assert!(x402::decode_payment("not base64!!!").is_err());
    let hdr = B64.encode(json!({ "x402Version": 2 }).to_string());
    assert!(x402::decode_payment(&hdr).is_err());

    common::drop_db(pg).await;
}

// ---- manifest parse / validation ------------------------------------------------------------

fn write_catalog(dir: &std::path::Path, name: &str, content: &str) {
    std::fs::create_dir_all(dir).expect("mkdir");
    std::fs::write(dir.join(name), content).expect("write manifest");
}

#[test]
fn manifest_parse_and_validation() {
    // The checked-in fixture catalog loads cleanly.
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/catalog");
    let (catalog, report) = Catalog::load(&fixtures);
    assert_eq!(report.problems, Vec::<String>::new());
    assert_eq!(catalog.tools.len(), 4);
    assert!(catalog.by_name.contains_key("text_upper"));
    assert!(catalog.by_name.contains_key("fixture_weather"));
    assert_eq!(
        catalog.by_name["fixture_weather"].manifest.executor.kind_str(),
        "http"
    );

    // Unknown handler -> rejected.
    let dir = scratch_path("cat-unknown-handler");
    write_catalog(
        &dir,
        "bad.json",
        r#"[{
            "name": "bad_tool", "title": "t", "description": "d", "category": "text",
            "price_credits": 1, "timeout_ms": 5000,
            "params_schema": { "type": "object", "properties": {}, "additionalProperties": false },
            "executor": { "kind": "builtin", "handler": "no_such_handler", "config": {} }
        }]"#,
    );
    let (catalog, report) = Catalog::load(&dir);
    assert_eq!(catalog.tools.len(), 0);
    assert!(report.problems.iter().any(|p| p.contains("unknown builtin handler")));

    // Invalid config (bad op) -> rejected.
    let dir = scratch_path("cat-bad-config");
    write_catalog(
        &dir,
        "bad.json",
        r#"[{
            "name": "bad_op", "title": "t", "description": "d", "category": "text",
            "price_credits": 1, "timeout_ms": 5000,
            "params_schema": { "type": "object", "properties": {}, "additionalProperties": false },
            "executor": { "kind": "builtin", "handler": "text_transform", "config": { "op": "shout" } }
        }]"#,
    );
    let (catalog, report) = Catalog::load(&dir);
    assert_eq!(catalog.tools.len(), 0);
    assert!(report.problems.iter().any(|p| p.contains("'shout'")));

    // Bad tool name -> rejected.
    let dir = scratch_path("cat-bad-name");
    write_catalog(
        &dir,
        "bad.json",
        r#"[{
            "name": "Bad-Name", "title": "t", "description": "d", "category": "text",
            "price_credits": 1, "timeout_ms": 5000,
            "params_schema": { "type": "object", "properties": {}, "additionalProperties": false },
            "executor": { "kind": "builtin", "handler": "text_stats", "config": {} }
        }]"#,
    );
    let (_, report) = Catalog::load(&dir);
    assert!(report.problems.iter().any(|p| p.contains("must match")));

    // params_schema not type: object -> rejected.
    let dir = scratch_path("cat-bad-schema");
    write_catalog(
        &dir,
        "bad.json",
        r#"[{
            "name": "bad_schema", "title": "t", "description": "d", "category": "text",
            "price_credits": 1, "timeout_ms": 5000,
            "params_schema": { "type": "string" },
            "executor": { "kind": "builtin", "handler": "text_stats", "config": {} }
        }]"#,
    );
    let (_, report) = Catalog::load(&dir);
    assert!(report
        .problems
        .iter()
        .any(|p| p.contains("\"type\": \"object\"")));

    // Duplicate names -> second rejected.
    let dir = scratch_path("cat-dup");
    write_catalog(
        &dir,
        "dup.json",
        r#"[
            {
                "name": "dup_tool", "title": "t", "description": "d", "category": "text",
                "price_credits": 1, "timeout_ms": 5000,
                "params_schema": { "type": "object", "properties": { "text": { "type": "string", "description": "x" } }, "required": ["text"], "additionalProperties": false },
                "executor": { "kind": "builtin", "handler": "text_stats", "config": {} }
            },
            {
                "name": "dup_tool", "title": "t2", "description": "d2", "category": "text",
                "price_credits": 1, "timeout_ms": 5000,
                "params_schema": { "type": "object", "properties": { "text": { "type": "string", "description": "x" } }, "required": ["text"], "additionalProperties": false },
                "executor": { "kind": "builtin", "handler": "text_stats", "config": {} }
            }
        ]"#,
    );
    let (catalog, report) = Catalog::load(&dir);
    assert_eq!(catalog.tools.len(), 1);
    assert!(report.problems.iter().any(|p| p.contains("duplicate")));

    // Malformed JSON file -> problem reported, nothing loaded.
    let dir = scratch_path("cat-malformed");
    write_catalog(&dir, "broken.json", "{ not json ");
    let (catalog, report) = Catalog::load(&dir);
    assert_eq!(catalog.tools.len(), 0);
    assert!(!report.problems.is_empty());

    // Bad http executor config (unsupported method) -> rejected.
    let dir = scratch_path("cat-bad-http");
    write_catalog(
        &dir,
        "bad.json",
        r#"[{
            "name": "bad_http", "title": "t", "description": "d", "category": "web",
            "price_credits": 5, "timeout_ms": 10000,
            "params_schema": { "type": "object", "properties": {}, "additionalProperties": false },
            "executor": { "kind": "http", "config": { "method": "TRACE", "url": "https://example.com/" } }
        }]"#,
    );
    let (_, report) = Catalog::load(&dir);
    assert!(report.problems.iter().any(|p| p.contains("TRACE")));

    // Non-http(s) scheme -> rejected.
    let dir = scratch_path("cat-bad-scheme");
    write_catalog(
        &dir,
        "bad.json",
        r#"[{
            "name": "bad_scheme", "title": "t", "description": "d", "category": "web",
            "price_credits": 5, "timeout_ms": 10000,
            "params_schema": { "type": "object", "properties": {}, "additionalProperties": false },
            "executor": { "kind": "http", "config": { "method": "GET", "url": "ftp://example.com/" } }
        }]"#,
    );
    let (_, report) = Catalog::load(&dir);
    assert!(report.problems.iter().any(|p| p.contains("http(s)")));
}

// ---- a few handler smoke checks (registry completeness relies on these paths) -----

#[tokio::test]
async fn builtin_handlers_smoke() {
    use jackfield::config::Config;
    use jackfield::exec::builtin;
    use jackfield::state::AppState;

    let (db, pg) = common::ephemeral_db().await;
    let state = AppState::build_with_db(Config::for_tests(pg.url.clone()), Catalog::default(), db)
        .expect("state");

    // Every registered handler passes validation with a representative config.
    for h in builtin::KNOWN_HANDLERS {
        let config = match *h {
            "text_transform" => json!({ "op": "upper" }),
            "regex_op" => json!({ "op": "test" }),
            "encode" => json!({ "op": "base64_encode" }),
            "hash" => json!({ "algo": "sha256" }),
            "hmac_sign" => json!({ "algo": "sha256" }),
            "json_format" => json!({ "style": "pretty" }),
            "unit_convert" => json!({ "category": "length" }),
            "uuid_generate" => json!({ "version": "v4" }),
            "unix_convert" => json!({ "op": "to_iso" }),
            "solana_rpc" => json!({ "method": "getSlot", "params": [] }),
            _ => json!({}),
        };
        builtin::validate(h, &config).unwrap_or_else(|e| panic!("{}: {}", h, e));
    }
    assert!(builtin::validate("nope", &json!({})).is_err());

    // Spot-check a sync handler through the dispatcher.
    let out = builtin::invoke(
        &state,
        "text_transform",
        &json!({ "op": "slugify" }),
        &json!({ "text": "Hello, Patchbay World!" }),
    )
    .await
    .expect("invoke");
    assert_eq!(out["text"], json!("hello-patchbay-world"));

    let out = builtin::invoke(
        &state,
        "hash",
        &json!({ "algo": "sha256" }),
        &json!({ "input": "abc" }),
    )
    .await
    .expect("invoke");
    assert_eq!(
        out["digest"],
        json!("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
    );

    let out = builtin::invoke(
        &state,
        "solana_lamports_convert",
        &json!({}),
        &json!({ "value": 1.5, "direction": "sol_to_lamports" }),
    )
    .await
    .expect("invoke");
    assert_eq!(out["result"], json!(1_500_000_000.0));

    let out = builtin::invoke(
        &state,
        "solana_address_validate",
        &json!({}),
        &json!({ "address": "So11111111111111111111111111111111111111112" }),
    )
    .await
    .expect("invoke");
    assert_eq!(out["valid_base58"], json!(true));
    assert_eq!(out["length_ok"], json!(true));

    common::drop_db(pg).await;
}
