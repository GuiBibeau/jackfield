//! Catalog: load `catalog/*.json` from disk (embedded copy as fallback when
//! the disk dir is absent), validate every manifest, compile params schemas.

pub mod manifest;

use include_dir::{include_dir, Dir};
use manifest::{ExecutorSpec, HttpConfig, ToolManifest};
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

static EMBEDDED_CATALOG: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/catalog");

pub struct CatalogTool {
    pub manifest: ToolManifest,
    pub validator: jsonschema::Validator,
}

#[derive(Default)]
pub struct Catalog {
    pub tools: Vec<Arc<CatalogTool>>,
    pub by_name: HashMap<String, Arc<CatalogTool>>,
}

#[derive(Default)]
pub struct LoadReport {
    /// Hard problems: manifest rejected (skipped at boot, fatal for --validate).
    pub problems: Vec<String>,
    /// Soft problems: manifest loaded, but the catalog agent should fix these.
    pub warnings: Vec<String>,
    pub loaded: usize,
    pub source: &'static str, // "disk" | "embedded"
}

impl Catalog {
    pub fn load(dir: &Path) -> (Catalog, LoadReport) {
        if dir.is_dir() {
            let mut files: Vec<(String, String)> = Vec::new();
            let mut report = LoadReport {
                source: "disk",
                ..Default::default()
            };
            let entries = match std::fs::read_dir(dir) {
                Ok(e) => e,
                Err(e) => {
                    report
                        .problems
                        .push(format!("cannot read catalog dir {}: {}", dir.display(), e));
                    return (Catalog::default(), report);
                }
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("json") {
                    continue;
                }
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("<file>")
                    .to_string();
                match std::fs::read_to_string(&path) {
                    Ok(content) => files.push((name, content)),
                    Err(e) => report.problems.push(format!("{}: cannot read: {}", name, e)),
                }
            }
            files.sort_by(|a, b| a.0.cmp(&b.0));
            let catalog = Self::from_files(files, &mut report);
            (catalog, report)
        } else {
            let mut report = LoadReport {
                source: "embedded",
                ..Default::default()
            };
            let mut files: Vec<(String, String)> = EMBEDDED_CATALOG
                .files()
                .filter(|f| f.path().extension().and_then(|e| e.to_str()) == Some("json"))
                .filter_map(|f| {
                    f.contents_utf8()
                        .map(|c| (f.path().display().to_string(), c.to_string()))
                })
                .collect();
            files.sort_by(|a, b| a.0.cmp(&b.0));
            let catalog = Self::from_files(files, &mut report);
            (catalog, report)
        }
    }

    fn from_files(files: Vec<(String, String)>, report: &mut LoadReport) -> Catalog {
        let mut catalog = Catalog::default();
        for (file, content) in files {
            let parsed: Result<Vec<ToolManifest>, _> = serde_json::from_str(&content);
            let manifests = match parsed {
                Ok(m) => m,
                Err(e) => {
                    report
                        .problems
                        .push(format!("{}: not a JSON array of manifests: {}", file, e));
                    continue;
                }
            };
            for m in manifests {
                let label = format!("{}:{}", file, m.name);
                if catalog.by_name.contains_key(&m.name) {
                    report
                        .problems
                        .push(format!("{}: duplicate tool name '{}'", label, m.name));
                    continue;
                }
                let mut problems = Vec::new();
                let mut warnings = Vec::new();
                validate_manifest(&m, &mut problems, &mut warnings);
                for w in warnings {
                    report.warnings.push(format!("{}: {}", label, w));
                }
                if !problems.is_empty() {
                    for p in problems {
                        report.problems.push(format!("{}: {}", label, p));
                    }
                    continue;
                }
                let validator = match jsonschema::validator_for(&m.params_schema) {
                    Ok(v) => v,
                    Err(e) => {
                        report
                            .problems
                            .push(format!("{}: params_schema does not compile: {}", label, e));
                        continue;
                    }
                };
                // Examples should actually validate (soft check).
                for (i, ex) in m.examples.iter().enumerate() {
                    if !validator.is_valid(&ex.args) {
                        report.warnings.push(format!(
                            "{}: examples[{}].args does not validate against params_schema",
                            label, i
                        ));
                    }
                }
                let tool = Arc::new(CatalogTool {
                    manifest: m,
                    validator,
                });
                catalog
                    .by_name
                    .insert(tool.manifest.name.clone(), tool.clone());
                catalog.tools.push(tool);
                report.loaded += 1;
            }
        }
        catalog
            .tools
            .sort_by(|a, b| a.manifest.name.cmp(&b.manifest.name));
        catalog
    }

    pub fn categories(&self) -> Vec<(String, usize)> {
        let mut map: std::collections::BTreeMap<String, usize> = Default::default();
        for t in &self.tools {
            *map.entry(t.manifest.category.clone()).or_insert(0) += 1;
        }
        map.into_iter().collect()
    }
}

