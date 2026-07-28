//! Templated HTTP executor + SSRF guard.
//!
//! Template rules (CATALOG_SPEC.md):
//! - `{param}` in url/header/query values and body strings is replaced by the
//!   arg value; URL-encoded in url/query, raw elsewhere; non-strings render as JSON.
//! - `{param?}` optional: absent arg drops a query entry entirely; renders "" in url.
//! - `{param?default}` renders the default when absent.
//! - body: a string that is EXACTLY one placeholder is replaced by the arg's
//!   JSON value (type-preserving); object/array entries whose only placeholders
//!   are absent optionals are dropped (also used by the solana_rpc params template).

use crate::catalog::manifest::HttpConfig;
use crate::exec::ExecError;
use crate::state::AppState;
use percent_encoding::utf8_percent_encode;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::Method;
use serde_json::{json, Map, Value};
use std::net::{IpAddr, SocketAddr};
use std::sync::LazyLock;
use std::time::Duration;
use url::Url;

/// `{name}`, `{name?}`, `{name?default}`
pub static PLACEHOLDER_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"\{([A-Za-z_][A-Za-z0-9_]*)(\?([^}]*))?\}").expect("static regex")
});

pub const HARD_BODY_CAP: usize = 512 * 1024;
pub const MAX_REDIRECTS: usize = 3;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

// ---- template substitution -------------------------------------------------

fn render_arg(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

struct Placeholder<'a> {
    name: &'a str,
    optional: bool,
    default: Option<&'a str>,
}

fn parse_placeholder<'a>(caps: &regex::Captures<'a>) -> Placeholder<'a> {
    let name = caps.get(1).map(|m| m.as_str()).unwrap_or("");
    match caps.get(2) {
        Some(_) => {
            let d = caps.get(3).map(|m| m.as_str()).unwrap_or("");
            Placeholder {
                name,
                optional: true,
                default: if d.is_empty() { None } else { Some(d) },
            }
        }
        None => Placeholder {
            name,
            optional: false,
            default: None,
        },
    }
}

pub enum SubstOutcome {
    Value(String),
    /// Every placeholder in the template was an absent optional -> drop the entry.
    DropEntry,
}

/// Substitute placeholders inside a string template.
/// `url_encode` percent-encodes substituted values (URL path/query position).
pub fn substitute_string(
    template: &str,
    args: &Map<String, Value>,
    url_encode: bool,
) -> Result<SubstOutcome, String> {
    let mut had_placeholder = false;
    let mut substituted_any = false;
    let mut error: Option<String> = None;
    let out = PLACEHOLDER_RE.replace_all(template, |caps: &regex::Captures<'_>| {
        had_placeholder = true;
        let ph = parse_placeholder(caps);
        match args.get(ph.name) {
            Some(v) if !v.is_null() => {
                substituted_any = true;
                let rendered = render_arg(v);
                if url_encode {
                    utf8_percent_encode(&rendered, crate::exec::builtin::encode::URL_ENCODE_SET)
                        .to_string()
                } else {
                    rendered
                }
            }
            _ => {
                if let Some(d) = ph.default {
                    substituted_any = true;
                    if url_encode {
                        utf8_percent_encode(d, crate::exec::builtin::encode::URL_ENCODE_SET)
                            .to_string()
                    } else {
                        d.to_string()
                    }
                } else if ph.optional {
                    String::new()
                } else {
                    error = Some(format!("missing required parameter '{}'", ph.name));
                    String::new()
                }
            }
        }
    });
    if let Some(e) = error {
        return Err(e);
    }
    if had_placeholder && !substituted_any {
        return Ok(SubstOutcome::DropEntry);
    }
    Ok(SubstOutcome::Value(out.into_owned()))
}

