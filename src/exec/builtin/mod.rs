//! Builtin handler registry: dispatch, boot-time config validation, and the
//! shared arg-extraction helpers used by every handler family.

pub mod dev;
pub mod encode;
pub mod geo;
pub mod hash;
pub mod ids;
pub mod json_tools;
pub mod mathx;
pub mod netx;
pub mod randomx;
pub mod solana;
pub mod text;
pub mod timex;

use crate::exec::ExecError;
use crate::state::AppState;
use serde_json::Value;
use std::panic::AssertUnwindSafe;

/// Every builtin handler name the backend implements, per CATALOG_SPEC.md.
pub const KNOWN_HANDLERS: &[&str] = &[
    // text
    "text_transform",
    "text_stats",
    "text_split",
    "template_render",
    "regex_op",
    "lorem_ipsum",
    "diff_text",
    // encoding
    "encode",
    "base58_encode",
    "base58_decode",
    "jwt_decode",
    // crypto
    "hash",
    "hmac_sign",
    "ed25519_keygen",
    "ed25519_sign",
    "ed25519_verify",
    "password_strength",
    // json_data
    "json_query",
    "json_format",
    "json_merge",
    "json_diff",
    "json_flatten",
    "json_schema_validate",
    "json_keys",
    "json_to_csv",
    "csv_to_json",
    "yaml_to_json",
    "json_to_yaml",
    // math
    "math_eval",
    "math_stats",
    "base_convert",
    "number_format",
    "percentage",
    // units
    "unit_convert",
    // time
    "time_now",
    "time_convert_tz",
    "time_parse",
    "time_format",
    "time_diff",
    "time_add",
    "unix_convert",
    "week_info",
    "cron_explain",
    // random
    "random_number",
    "random_string",
    "random_password",
    "random_choice",
    "random_bytes",
    "dice_roll",
    "random_shuffle",
    // identifiers
    "uuid_generate",
    "nanoid_generate",
    "slug_id",
    // web
    "web_fetch",
    "http_check",
    "url_parse",
    "url_build",
    "html_to_text",
    "html_extract_links",
    "robots_check",
    // network
    "dns_lookup",
    "ip_calc",
    "ip_validate",
    "mime_lookup",
    // geo
    "geo_distance",
    "coord_validate",
    // dev
    "color_convert",
    "semver_compare",
    "semver_satisfies",
    "luhn_check",
    "iban_validate",
    "qr_generate",
    "markdown_to_html",
    "markdown_strip",
    // solana
    "solana_rpc",
    "solana_address_validate",
    "solana_lamports_convert",
];

fn config_str<'a>(config: &'a Value, key: &str) -> Option<&'a str> {
    config.get(key).and_then(|v| v.as_str())
}

fn require_config_enum(
    handler: &str,
    config: &Value,
    key: &str,
    allowed: &[&str],
) -> Result<(), String> {
    match config_str(config, key) {
        Some(v) if allowed.contains(&v) => Ok(()),
        Some(v) => Err(format!(
            "handler '{}': config.{} '{}' not in {:?}",
            handler, key, v, allowed
        )),
        None => Err(format!(
            "handler '{}': missing config.{} (one of {:?})",
            handler, key, allowed
        )),
    }
}

