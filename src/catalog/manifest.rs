//! Serde types matching CATALOG_SPEC.md exactly.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ToolManifest {
    pub name: String,
    pub title: String,
    pub description: String,
    pub category: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub price_credits: u64,
    pub timeout_ms: u64,
    pub params_schema: Value,
    #[serde(default)]
    pub examples: Vec<Example>,
    pub executor: ExecutorSpec,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Example {
    pub args: Value,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ExecutorSpec {
    Builtin {
        handler: String,
        #[serde(default)]
        config: Value,
    },
    Http {
        config: HttpConfig,
    },
    Wasm {
        #[serde(default)]
        config: Value,
    },
}

impl ExecutorSpec {
    pub fn kind_str(&self) -> &'static str {
        match self {
            ExecutorSpec::Builtin { .. } => "builtin",
            ExecutorSpec::Http { .. } => "http",
            ExecutorSpec::Wasm { .. } => "wasm",
        }
    }
}

fn default_method() -> String {
    "GET".to_string()
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct HttpConfig {
    #[serde(default = "default_method")]
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub query: BTreeMap<String, String>,
    #[serde(default)]
    pub body: Option<Value>,
    #[serde(default)]
    pub response: Option<ResponseSpec>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct ResponseSpec {
    #[serde(default)]
    pub pick: Option<String>,
    #[serde(default)]
    pub max_bytes: Option<usize>,
}