/// JSON template substitution (http body + solana_rpc params).
/// Returns None when the whole value should be dropped.
pub fn substitute_json_template(
    template: &Value,
    args: &Map<String, Value>,
) -> Result<Option<Value>, String> {
    match template {
        Value::String(s) => {
            // A string that is EXACTLY one placeholder preserves the arg's JSON type.
            if let Some(caps) = PLACEHOLDER_RE.captures(s) {
                if caps.get(0).map(|m| m.as_str()) == Some(s.as_str()) {
                    let ph = parse_placeholder(&caps);
                    return match args.get(ph.name) {
                        Some(v) if !v.is_null() => Ok(Some(v.clone())),
                        _ => {
                            if let Some(d) = ph.default {
                                Ok(Some(Value::String(d.to_string())))
                            } else if ph.optional {
                                Ok(None)
                            } else {
                                Err(format!("missing required parameter '{}'", ph.name))
                            }
                        }
                    };
                }
            }
            match substitute_string(s, args, false)? {
                SubstOutcome::Value(v) => Ok(Some(Value::String(v))),
                SubstOutcome::DropEntry => Ok(None),
            }
        }
        Value::Array(items) => {
            let mut out = Vec::new();
            for item in items {
                if let Some(v) = substitute_json_template(item, args)? {
                    out.push(v);
                }
            }
            Ok(Some(Value::Array(out)))
        }
        Value::Object(obj) => {
            let mut out = Map::new();
            let had_entries = !obj.is_empty();
            for (k, v) in obj {
                if let Some(sub) = substitute_json_template(v, args)? {
                    out.insert(k.clone(), sub);
                }
            }
            // An object whose every entry was dropped is itself dropped
            // (e.g. {"limit": "{limit?}"} with limit absent).
            if had_entries && out.is_empty() {
                Ok(None)
            } else {
                Ok(Some(Value::Object(out)))
            }
        }
        other => Ok(Some(other.clone())),
    }
}

// ---- SSRF guard --------------------------------------------------------------

/// Returns Some(reason) when the address must not be reached.
pub fn deny_reason(ip: IpAddr) -> Option<&'static str> {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            if v4.is_unspecified() {
                Some("unspecified")
            } else if v4.is_loopback() {
                Some("loopback")
            } else if v4.is_private() {
                Some("private (RFC1918)")
            } else if v4.is_link_local() {
                Some("link-local")
            } else if o[0] == 100 && (o[1] & 0xC0) == 64 {
                Some("CGNAT (100.64/10)")
            } else if v4.is_broadcast() {
                Some("broadcast")
            } else if v4.is_multicast() {
                Some("multicast")
            } else if o[0] >= 240 {
                Some("reserved (240/4)")
            } else if o[0] == 192 && o[1] == 0 && o[2] == 0 {
                Some("IETF protocol assignments (192.0.0/24)")
            } else if o[0] == 198 && (o[1] & 0xFE) == 18 {
                Some("benchmarking (198.18/15)")
            } else {
                None
            }
        }
        IpAddr::V6(v6) => {
            if v6.is_loopback() {
                Some("loopback")
            } else if v6.is_unspecified() {
                Some("unspecified")
            } else if (v6.segments()[0] & 0xFE00) == 0xFC00 {
                Some("unique local (fc00::/7)")
            } else if (v6.segments()[0] & 0xFFC0) == 0xFE80 {
                Some("link-local (fe80::/10)")
            } else if v6.is_multicast() {
                Some("multicast")
            } else if let Some(mapped) = v6.to_ipv4_mapped() {
                deny_reason(IpAddr::V4(mapped))
            } else {
                None
            }
        }
    }
}

pub struct GuardedResponse {
    pub status: u16,
    pub content_type: Option<String>,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
    pub final_url: String,
    pub truncated: bool,
}

