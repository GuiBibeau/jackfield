//! web + network families. web_fetch/http_check share the SSRF guard with the
//! http executor.

use super::{arg_i64_opt, arg_str, arg_str_opt, truncate_str};
use crate::exec::http::{guarded_request, HARD_BODY_CAP};
use crate::exec::ExecError;
use crate::state::AppState;
use reqwest::header::HeaderMap;
use reqwest::Method;
use serde_json::{json, Map, Value};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::LazyLock;

static TITLE_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::RegexBuilder::new(r"<title[^>]*>(.*?)</title>")
        .case_insensitive(true)
        .dot_matches_new_line(true)
        .build()
        .expect("static regex")
});

static SCRIPT_STYLE_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::RegexBuilder::new(r"<(script|style)\b[^>]*>.*?</(script|style)>")
        .case_insensitive(true)
        .dot_matches_new_line(true)
        .build()
        .expect("static regex")
});

static BLOCK_TAG_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::RegexBuilder::new(r"<(/?)(p|div|br|li|ul|ol|h[1-6]|tr|table|section|article|header|footer|blockquote|pre)\b[^>]*>")
        .case_insensitive(true)
        .build()
        .expect("static regex")
});

static TAG_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"<[^>]*>").expect("static regex"));

static LINK_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::RegexBuilder::new(r#"<a\s[^>]*href\s*=\s*["']([^"']*)["'][^>]*>(.*?)</a>"#)
        .case_insensitive(true)
        .dot_matches_new_line(true)
        .build()
        .expect("static regex")
});

/// Strip HTML to readable text: drop script/style, break on block tags,
/// strip remaining tags, decode entities, squeeze blank runs.
pub fn strip_html(html: &str) -> String {
    let no_scripts = SCRIPT_STYLE_RE.replace_all(html, " ");
    let with_breaks = BLOCK_TAG_RE.replace_all(&no_scripts, "\n");
    let no_tags = TAG_RE.replace_all(&with_breaks, " ");
    let decoded = super::encode::html_unescape_str(&no_tags);
    // Collapse horizontal whitespace, keep single newlines.
    let mut out = String::with_capacity(decoded.len());
    let mut blank_lines = 0;
    for line in decoded.lines() {
        let squeezed = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if squeezed.is_empty() {
            blank_lines += 1;
            if blank_lines > 1 {
                continue;
            }
        } else {
            blank_lines = 0;
        }
        out.push_str(&squeezed);
        out.push('\n');
    }
    out.trim().to_string()
}