fn name_ok(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.len() < 3 || bytes.len() > 64 {
        return false;
    }
    if !bytes[0].is_ascii_lowercase() {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
}

fn validate_manifest(m: &ToolManifest, problems: &mut Vec<String>, warnings: &mut Vec<String>) {
    if !name_ok(&m.name) {
        problems.push(format!(
            "name '{}' must match ^[a-z][a-z0-9_]{{2,63}}$",
            m.name
        ));
    }
    if m.title.trim().is_empty() {
        problems.push("title is empty".into());
    }
    if m.description.trim().is_empty() {
        problems.push("description is empty".into());
    }
    if m.category.trim().is_empty() {
        problems.push("category is empty".into());
    }
    if m.price_credits < 1 {
        problems.push("price_credits must be an integer >= 1".into());
    }
    if m.timeout_ms == 0 || m.timeout_ms > 600_000 {
        problems.push("timeout_ms must be in 1..=600000".into());
    }
    validate_params_schema(&m.params_schema, problems, warnings);
    match &m.executor {
        ExecutorSpec::Builtin { handler, config } => {
            if let Err(e) = crate::exec::builtin::validate(handler, config) {
                problems.push(e);
            }
        }
        ExecutorSpec::Http { config } => {
            validate_http_config(config, &m.params_schema, problems, warnings);
        }
        ExecutorSpec::Wasm { .. } => {
            warnings.push("wasm executor is a v2 slot; invocations will fail".into());
        }
    }
}

fn validate_params_schema(schema: &Value, problems: &mut Vec<String>, warnings: &mut Vec<String>) {
    let obj = match schema.as_object() {
        Some(o) => o,
        None => {
            problems.push("params_schema must be a JSON object".into());
            return;
        }
    };
    if obj.get("type").and_then(|t| t.as_str()) != Some("object") {
        problems.push("params_schema must have \"type\": \"object\"".into());
    }
    if obj.get("additionalProperties") != Some(&Value::Bool(false)) {
        warnings.push("params_schema should set additionalProperties: false".into());
    }
    if let Some(props) = obj.get("properties").and_then(|p| p.as_object()) {
        for (k, v) in props {
            let has_desc = v
                .get("description")
                .and_then(|d| d.as_str())
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);
            if !has_desc {
                warnings.push(format!("property '{}' has no description", k));
            }
        }
    }
}

fn schema_properties(schema: &Value) -> Vec<String> {
    schema
        .get("properties")
        .and_then(|p| p.as_object())
        .map(|o| o.keys().cloned().collect())
        .unwrap_or_default()
}

const HTTP_METHODS: [&str; 6] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD"];

fn validate_http_config(
    cfg: &HttpConfig,
    schema: &Value,
    problems: &mut Vec<String>,
    warnings: &mut Vec<String>,
) {
    if !HTTP_METHODS.contains(&cfg.method.to_uppercase().as_str()) {
        problems.push(format!("http method '{}' not allowed", cfg.method));
    }
    if !(cfg.url.starts_with("http://") || cfg.url.starts_with("https://")) {
        problems.push(format!("http url must be http(s): '{}'", cfg.url));
    }
    // With every placeholder swapped for a dummy value the URL must parse.
    let dummy = crate::exec::http::PLACEHOLDER_RE.replace_all(&cfg.url, "x");
    if url::Url::parse(&dummy).is_err() {
        problems.push(format!("http url does not parse: '{}'", cfg.url));
    }
    if let Some(resp) = &cfg.response {
        if let Some(pick) = &resp.pick {
            if !pick.is_empty() && !pick.starts_with('/') {
                problems.push(format!(
                    "response.pick must be an RFC6901 pointer starting with '/': '{}'",
                    pick
                ));
            }
        }
        if let Some(mb) = resp.max_bytes {
            if mb == 0 || mb > 512 * 1024 {
                problems.push("response.max_bytes must be in 1..=524288".into());
            }
        }
    }
    // Placeholder names should exist in the schema (soft check).
    let props = schema_properties(schema);
    let mut check = |template: &str, where_: &str| {
        for cap in crate::exec::http::PLACEHOLDER_RE.captures_iter(template) {
            let name = &cap[1];
            if !props.iter().any(|p| p == name) {
                warnings.push(format!(
                    "{} references placeholder '{{{}}}' not present in params_schema",
                    where_, name
                ));
            }
        }
    };
    check(&cfg.url, "url");
    for (k, v) in &cfg.query {
        check(v, &format!("query.{}", k));
    }
    for (k, v) in &cfg.headers {
        check(v, &format!("headers.{}", k));
    }
    if let Some(body) = &cfg.body {
        for s in collect_strings(body) {
            check(&s, "body");
        }
    }
}

fn collect_strings(v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Array(a) => {
            for x in a {
                out.extend(collect_strings(x));
            }
        }
        Value::Object(o) => {
            for x in o.values() {
                out.extend(collect_strings(x));
            }
        }
        _ => {}
    }
    out
}
