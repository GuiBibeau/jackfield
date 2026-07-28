//! json_data family.

use super::{arg_str, arg_str_opt};
use crate::exec::ExecError;
use serde_json::{json, Map, Value};

const DIFF_CAP: usize = 200;
const CSV_ROW_CAP: usize = 10_000;

/// Accept a JSON value either as a string (parsed) or as structured JSON.
fn as_json(args: &Value, key: &str) -> Result<Value, ExecError> {
    let v = args
        .get(key)
        .ok_or_else(|| ExecError::execution(format!("missing argument '{}'", key)))?;
    match v {
        Value::String(s) => serde_json::from_str(s)
            .map_err(|e| ExecError::execution(format!("'{}' is not valid JSON: {}", key, e))),
        other => Ok(other.clone()),
    }
}

pub fn query(args: &Value) -> Result<Value, ExecError> {
    let doc = as_json(args, "json")?;
    let pointer = arg_str(args, "pointer")?;
    let value = doc.pointer(pointer).cloned().ok_or_else(|| {
        ExecError::execution(format!("pointer '{}' not found in document", pointer))
    })?;
    Ok(json!({ "value": value }))
}

pub fn format(config: &Value, args: &Value) -> Result<Value, ExecError> {
    let doc = as_json(args, "json")?;
    let style = config.get("style").and_then(|v| v.as_str()).unwrap_or("pretty");
    let out = match style {
        "pretty" => serde_json::to_string_pretty(&doc),
        "minify" => serde_json::to_string(&doc),
        other => {
            return Err(ExecError::execution(format!(
                "unknown json_format style '{}'",
                other
            )))
        }
    }
    .map_err(|e| ExecError::Internal(format!("serialize failed: {}", e)))?;
    Ok(json!({ "json": out }))
}

