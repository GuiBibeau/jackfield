//! text family: text_transform, text_stats, text_split, template_render,
//! regex_op, lorem_ipsum, diff_text.

use super::{arg_i64_opt, arg_str, arg_str_opt};
use crate::exec::ExecError;
use serde_json::{json, Value};

const PATTERN_CAP: usize = 500;
const EXTRACT_CAP: usize = 500;

/// Split into lowercase words on non-alphanumerics and camelCase boundaries.
fn words_of(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for c in text.chars() {
        if c.is_alphanumeric() {
            if c.is_uppercase() && prev_lower && !cur.is_empty() {
                words.push(cur.to_lowercase());
                cur = String::new();
            }
            prev_lower = c.is_lowercase() || c.is_numeric();
            cur.push(c);
        } else {
            prev_lower = false;
            if !cur.is_empty() {
                words.push(cur.to_lowercase());
                cur = String::new();
            }
        }
    }
    if !cur.is_empty() {
        words.push(cur.to_lowercase());
    }
    words
}

fn title_case_word(w: &str) -> String {
    let mut chars = w.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

pub fn transform(config: &Value, args: &Value) -> Result<Value, ExecError> {
    let text = arg_str(args, "text")?;
    let op = config.get("op").and_then(|v| v.as_str()).unwrap_or("");
    let out = match op {
        "upper" => text.to_uppercase(),
        "lower" => text.to_lowercase(),
        "title" => text
            .split_whitespace()
            .map(|w| title_case_word(&w.to_lowercase()))
            .collect::<Vec<_>>()
            .join(" "),
        "snake" => words_of(text).join("_"),
        "camel" => {
            let ws = words_of(text);
            let mut s = String::new();
            for (i, w) in ws.iter().enumerate() {
                if i == 0 {
                    s.push_str(w);
                } else {
                    s.push_str(&title_case_word(w));
                }
            }
            s
        }
        "kebab" => words_of(text).join("-"),
        "reverse" => text.chars().rev().collect(),
        "slugify" => {
            let mut s = String::new();
            let mut last_dash = true;
            for c in text.to_lowercase().chars() {
                if c.is_alphanumeric() {
                    s.push(c);
                    last_dash = false;
                } else if !last_dash {
                    s.push('-');
                    last_dash = true;
                }
            }
            s.trim_matches('-').to_string()
        }
        "trim" => text.trim().to_string(),
        "squeeze" => text.split_whitespace().collect::<Vec<_>>().join(" "),
        other => {
            return Err(ExecError::execution(format!(
                "unknown text_transform op '{}'",
                other
            )))
        }
    };
    Ok(json!({ "text": out }))
}

pub fn stats(args: &Value) -> Result<Value, ExecError> {
    let text = arg_str(args, "text")?;
    let chars = text.chars().count();
    let chars_no_ws = text.chars().filter(|c| !c.is_whitespace()).count();
    let word_list: Vec<&str> = text.split_whitespace().collect();
    let words = word_list.len();
    let lines = if text.is_empty() { 0 } else { text.lines().count() };
    let mut sentences = 0usize;
    let mut in_terminator = false;
    for c in text.chars() {
        if matches!(c, '.' | '!' | '?') {
            if !in_terminator {
                sentences += 1;
            }
            in_terminator = true;
        } else {
            in_terminator = false;
        }
    }
    let avg_word_len = if words == 0 {
        0.0
    } else {
        let total: usize = word_list.iter().map(|w| w.chars().count()).sum();
        (total as f64 / words as f64 * 100.0).round() / 100.0
    };
    Ok(json!({
        "chars": chars,
        "chars_no_ws": chars_no_ws,
        "words": words,
        "lines": lines,
        "sentences": sentences,
        "bytes": text.len(),
        "avg_word_len": avg_word_len,
    }))
}

pub fn split(args: &Value) -> Result<Value, ExecError> {
    let text = arg_str(args, "text")?;
    let delimiter = arg_str(args, "delimiter")?;
    if delimiter.is_empty() {
        return Err(ExecError::execution("delimiter must not be empty"));
    }
    let parts: Vec<&str> = match arg_i64_opt(args, "limit") {
        Some(limit) if limit > 0 => text.splitn(limit as usize, delimiter).collect(),
        _ => text.split(delimiter).collect(),
    };
    Ok(json!({ "parts": parts, "count": parts.len() }))
}

pub fn template_render(args: &Value) -> Result<Value, ExecError> {
    let template = arg_str(args, "template")?;
    let variables = args
        .get("variables")
        .and_then(|v| v.as_object())
        .ok_or_else(|| ExecError::execution("missing or non-object argument 'variables'"))?;
    let mut out = template.to_string();
    for (k, v) in variables {
        let needle = format!("{{{{{}}}}}", k);
        let replacement = match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        out = out.replace(&needle, &replacement);
    }
    Ok(json!({ "text": out }))
}

pub fn regex_op(config: &Value, args: &Value) -> Result<Value, ExecError> {
    let pattern = arg_str(args, "pattern")?;
    let text = arg_str(args, "text")?;
    if pattern.chars().count() > PATTERN_CAP {
        return Err(ExecError::execution(format!(
            "pattern exceeds {} chars",
            PATTERN_CAP
        )));
    }
    let re = regex::Regex::new(pattern)
        .map_err(|e| ExecError::execution(format!("invalid regex pattern: {}", e)))?;
    let op = config.get("op").and_then(|v| v.as_str()).unwrap_or("");
    match op {
        "test" => {
            let first = re.find(text).map(|m| m.as_str().to_string());
            Ok(json!({ "matched": first.is_some(), "first_match": first }))
        }
        "extract" => {
            let mut matches = Vec::new();
            for caps in re.captures_iter(text).take(EXTRACT_CAP) {
                let whole = caps.get(0);
                let groups: Vec<Value> = (1..caps.len())
                    .map(|i| match caps.get(i) {
                        Some(g) => json!(g.as_str()),
                        None => Value::Null,
                    })
                    .collect();
                matches.push(json!({
                    "match": whole.map(|m| m.as_str()).unwrap_or(""),
                    "start": whole.map(|m| m.start()).unwrap_or(0),
                    "groups": groups,
                }));
            }
            Ok(json!({ "matches": matches }))
        }
        "replace" => {
            let replacement = arg_str_opt(args, "replacement").ok_or_else(|| {
                ExecError::execution("regex replace requires the 'replacement' argument")
            })?;
            let replacements = re.find_iter(text).count();
            let out = re.replace_all(text, replacement).to_string();
            Ok(json!({ "text": out, "replacements": replacements }))
        }
        "split" => {
            let parts: Vec<&str> = re.split(text).collect();
            Ok(json!({ "parts": parts }))
        }
        other => Err(ExecError::execution(format!(
            "unknown regex_op '{}'",
            other
        ))),
    }
}

const LOREM: &[&str] = &[
    "lorem", "ipsum", "dolor", "sit", "amet", "consectetur", "adipiscing", "elit", "sed", "do",
    "eiusmod", "tempor", "incididunt", "ut", "labore", "et", "dolore", "magna", "aliqua", "enim",
    "ad", "minim", "veniam", "quis", "nostrud", "exercitation", "ullamco", "laboris", "nisi",
    "aliquip", "ex", "ea", "commodo", "consequat", "duis", "aute", "irure", "in",
    "reprehenderit", "voluptate", "velit", "esse", "cillum", "eu", "fugiat", "nulla", "pariatur",
];

pub fn lorem_ipsum(args: &Value) -> Result<Value, ExecError> {
    let words = arg_i64_opt(args, "words").unwrap_or(50);
    if !(1..=1000).contains(&words) {
        return Err(ExecError::execution("words must be in 1..=1000"));
    }
    let mut out = String::new();
    let mut sentence_pos = 0usize;
    for i in 0..words as usize {
        let w = LOREM[i % LOREM.len()];
        if sentence_pos == 0 {
            out.push_str(&title_case_word(w));
        } else {
            out.push(' ');
            out.push_str(w);
        }
        sentence_pos += 1;
        if sentence_pos >= 9 || i + 1 == words as usize {
            out.push('.');
            if i + 1 < words as usize {
                out.push(' ');
            }
            sentence_pos = 0;
        }
    }
    Ok(json!({ "text": out }))
}

pub fn diff_text(args: &Value) -> Result<Value, ExecError> {
    let old = arg_str(args, "old")?;
    let new = arg_str(args, "new")?;
    let diff = similar::TextDiff::from_lines(old, new);
    let unified = diff
        .unified_diff()
        .context_radius(3)
        .header("old", "new")
        .to_string();
    Ok(json!({ "diff": unified, "changed": old != new }))
}