/// Boot-time validation: unknown handler or invalid config rejects the manifest.
pub fn validate(handler: &str, config: &Value) -> Result<(), String> {
    if !KNOWN_HANDLERS.contains(&handler) {
        return Err(format!("unknown builtin handler '{}'", handler));
    }
    match handler {
        "text_transform" => require_config_enum(
            handler,
            config,
            "op",
            &[
                "upper", "lower", "title", "snake", "camel", "kebab", "reverse", "slugify",
                "trim", "squeeze",
            ],
        ),
        "regex_op" => {
            require_config_enum(handler, config, "op", &["test", "extract", "replace", "split"])
        }
        "encode" => require_config_enum(
            handler,
            config,
            "op",
            &[
                "base64_encode",
                "base64_decode",
                "base64url_encode",
                "base64url_decode",
                "hex_encode",
                "hex_decode",
                "url_encode",
                "url_decode",
                "html_escape",
                "html_unescape",
                "rot13",
            ],
        ),
        "hash" => require_config_enum(
            handler,
            config,
            "algo",
            &["sha256", "sha512", "sha1", "md5", "crc32"],
        ),
        "hmac_sign" => require_config_enum(handler, config, "algo", &["sha256", "sha512"]),
        "json_format" => require_config_enum(handler, config, "style", &["pretty", "minify"]),
        "unit_convert" => require_config_enum(
            handler,
            config,
            "category",
            &[
                "length",
                "mass",
                "temperature",
                "data",
                "duration",
                "speed",
                "area",
                "volume",
            ],
        ),
        "uuid_generate" => require_config_enum(handler, config, "version", &["v4", "v7"]),
        "unix_convert" => require_config_enum(handler, config, "op", &["to_iso", "from_iso"]),
        "solana_rpc" => {
            let method = config_str(config, "method")
                .ok_or_else(|| "handler 'solana_rpc': missing config.method".to_string())?;
            if method.is_empty()
                || !method
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                return Err(format!(
                    "handler 'solana_rpc': config.method '{}' is not a valid RPC method name",
                    method
                ));
            }
            match config.get("params") {
                None | Some(Value::Null) => Ok(()),
                Some(Value::Array(_)) => Ok(()),
                Some(_) => Err("handler 'solana_rpc': config.params must be an array".into()),
            }
        }
        _ => Ok(()),
    }
}

/// Dispatch a builtin invocation. Async handlers (network-touching) run
/// directly; the pure sync core runs inside `catch_unwind`.
pub async fn invoke(
    state: &AppState,
    handler: &str,
    config: &Value,
    args: &Value,
) -> Result<Value, ExecError> {
    match handler {
        "web_fetch" => netx::web_fetch(state, args).await,
        "http_check" => netx::http_check(state, args).await,
        "dns_lookup" => netx::dns_lookup(args).await,
        "solana_rpc" => solana::rpc(state, config, args).await,
        _ => {
            let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
                dispatch_sync(handler, config, args)
            }));
            match result {
                Ok(r) => r,
                Err(_) => Err(ExecError::Execution(format!(
                    "handler '{}' panicked; this is a jackfield bug",
                    handler
                ))),
            }
        }
    }
}