fn merge_patch(target: &mut Value, patch: &Value) {
    if let Value::Object(patch_obj) = patch {
        if !target.is_object() {
            *target = Value::Object(Map::new());
        }
        let target_obj = target.as_object_mut().expect("just ensured object");
        for (k, v) in patch_obj {
            if v.is_null() {
                target_obj.remove(k);
            } else {
                merge_patch(target_obj.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
    } else {
        *target = patch.clone();
    }
}

pub fn merge(args: &Value) -> Result<Value, ExecError> {
    let mut base = as_json(args, "base")?;
    let patch = as_json(args, "patch")?;
    merge_patch(&mut base, &patch);
    Ok(json!({ "result": base }))
}

fn diff_walk(path: &str, left: &Value, right: &Value, out: &mut Vec<Value>) {
    if out.len() >= DIFF_CAP || left == right {
        return;
    }
    match (left, right) {
        (Value::Object(l), Value::Object(r)) => {
            let mut keys: Vec<&String> = l.keys().chain(r.keys()).collect();
            keys.sort();
            keys.dedup();
            for k in keys {
                let p = format!("{}/{}", path, k.replace('~', "~0").replace('/', "~1"));
                diff_walk(
                    &p,
                    l.get(k).unwrap_or(&Value::Null),
                    r.get(k).unwrap_or(&Value::Null),
                    out,
                );
            }
        }
        (Value::Array(l), Value::Array(r)) => {
            let max = l.len().max(r.len());
            for i in 0..max {
                let p = format!("{}/{}", path, i);
                diff_walk(
                    &p,
                    l.get(i).unwrap_or(&Value::Null),
                    r.get(i).unwrap_or(&Value::Null),
                    out,
                );
            }
        }
        _ => {
            if out.len() < DIFF_CAP {
                out.push(json!({ "path": if path.is_empty() { "/" } else { path }, "left": left, "right": right }));
            }
        }
    }
}

pub fn diff(args: &Value) -> Result<Value, ExecError> {
    let left = as_json(args, "left")?;
    let right = as_json(args, "right")?;
    let mut diffs = Vec::new();
    diff_walk("", &left, &right, &mut diffs);
    Ok(json!({ "equal": diffs.is_empty(), "diffs": diffs }))
}

fn flatten_walk(prefix: &str, v: &Value, delim: &str, out: &mut Map<String, Value>) {
    match v {
        Value::Object(o) if !o.is_empty() => {
            for (k, child) in o {
                let key = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{}{}{}", prefix, delim, k)
                };
                flatten_walk(&key, child, delim, out);
            }
        }
        Value::Array(a) if !a.is_empty() => {
            for (i, child) in a.iter().enumerate() {
                let key = if prefix.is_empty() {
                    i.to_string()
                } else {
                    format!("{}{}{}", prefix, delim, i)
                };
                flatten_walk(&key, child, delim, out);
            }
        }
        leaf => {
            out.insert(prefix.to_string(), leaf.clone());
        }
    }
}

pub fn flatten(args: &Value) -> Result<Value, ExecError> {
    let doc = as_json(args, "json")?;
    let delim = arg_str_opt(args, "delimiter").unwrap_or(".");
    let mut out = Map::new();
    flatten_walk("", &doc, delim, &mut out);
    Ok(json!({ "flat": out }))
}

pub fn schema_validate(args: &Value) -> Result<Value, ExecError> {
    let doc = as_json(args, "json")?;
    let schema = as_json(args, "schema")?;
    let validator = jsonschema::validator_for(&schema)
        .map_err(|e| ExecError::execution(format!("schema does not compile: {}", e)))?;
    let errors: Vec<Value> = validator
        .iter_errors(&doc)
        .take(100)
        .map(|e| json!({ "path": e.instance_path.to_string(), "message": e.to_string() }))
        .collect();
    Ok(json!({ "valid": errors.is_empty(), "errors": errors }))
}

pub fn keys(args: &Value) -> Result<Value, ExecError> {
    let doc = as_json(args, "json")?;
    let pointer = arg_str_opt(args, "pointer").unwrap_or("");
    let target = doc
        .pointer(pointer)
        .ok_or_else(|| ExecError::execution(format!("pointer '{}' not found", pointer)))?;
    let (keys, ty): (Vec<String>, &str) = match target {
        Value::Object(o) => (o.keys().cloned().collect(), "object"),
        Value::Array(a) => ((0..a.len()).map(|i| i.to_string()).collect(), "array"),
        Value::String(_) => (vec![], "string"),
        Value::Number(_) => (vec![], "number"),
        Value::Bool(_) => (vec![], "boolean"),
        Value::Null => (vec![], "null"),
    };
    Ok(json!({ "keys": keys, "type": ty }))
}

fn csv_delimiter(args: &Value) -> Result<u8, ExecError> {
    let d = arg_str_opt(args, "delimiter").unwrap_or(",");
    let bytes = d.as_bytes();
    if bytes.len() != 1 {
        return Err(ExecError::execution("delimiter must be a single ASCII character"));
    }
    Ok(bytes[0])
}

fn cell_to_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

pub fn json_to_csv(args: &Value) -> Result<Value, ExecError> {
    let doc = as_json(args, "json")?;
    let rows = doc
        .as_array()
        .ok_or_else(|| ExecError::execution("json must be an array of objects"))?;
    if rows.len() > CSV_ROW_CAP {
        return Err(ExecError::execution(format!("row cap is {}", CSV_ROW_CAP)));
    }
    // Header = union of keys, first-seen order.
    let mut header: Vec<String> = Vec::new();
    for row in rows {
        let obj = row
            .as_object()
            .ok_or_else(|| ExecError::execution("every array element must be an object"))?;
        for k in obj.keys() {
            if !header.iter().any(|h| h == k) {
                header.push(k.clone());
            }
        }
    }
    let mut writer = csv::WriterBuilder::new()
        .delimiter(csv_delimiter(args)?)
        .from_writer(Vec::new());
    writer
        .write_record(&header)
        .map_err(|e| ExecError::execution(format!("csv write error: {}", e)))?;
    for row in rows {
        let obj = row.as_object().expect("checked above");
        let record: Vec<String> = header
            .iter()
            .map(|h| obj.get(h).map(cell_to_string).unwrap_or_default())
            .collect();
        writer
            .write_record(&record)
            .map_err(|e| ExecError::execution(format!("csv write error: {}", e)))?;
    }
    let bytes = writer
        .into_inner()
        .map_err(|e| ExecError::execution(format!("csv write error: {}", e)))?;
    let csv_text = String::from_utf8(bytes)
        .map_err(|_| ExecError::Internal("csv output was not UTF-8".into()))?;
    Ok(json!({ "csv": csv_text, "rows": rows.len() }))
}

pub fn csv_to_json(args: &Value) -> Result<Value, ExecError> {
    let csv_text = arg_str(args, "csv")?;
    let headers = args
        .get("headers")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(csv_delimiter(args)?)
        .has_headers(headers)
        .flexible(true)
        .from_reader(csv_text.as_bytes());
    let mut rows: Vec<Value> = Vec::new();
    if headers {
        let head: Vec<String> = reader
            .headers()
            .map_err(|e| ExecError::execution(format!("csv parse error: {}", e)))?
            .iter()
            .map(|s| s.to_string())
            .collect();
        for record in reader.records() {
            let record = record.map_err(|e| ExecError::execution(format!("csv parse error: {}", e)))?;
            let mut obj = Map::new();
            for (i, field) in record.iter().enumerate() {
                let key = head
                    .get(i)
                    .cloned()
                    .unwrap_or_else(|| format!("column_{}", i));
                obj.insert(key, json!(field));
            }
            rows.push(Value::Object(obj));
            if rows.len() >= CSV_ROW_CAP {
                break;
            }
        }
    } else {
        for record in reader.records() {
            let record = record.map_err(|e| ExecError::execution(format!("csv parse error: {}", e)))?;
            rows.push(json!(record.iter().collect::<Vec<&str>>()));
            if rows.len() >= CSV_ROW_CAP {
                break;
            }
        }
    }
    Ok(json!({ "count": rows.len(), "rows": rows }))
}

pub fn yaml_to_json(args: &Value) -> Result<Value, ExecError> {
    let yaml = arg_str(args, "yaml")?;
    let value: Value = serde_yaml::from_str(yaml)
        .map_err(|e| ExecError::execution(format!("invalid YAML: {}", e)))?;
    Ok(json!({ "json": value }))
}

pub fn json_to_yaml(args: &Value) -> Result<Value, ExecError> {
    let doc = as_json(args, "json")?;
    let yaml = serde_yaml::to_string(&doc)
        .map_err(|e| ExecError::execution(format!("cannot serialize to YAML: {}", e)))?;
    Ok(json!({ "yaml": yaml }))
}