pub async fn web_fetch(state: &AppState, args: &Value) -> Result<Value, ExecError> {
    let url = arg_str(args, "url")?;
    let max_bytes = arg_i64_opt(args, "max_bytes").unwrap_or(65536);
    if !(1..=131072).contains(&max_bytes) {
        return Err(ExecError::execution("max_bytes must be in 1..=131072"));
    }
    let resp = guarded_request(
        state,
        Method::GET,
        url,
        HeaderMap::new(),
        None,
        HARD_BODY_CAP,
    )
    .await?;
    let raw = String::from_utf8_lossy(&resp.body).to_string();
    let is_html = resp
        .content_type
        .as_deref()
        .map(|ct| ct.contains("html"))
        .unwrap_or(false)
        || raw.trim_start().to_lowercase().starts_with("<!doctype html")
        || raw.trim_start().to_lowercase().starts_with("<html");
    let title = if is_html {
        TITLE_RE.captures(&raw).map(|c| {
            super::encode::html_unescape_str(c[1].trim())
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
    } else {
        None
    };
    let text = if is_html { strip_html(&raw) } else { raw };
    let (text, cut) = truncate_str(&text, max_bytes as usize);
    Ok(json!({
        "status": resp.status,
        "content_type": resp.content_type,
        "title": title,
        "text": text,
        "truncated": resp.truncated || cut,
        "final_url": resp.final_url,
    }))
}

pub async fn http_check(state: &AppState, args: &Value) -> Result<Value, ExecError> {
    let url = arg_str(args, "url")?;
    let start = std::time::Instant::now();
    // HEAD first, GET fallback.
    let head = guarded_request(state, Method::HEAD, url, HeaderMap::new(), None, 1024).await;
    let resp = match head {
        Ok(r) if r.status != 405 && r.status != 501 => r,
        _ => guarded_request(state, Method::GET, url, HeaderMap::new(), None, 1024).await?,
    };
    let latency_ms = start.elapsed().as_millis() as u64;
    let get_header = |name: &str| -> Option<String> {
        resp.headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string())
    };
    Ok(json!({
        "status": resp.status,
        "ok": (200..400).contains(&resp.status),
        "latency_ms": latency_ms,
        "headers": {
            "content_type": get_header("content-type"),
            "server": get_header("server"),
            "content_length": get_header("content-length"),
        },
    }))
}

pub fn url_parse(args: &Value) -> Result<Value, ExecError> {
    let raw = arg_str(args, "url")?;
    let url = url::Url::parse(raw)
        .map_err(|e| ExecError::execution(format!("invalid url: {}", e)))?;
    let mut query = Map::new();
    for (k, v) in url.query_pairs() {
        query.insert(k.to_string(), json!(v));
    }
    Ok(json!({
        "scheme": url.scheme(),
        "host": url.host_str(),
        "port": url.port_or_known_default(),
        "path": url.path(),
        "query": query,
        "fragment": url.fragment(),
    }))
}

pub fn url_build(args: &Value) -> Result<Value, ExecError> {
    let base = arg_str(args, "base")?;
    let mut url = url::Url::parse(base)
        .map_err(|e| ExecError::execution(format!("invalid base url: {}", e)))?;
    if let Some(path) = arg_str_opt(args, "path") {
        url = url
            .join(path)
            .map_err(|e| ExecError::execution(format!("cannot join path '{}': {}", path, e)))?;
    }
    if let Some(query) = args.get("query").and_then(|v| v.as_object()) {
        let mut pairs = url.query_pairs_mut();
        for (k, v) in query {
            let s = match v {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            pairs.append_pair(k, &s);
        }
    }
    Ok(json!({ "url": url.to_string() }))
}

pub fn html_to_text_tool(args: &Value) -> Result<Value, ExecError> {
    let html = arg_str(args, "html")?;
    Ok(json!({ "text": strip_html(html) }))
}

pub fn html_extract_links(args: &Value) -> Result<Value, ExecError> {
    let html = arg_str(args, "html")?;
    let base_url = arg_str_opt(args, "base_url")
        .map(|b| url::Url::parse(b).map_err(|e| ExecError::execution(format!("invalid base_url: {}", e))))
        .transpose()?;
    let mut links = Vec::new();
    for caps in LINK_RE.captures_iter(html).take(500) {
        let href_raw = caps[1].trim().to_string();
        let href = match &base_url {
            Some(base) => base
                .join(&href_raw)
                .map(|u| u.to_string())
                .unwrap_or(href_raw),
            None => href_raw,
        };
        let text = strip_html(&caps[2]).split_whitespace().collect::<Vec<_>>().join(" ");
        links.push(json!({ "href": href, "text": text }));
    }
    Ok(json!({ "links": links }))
}

/// Pure robots.txt evaluation: takes the file CONTENT, not a URL.
/// Longest-path-match; Allow wins ties (Google semantics, simplified).
pub fn robots_check(args: &Value) -> Result<Value, ExecError> {
    let robots = arg_str(args, "robots_txt")?;
    let user_agent = arg_str_opt(args, "user_agent").unwrap_or("*").to_lowercase();
    let path = arg_str(args, "path")?;

    struct Group {
        agents: Vec<String>,
        rules: Vec<(bool, String)>, // (allow, path-prefix)
    }
    let mut groups: Vec<Group> = Vec::new();
    let mut current: Option<Group> = None;
    let mut last_was_agent = false;
    for line in robots.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let (key, value) = match line.split_once(':') {
            Some((k, v)) => (k.trim().to_lowercase(), v.trim().to_string()),
            None => continue,
        };
        match key.as_str() {
            "user-agent" => {
                if last_was_agent {
                    if let Some(g) = current.as_mut() {
                        g.agents.push(value.to_lowercase());
                    }
                } else {
                    if let Some(g) = current.take() {
                        groups.push(g);
                    }
                    current = Some(Group {
                        agents: vec![value.to_lowercase()],
                        rules: Vec::new(),
                    });
                }
                last_was_agent = true;
            }
            "allow" | "disallow" => {
                last_was_agent = false;
                if let Some(g) = current.as_mut() {
                    g.rules.push((key == "allow", value));
                }
            }
            _ => {
                last_was_agent = false;
            }
        }
    }
    if let Some(g) = current.take() {
        groups.push(g);
    }

    // Pick the group with the most specific matching agent token; * has
    // specificity 0 and acts as the fallback.
    let mut best: Option<(usize, &Group)> = None;
    for g in &groups {
        for agent in &g.agents {
            let specificity = if agent == "*" {
                Some(0)
            } else if user_agent.contains(agent.as_str()) {
                Some(agent.len())
            } else {
                None
            };
            if let Some(s) = specificity {
                if best.map(|(bs, _)| s > bs).unwrap_or(true) {
                    best = Some((s, g));
                }
            }
        }
    }

    let allowed = match best {
        None => true, // no applicable group -> allowed
        Some((_, group)) => {
            // Longest match wins; Allow beats Disallow on equal length.
            let mut best_len = 0usize;
            let mut verdict = true; // no matching rule -> allowed
            for (allow, rule_path) in &group.rules {
                if rule_path.is_empty() {
                    continue; // "Disallow:" with empty value = allow all
                }
                if path_matches(path, rule_path) {
                    let l = rule_path.len();
                    if l > best_len || (l == best_len && *allow && !verdict) {
                        best_len = l;
                        verdict = *allow;
                    }
                }
            }
            verdict
        }
    };
    Ok(json!({ "allowed": allowed }))
}

/// Prefix match with simple '*' wildcard and '$' end-anchor support.
fn path_matches(path: &str, pattern: &str) -> bool {
    let (pattern, anchored) = match pattern.strip_suffix('$') {
        Some(p) => (p, true),
        None => (pattern, false),
    };
    let parts: Vec<&str> = pattern.split('*').collect();
    let mut pos = 0usize;
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() {
            continue;
        }
        if i == 0 {
            if !path[pos..].starts_with(part) {
                return false;
            }
            pos += part.len();
        } else {
            match path[pos..].find(part) {
                Some(found) => pos += found + part.len(),
                None => return false,
            }
        }
    }
    if anchored {
        // Last literal part must reach the end of the path.
        if pattern.ends_with('*') {
            true
        } else {
            pos == path.len()
        }
    } else {
        true
    }
}