/// Resolve the host, refuse denied ranges, pin DNS, follow up to 3 redirects
/// re-checking every hop, cap the body at `max_bytes` (<= 512 KiB).
pub async fn guarded_request(
    state: &AppState,
    method: Method,
    url_str: &str,
    extra_headers: HeaderMap,
    body: Option<Vec<u8>>,
    max_bytes: usize,
) -> Result<GuardedResponse, ExecError> {
    let max_bytes = max_bytes.min(HARD_BODY_CAP);
    let mut url = Url::parse(url_str)
        .map_err(|e| ExecError::execution(format!("invalid url '{}': {}", url_str, e)))?;
    let mut method = method;
    let mut body = body;

    for _hop in 0..=MAX_REDIRECTS {
        if !matches!(url.scheme(), "http" | "https") {
            return Err(ExecError::execution(format!(
                "scheme '{}' not allowed (http/https only)",
                url.scheme()
            )));
        }
        let host = url
            .host_str()
            .ok_or_else(|| ExecError::execution("url has no host"))?
            .to_string();
        let port = url
            .port_or_known_default()
            .ok_or_else(|| ExecError::execution("url has no port"))?;

        // Resolve every hop; deny loopback/private/link-local/CGNAT/ULA/multicast.
        let addrs: Vec<SocketAddr> = if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>()
        {
            vec![SocketAddr::new(ip, port)]
        } else {
            tokio::net::lookup_host((host.as_str(), port))
                .await
                .map_err(|e| ExecError::execution(format!("cannot resolve '{}': {}", host, e)))?
                .collect()
        };
        if addrs.is_empty() {
            return Err(ExecError::execution(format!("'{}' resolved to no addresses", host)));
        }
        if !state.config.allow_private {
            for addr in &addrs {
                if let Some(reason) = deny_reason(addr.ip()) {
                    return Err(ExecError::execution(format!(
                        "SSRF guard: '{}' resolves to {} ({}) — refusing",
                        host,
                        addr.ip(),
                        reason
                    )));
                }
            }
        }

        // Pin the validated addresses so the request cannot re-resolve elsewhere.
        let client = reqwest::Client::builder()
            .user_agent(crate::USER_AGENT)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(Duration::from_secs(30))
            .resolve_to_addrs(&host, &addrs)
            .build()
            .map_err(|e| ExecError::Internal(format!("client build failed: {}", e)))?;

        let mut req = client.request(method.clone(), url.clone()).headers(extra_headers.clone());
        if let Some(b) = &body {
            req = req.body(b.clone());
        }
        let resp = req
            .send()
            .await
            .map_err(|e| ExecError::Upstream {
                status: None,
                message: format!("request to {} failed: {}", redact_url(&url), e),
                body_snippet: None,
            })?;

        let status = resp.status();
        if status.is_redirection() {
            let location = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| ExecError::Upstream {
                    status: Some(status.as_u16()),
                    message: "redirect without Location header".into(),
                    body_snippet: None,
                })?;
            url = url.join(location).map_err(|e| {
                ExecError::execution(format!("invalid redirect location '{}': {}", location, e))
            })?;
            // 303 (and legacy 301/302) switch to GET and drop the body.
            if matches!(status.as_u16(), 301 | 302 | 303) {
                method = Method::GET;
                body = None;
            }
            continue;
        }

        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());
        let resp_headers = resp.headers().clone();
        let mut buf: Vec<u8> = Vec::new();
        let mut truncated = false;
        let mut stream = resp;
        loop {
            match stream.chunk().await {
                Ok(Some(chunk)) => {
                    if buf.len() + chunk.len() > max_bytes {
                        buf.extend_from_slice(&chunk[..max_bytes - buf.len()]);
                        truncated = true;
                        break;
                    }
                    buf.extend_from_slice(&chunk);
                }
                Ok(None) => break,
                Err(e) => {
                    return Err(ExecError::Upstream {
                        status: Some(status.as_u16()),
                        message: format!("error reading response body: {}", e),
                        body_snippet: None,
                    })
                }
            }
        }
        return Ok(GuardedResponse {
            status: status.as_u16(),
            content_type,
            headers: resp_headers,
            body: buf,
            final_url: url.to_string(),
            truncated,
        });
    }
    Err(ExecError::execution(format!(
        "too many redirects (max {})",
        MAX_REDIRECTS
    )))
}

fn redact_url(url: &Url) -> String {
    let mut u = url.clone();
    let _ = u.set_password(None);
    let _ = u.set_username("");
    u.to_string()
}

// ---- the http executor ---------------------------------------------------------

