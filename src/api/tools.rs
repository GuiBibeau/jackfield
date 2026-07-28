//! GET /v1/tools, /v1/tools/{name}, /v1/categories.

use crate::catalog::CatalogTool;
use crate::error::ApiError;
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

fn summary(tool: &CatalogTool) -> Value {
    let m = &tool.manifest;
    json!({
        "name": m.name,
        "title": m.title,
        "description": m.description,
        "category": m.category,
        "price_credits": m.price_credits as f64,
        "tags": m.tags,
    })
}

#[derive(Deserialize, Default)]
pub struct ListQuery {
    pub q: Option<String>,
    pub category: Option<String>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

pub async fn list(
    State(state): State<AppState>,
    Query(params): Query<ListQuery>,
) -> Result<Json<Value>, ApiError> {
    let q = params.q.as_deref().map(|s| s.to_lowercase());
    let category = params.category.as_deref();
    let filtered: Vec<&std::sync::Arc<CatalogTool>> = state
        .catalog
        .tools
        .iter()
        .filter(|t| {
            let m = &t.manifest;
            if let Some(cat) = category {
                if m.category != cat {
                    return false;
                }
            }
            if let Some(needle) = &q {
                let hit = m.name.to_lowercase().contains(needle)
                    || m.title.to_lowercase().contains(needle)
                    || m.description.to_lowercase().contains(needle)
                    || m.tags.iter().any(|t| t.to_lowercase().contains(needle));
                if !hit {
                    return false;
                }
            }
            true
        })
        .collect();
    let total = filtered.len();
    let limit = params.limit.unwrap_or(500).min(500);
    let offset = params.offset.unwrap_or(0);
    let tools: Vec<Value> = filtered
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|t| summary(t))
        .collect();
    Ok(Json(json!({ "ok": true, "total": total, "tools": tools })))
}

pub async fn get_tool(
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let tool = state
        .catalog
        .by_name
        .get(&name)
        .ok_or_else(|| ApiError::UnknownTool(name.clone()))?;
    let m = &tool.manifest;
    let mut detail = summary(tool);
    if let Some(obj) = detail.as_object_mut() {
        obj.insert("params_schema".into(), m.params_schema.clone());
        obj.insert(
            "examples".into(),
            json!(m.examples.iter().map(|e| json!({ "args": e.args })).collect::<Vec<_>>()),
        );
        obj.insert("timeout_ms".into(), json!(m.timeout_ms));
        obj.insert("executor_kind".into(), json!(m.executor.kind_str()));
    }
    Ok(Json(json!({ "ok": true, "tool": detail })))
}

pub async fn categories(State(state): State<AppState>) -> Json<Value> {
    let categories: Vec<Value> = state
        .catalog
        .categories()
        .into_iter()
        .map(|(name, count)| json!({ "name": name, "count": count }))
        .collect();
    Json(json!({ "ok": true, "categories": categories }))
}