pub async fn dns_lookup(args: &Value) -> Result<Value, ExecError> {
    let hostname = arg_str(args, "hostname")?.trim();
    if hostname.is_empty() || hostname.len() > 253 {
        return Err(ExecError::execution("hostname is empty or too long"));
    }
    let addrs = tokio::net::lookup_host((hostname, 0))
        .await
        .map_err(|e| ExecError::execution(format!("cannot resolve '{}': {}", hostname, e)))?;
    let mut out: Vec<String> = addrs.map(|a| a.ip().to_string()).collect();
    out.sort();
    out.dedup();
    Ok(json!({ "addresses": out }))
}

pub fn ip_calc(args: &Value) -> Result<Value, ExecError> {
    let cidr = arg_str(args, "cidr")?.trim();
    let (ip_str, prefix_str) = cidr
        .split_once('/')
        .ok_or_else(|| ExecError::execution("cidr must look like '10.0.0.0/24'"))?;
    let ip: Ipv4Addr = ip_str
        .parse()
        .map_err(|_| ExecError::execution(format!("'{}' is not a valid IPv4 address", ip_str)))?;
    let prefix: u32 = prefix_str
        .parse()
        .map_err(|_| ExecError::execution("prefix must be 0..=32"))?;
    if prefix > 32 {
        return Err(ExecError::execution("prefix must be 0..=32"));
    }
    let mask: u32 = if prefix == 0 { 0 } else { u32::MAX << (32 - prefix) };
    let ip_u = u32::from(ip);
    let network = ip_u & mask;
    let broadcast = network | !mask;
    let (first, last, hosts): (u32, u32, u64) = match prefix {
        32 => (network, network, 1),
        31 => (network, broadcast, 2),
        _ => (network + 1, broadcast - 1, (broadcast - network - 1) as u64),
    };
    Ok(json!({
        "network": Ipv4Addr::from(network).to_string(),
        "broadcast": Ipv4Addr::from(broadcast).to_string(),
        "first_host": Ipv4Addr::from(first).to_string(),
        "last_host": Ipv4Addr::from(last).to_string(),
        "hosts": hosts,
        "netmask": Ipv4Addr::from(mask).to_string(),
        "prefix": prefix,
    }))
}

pub fn ip_validate(args: &Value) -> Result<Value, ExecError> {
    let ip_str = arg_str(args, "ip")?.trim();
    match ip_str.parse::<IpAddr>() {
        Ok(ip) => {
            let is_private = match ip {
                IpAddr::V4(v4) => v4.is_private(),
                IpAddr::V6(v6) => (v6.segments()[0] & 0xFE00) == 0xFC00,
            };
            Ok(json!({
                "valid": true,
                "version": if ip.is_ipv4() { 4 } else { 6 },
                "is_private": is_private,
                "is_loopback": ip.is_loopback(),
            }))
        }
        Err(_) => Ok(json!({
            "valid": false,
            "version": Value::Null,
            "is_private": false,
            "is_loopback": false,
        })),
    }
}

pub fn mime_lookup(args: &Value) -> Result<Value, ExecError> {
    let filename = arg_str(args, "filename")?;
    let mime = mime_guess::from_path(filename)
        .first_or_octet_stream()
        .to_string();
    Ok(json!({ "mime": mime }))
}