pub async fn run_http_tool(
    state: &AppState,
    cfg: &HttpConfig,
    args: &Value,
) -> Result<Value, ExecError> {
    let empty = Map::new();
    let args_map = args.as_object().unwrap_or(&empty);

    let url_str = match substitute_string(&cfg.url, args_map, true).map_err(ExecError::execution)? {
        SubstOutcome::Value(v) => v,
        SubstOutcome::DropEntry => cfg.url.clone(),
    };
    let mut url = Url::parse(&url_str)
        .map_err(|e| ExecError::execution(format!("templated url does not parse: {}", e)))?;

    for (k, tpl) in &cfg.query {
        match substitute_string(tpl, args_map, false).map_err(ExecError::execution)? {
            SubstOutcome::Value(v) => {
                url.query_pairs_mut().append_pair(k, &v);
            }
            SubstOutcome::DropEntry => {} // optional absent -> entry dropped
        }
    }

    let mut headers = HeaderMap::new();
    for (k, tpl) in &cfg.headers {
        let value = match substitute_string(tpl, args_map, false).map_err(ExecError::execution)? {
            SubstOutcome::Value(v) => v,
            SubstOutcome::DropEntry => continue,
        };
        let name = HeaderName::from_bytes(k.as_bytes())
            .map_err(|_| ExecError::execution(format!("invalid header name '{}'", k)))?;
        let value = HeaderValue::from_str(&value)
            .map_err(|_| ExecError::execution(format!("invalid header value for '{}'", k)))?;
        headers.insert(name, value);
    }

    let body_bytes = match &cfg.body {
        Some(tpl) if !tpl.is_null() => {
            let rendered = substitute_json_template(tpl, args_map).map_err(ExecError::execution)?;
            match rendered {
                Some(v) => {
                    if !headers.contains_key(reqwest::header::CONTENT_TYPE) {
                        headers.insert(
                            reqwest::header::CONTENT_TYPE,
                            HeaderValue::from_static("application/json"),
                        );
                    }
                    Some(serde_json::to_vec(&v).map_err(|e| ExecError::Internal(e.to_string()))?)
                }
                None => None,
            }
        }
        _ => None,
    };

    let method = Method::from_bytes(cfg.method.to_uppercase().as_bytes())
        .map_err(|_| ExecError::execution(format!("invalid method '{}'", cfg.method)))?;

    let resp = guarded_request(state, method, url.as_str(), headers, body_bytes, HARD_BODY_CAP).await?;

    let snippet_cap = 512;
    if !(200..300).contains(&resp.status) {
        let text = String::from_utf8_lossy(&resp.body);
        let (snippet, _) = crate::exec::builtin::truncate_str(&text, snippet_cap);
        return Err(ExecError::Upstream {
            status: Some(resp.status),
            message: format!("upstream returned HTTP {}", resp.status),
            body_snippet: Some(snippet),
        });
    }

    let is_json_ct = resp
        .content_type
        .as_deref()
        .map(|ct| ct.contains("json"))
        .unwrap_or(false);
    let parsed: Option<Value> = if !resp.truncated || is_json_ct {
        serde_json::from_slice(&resp.body).ok()
    } else {
        None
    };
    match parsed {
        Some(doc) => {
            let picked = match cfg.response.as_ref().and_then(|r| r.pick.as_deref()) {
                Some(pick) if !pick.is_empty() => doc.pointer(pick).cloned().ok_or_else(|| {
                    ExecError::Upstream {
                        status: Some(resp.status),
                        message: format!("response.pick pointer '{}' not found in upstream JSON", pick),
                        body_snippet: None,
                    }
                })?,
                _ => doc,
            };
            Ok(picked)
        }
        None => {
            let max_b = cfg
                .response
                .as_ref()
                .and_then(|r| r.max_bytes)
                .unwrap_or(65536);
            let text = String::from_utf8_lossy(&resp.body);
            let (out, cut) = crate::exec::builtin::truncate_str(&text, max_b);
            Ok(json!({
                "content_type": resp.content_type,
                "text": out,
                "truncated": resp.truncated || cut,
            }))
        }
    }
}
