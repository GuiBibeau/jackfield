//! encoding family: encode (op-fanout), base58_encode/decode, jwt_decode.

use super::arg_str;
use crate::exec::ExecError;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde_json::{json, Value};

/// Percent-encode everything except unreserved characters (RFC3986).
pub const URL_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

fn b64_decode_lenient(input: &str) -> Result<Vec<u8>, ExecError> {
    STANDARD
        .decode(input)
        .or_else(|_| STANDARD_NO_PAD.decode(input))
        .map_err(|e| ExecError::execution(format!("invalid base64 input: {}", e)))
}

fn b64url_decode_lenient(input: &str) -> Result<Vec<u8>, ExecError> {
    URL_SAFE_NO_PAD
        .decode(input)
        .or_else(|_| URL_SAFE.decode(input))
        .map_err(|e| ExecError::execution(format!("invalid base64url input: {}", e)))
}

fn utf8_or_err(bytes: Vec<u8>, what: &str) -> Result<String, ExecError> {
    String::from_utf8(bytes).map_err(|_| {
        ExecError::execution(format!(
            "{} decoded to bytes that are not valid UTF-8; decode to hex instead",
            what
        ))
    })
}

pub fn html_escape_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

pub fn html_unescape_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        rest = &rest[pos..];
        if let Some(end) = rest[..rest.len().min(12)].find(';') {
            let entity = &rest[1..end];
            let decoded: Option<String> = match entity {
                "amp" => Some("&".into()),
                "lt" => Some("<".into()),
                "gt" => Some(">".into()),
                "quot" => Some("\"".into()),
                "apos" => Some("'".into()),
                "nbsp" => Some(" ".into()),
                e if e.starts_with("#x") || e.starts_with("#X") => u32::from_str_radix(&e[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
                    .map(|c| c.to_string()),
                e if e.starts_with('#') => e[1..]
                    .parse::<u32>()
                    .ok()
                    .and_then(char::from_u32)
                    .map(|c| c.to_string()),
                _ => None,
            };
            match decoded {
                Some(d) => {
                    out.push_str(&d);
                    rest = &rest[end + 1..];
                }
                None => {
                    out.push('&');
                    rest = &rest[1..];
                }
            }
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

fn rot13(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'a'..='z' => (((c as u8 - b'a' + 13) % 26) + b'a') as char,
            'A'..='Z' => (((c as u8 - b'A' + 13) % 26) + b'A') as char,
            other => other,
        })
        .collect()
}

pub fn encode(config: &Value, args: &Value) -> Result<Value, ExecError> {
    let input = arg_str(args, "input")?;
    let op = config.get("op").and_then(|v| v.as_str()).unwrap_or("");
    let output = match op {
        "base64_encode" => STANDARD.encode(input.as_bytes()),
        "base64_decode" => utf8_or_err(b64_decode_lenient(input)?, "base64")?,
        "base64url_encode" => URL_SAFE_NO_PAD.encode(input.as_bytes()),
        "base64url_decode" => utf8_or_err(b64url_decode_lenient(input)?, "base64url")?,
        "hex_encode" => hex::encode(input.as_bytes()),
        "hex_decode" => {
            let bytes = hex::decode(input.trim())
                .map_err(|e| ExecError::execution(format!("invalid hex input: {}", e)))?;
            utf8_or_err(bytes, "hex")?
        }
        "url_encode" => utf8_percent_encode(input, URL_ENCODE_SET).to_string(),
        "url_decode" => percent_encoding::percent_decode_str(input)
            .decode_utf8()
            .map_err(|_| ExecError::execution("percent-decoded bytes are not valid UTF-8"))?
            .to_string(),
        "html_escape" => html_escape_str(input),
        "html_unescape" => html_unescape_str(input),
        "rot13" => rot13(input),
        other => {
            return Err(ExecError::execution(format!(
                "unknown encode op '{}'",
                other
            )))
        }
    };
    Ok(json!({ "output": output }))
}

pub fn base58_encode(args: &Value) -> Result<Value, ExecError> {
    let input = arg_str(args, "input")?;
    let input_encoding = args
        .get("input_encoding")
        .and_then(|v| v.as_str())
        .unwrap_or("utf8");
    let bytes = match input_encoding {
        "utf8" => input.as_bytes().to_vec(),
        "hex" => hex::decode(input.trim())
            .map_err(|e| ExecError::execution(format!("invalid hex input: {}", e)))?,
        other => {
            return Err(ExecError::execution(format!(
                "input_encoding must be 'utf8' or 'hex', got '{}'",
                other
            )))
        }
    };
    Ok(json!({ "output": bs58::encode(bytes).into_string() }))
}

pub fn base58_decode(args: &Value) -> Result<Value, ExecError> {
    let input = arg_str(args, "input")?;
    let output_encoding = args
        .get("output_encoding")
        .and_then(|v| v.as_str())
        .unwrap_or("hex");
    let bytes = bs58::decode(input.trim())
        .into_vec()
        .map_err(|e| ExecError::execution(format!("invalid base58 input: {}", e)))?;
    let output = match output_encoding {
        "hex" => hex::encode(&bytes),
        "utf8" => utf8_or_err(bytes, "base58")?,
        other => {
            return Err(ExecError::execution(format!(
                "output_encoding must be 'utf8' or 'hex', got '{}'",
                other
            )))
        }
    };
    Ok(json!({ "output": output }))
}

pub fn jwt_decode(args: &Value) -> Result<Value, ExecError> {
    let token = arg_str(args, "token")?.trim();
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() < 2 || parts.len() > 3 {
        return Err(ExecError::execution(
            "token is not a JWT (expected 2 or 3 dot-separated segments)",
        ));
    }
    let decode_json = |segment: &str, what: &str| -> Result<Value, ExecError> {
        let bytes = b64url_decode_lenient(segment)
            .map_err(|_| ExecError::execution(format!("JWT {} is not valid base64url", what)))?;
        serde_json::from_slice(&bytes)
            .map_err(|e| ExecError::execution(format!("JWT {} is not valid JSON: {}", what, e)))
    };
    let header = decode_json(parts[0], "header")?;
    let payload = decode_json(parts[1], "payload")?;
    Ok(json!({
        "header": header,
        "payload": payload,
        "signature_b64": parts.get(2).copied().unwrap_or(""),
        "note": "signature NOT verified",
    }))
}