fn dispatch_sync(handler: &str, config: &Value, args: &Value) -> Result<Value, ExecError> {
    match handler {
        // text
        "text_transform" => text::transform(config, args),
        "text_stats" => text::stats(args),
        "text_split" => text::split(args),
        "template_render" => text::template_render(args),
        "regex_op" => text::regex_op(config, args),
        "lorem_ipsum" => text::lorem_ipsum(args),
        "diff_text" => text::diff_text(args),
        // encoding
        "encode" => encode::encode(config, args),
        "base58_encode" => encode::base58_encode(args),
        "base58_decode" => encode::base58_decode(args),
        "jwt_decode" => encode::jwt_decode(args),
        // crypto
        "hash" => hash::hash(config, args),
        "hmac_sign" => hash::hmac_sign(config, args),
        "ed25519_keygen" => hash::ed25519_keygen(args),
        "ed25519_sign" => hash::ed25519_sign(args),
        "ed25519_verify" => hash::ed25519_verify(args),
        "password_strength" => hash::password_strength(args),
        // json_data
        "json_query" => json_tools::query(args),
        "json_format" => json_tools::format(config, args),
        "json_merge" => json_tools::merge(args),
        "json_diff" => json_tools::diff(args),
        "json_flatten" => json_tools::flatten(args),
        "json_schema_validate" => json_tools::schema_validate(args),
        "json_keys" => json_tools::keys(args),
        "json_to_csv" => json_tools::json_to_csv(args),
        "csv_to_json" => json_tools::csv_to_json(args),
        "yaml_to_json" => json_tools::yaml_to_json(args),
        "json_to_yaml" => json_tools::json_to_yaml(args),
        // math
        "math_eval" => mathx::eval(args),
        "math_stats" => mathx::stats(args),
        "base_convert" => mathx::base_convert(args),
        "number_format" => mathx::number_format(args),
        "percentage" => mathx::percentage(args),
        "unit_convert" => mathx::unit_convert(config, args),
        // time
        "time_now" => timex::now(args),
        "time_convert_tz" => timex::convert_tz(args),
        "time_parse" => timex::parse(args),
        "time_format" => timex::format(args),
        "time_diff" => timex::diff(args),
        "time_add" => timex::add(args),
        "unix_convert" => timex::unix_convert(config, args),
        "week_info" => timex::week_info(args),
        "cron_explain" => timex::cron_explain(args),
        // random
        "random_number" => randomx::number(args),
        "random_string" => randomx::string(args),
        "random_password" => randomx::password(args),
        "random_choice" => randomx::choice(args),
        "random_bytes" => randomx::bytes(args),
        "dice_roll" => randomx::dice_roll(args),
        "random_shuffle" => randomx::shuffle(args),
        // identifiers
        "uuid_generate" => ids::uuid_generate(config, args),
        "nanoid_generate" => ids::nanoid_generate(args),
        "slug_id" => ids::slug_id(args),
        // web (sync subset)
        "url_parse" => netx::url_parse(args),
        "url_build" => netx::url_build(args),
        "html_to_text" => netx::html_to_text_tool(args),
        "html_extract_links" => netx::html_extract_links(args),
        "robots_check" => netx::robots_check(args),
        // network (sync subset)
        "ip_calc" => netx::ip_calc(args),
        "ip_validate" => netx::ip_validate(args),
        "mime_lookup" => netx::mime_lookup(args),
        // geo
        "geo_distance" => geo::distance(args),
        "coord_validate" => geo::coord_validate(args),
        // dev
        "color_convert" => dev::color_convert(args),
        "semver_compare" => dev::semver_compare(args),
        "semver_satisfies" => dev::semver_satisfies(args),
        "luhn_check" => dev::luhn_check(args),
        "iban_validate" => dev::iban_validate(args),
        "qr_generate" => dev::qr_generate(args),
        "markdown_to_html" => dev::markdown_to_html(args),
        "markdown_strip" => dev::markdown_strip(args),
        // solana (sync subset)
        "solana_address_validate" => solana::address_validate(args),
        "solana_lamports_convert" => solana::lamports_convert(args),
        other => Err(ExecError::Internal(format!(
            "handler '{}' passed validation but has no dispatch arm",
            other
        ))),
    }
}

// ---- shared arg helpers -------------------------------------------------

pub fn arg_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, ExecError> {
    args.get(key)
        .and_then(|v| v.as_str())
        .ok_or_else(|| ExecError::execution(format!("missing or non-string argument '{}'", key)))
}

pub fn arg_str_opt<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(|v| v.as_str())
}

pub fn arg_f64(args: &Value, key: &str) -> Result<f64, ExecError> {
    args.get(key)
        .and_then(|v| v.as_f64())
        .ok_or_else(|| ExecError::execution(format!("missing or non-numeric argument '{}'", key)))
}

pub fn arg_f64_opt(args: &Value, key: &str) -> Option<f64> {
    args.get(key).and_then(|v| v.as_f64())
}

pub fn arg_i64(args: &Value, key: &str) -> Result<i64, ExecError> {
    args.get(key)
        .and_then(|v| v.as_i64())
        .ok_or_else(|| ExecError::execution(format!("missing or non-integer argument '{}'", key)))
}

pub fn arg_i64_opt(args: &Value, key: &str) -> Option<i64> {
    args.get(key).and_then(|v| v.as_i64())
}

pub fn arg_bool_opt(args: &Value, key: &str) -> Option<bool> {
    args.get(key).and_then(|v| v.as_bool())
}

pub fn arg_array<'a>(args: &'a Value, key: &str) -> Result<&'a Vec<Value>, ExecError> {
    args.get(key)
        .and_then(|v| v.as_array())
        .ok_or_else(|| ExecError::execution(format!("missing or non-array argument '{}'", key)))
}

/// Truncate a string on a char boundary.
pub fn truncate_str(s: &str, max_bytes: usize) -> (String, bool) {
    if s.len() <= max_bytes {
        return (s.to_string(), false);
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    (s[..end].to_string(), true)
}
