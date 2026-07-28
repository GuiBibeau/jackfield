//! GET /v1/usage, /v1/usage/timeseries, /v1/admin/stats.

use crate::billing;
use crate::error::ApiError;
use crate::state::AppState;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::Json;
use chrono::{DurationRound, TimeDelta, Utc};
use serde::Deserialize;
use serde_json::{json, Value};

fn bearer(headers: &HeaderMap) -> Option<String> {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(|v| v.trim().to_string())
}

fn require_key(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<billing::ApiKeyRecord, ApiError> {
    let token = bearer(headers)
        .ok_or_else(|| ApiError::Unauthorized("missing Authorization: Bearer <key>".into()))?;
    billing::lookup_key(&state.db, &token)
        .map_err(ApiError::Internal)?
        .ok_or_else(|| ApiError::Unauthorized("unknown or malformed API key".into()))
}

#[derive(Deserialize, Default)]
pub struct UsageQuery {
    pub limit: Option<usize>,
    pub since: Option<String>,
}

pub async fn usage(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<UsageQuery>,
) -> Result<Json<Value>, ApiError> {
    let key = require_key(&state, &headers)?;
    let limit = params.limit.unwrap_or(50).min(500);
    let since = match &params.since {
        Some(s) => Some(
            chrono::DateTime::parse_from_rfc3339(s)
                .map_err(|_| ApiError::BadRequest("'since' must be RFC3339".into()))?
                .with_timezone(&Utc)
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        ),
        None => None,
    };
    let since_clause = since.clone().unwrap_or_else(|| "0000".to_string());

    let (summary, invocations) = state
        .db
        .with(|conn| {
            let summary = conn.query_row(
                "SELECT COUNT(*),
                        COALESCE(SUM(CASE WHEN status = 'ok' THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN status != 'ok' THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(credits_micro), 0),
                        COALESCE(AVG(latency_ms), 0.0)
                 FROM invocations WHERE key_id = ?1 AND ts >= ?2",
                rusqlite::params![key.id, since_clause],
                |r| {
                    Ok(json!({
                        "count": r.get::<_, i64>(0)?,
                        "ok_count": r.get::<_, i64>(1)?,
                        "error_count": r.get::<_, i64>(2)?,
                        "credits_spent_micro": r.get::<_, i64>(3)?,
                        "avg_latency_ms": r.get::<_, f64>(4)?,
                    }))
                },
            )?;
            let mut stmt = conn.prepare(
                "SELECT id, ts, tool, status, credits_micro, latency_ms, error_code, source
                 FROM invocations WHERE key_id = ?1 AND ts >= ?2
                 ORDER BY ts DESC LIMIT ?3",
            )?;
            let rows = stmt
                .query_map(
                    rusqlite::params![key.id, since_clause, limit as i64],
                    |r| {
                        Ok(json!({
                            "id": r.get::<_, String>(0)?,
                            "ts": r.get::<_, String>(1)?,
                            "tool": r.get::<_, String>(2)?,
                            "status": r.get::<_, String>(3)?,
                            "credits_micro": r.get::<_, i64>(4)?,
                            "latency_ms": r.get::<_, i64>(5)?,
                            "error_code": r.get::<_, Option<String>>(6)?,
                            "source": r.get::<_, String>(7)?,
                        }))
                    },
                )?
                .collect::<Result<Vec<Value>, _>>()?;
            Ok((summary, rows))
        })
        .map_err(ApiError::Internal)?;

    Ok(Json(json!({
        "ok": true,
        "summary": summary,
        "invocations": invocations,
    })))
}

#[derive(Deserialize, Default)]
pub struct TimeseriesQuery {
    pub hours: Option<i64>,
}

pub async fn timeseries(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<TimeseriesQuery>,
) -> Result<Json<Value>, ApiError> {
    let key = require_key(&state, &headers)?;
    let hours = params.hours.unwrap_or(24).clamp(1, 24 * 30);
    let now_hour = Utc::now()
        .duration_trunc(TimeDelta::hours(1))
        .map_err(|e| ApiError::Internal(anyhow::anyhow!(e)))?;
    let start = now_hour - TimeDelta::hours(hours - 1);
    let start_str = start.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);

    let rows: Vec<(String, i64, i64, i64, f64)> = state
        .db
        .with(|conn| {
            let mut stmt = conn.prepare(
                "SELECT strftime('%Y-%m-%dT%H:00:00Z', ts) AS bucket,
                        COUNT(*),
                        COALESCE(SUM(CASE WHEN status != 'ok' THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(credits_micro), 0),
                        COALESCE(AVG(latency_ms), 0.0)
                 FROM invocations WHERE key_id = ?1 AND ts >= ?2
                 GROUP BY bucket ORDER BY bucket",
            )?;
            let rows = stmt
                .query_map(rusqlite::params![key.id, start_str], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, f64>(4)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .map_err(ApiError::Internal)?;

    let by_bucket: std::collections::HashMap<String, &(String, i64, i64, i64, f64)> =
        rows.iter().map(|r| (r.0.clone(), r)).collect();

    // Zero-filled hour buckets, oldest first.
    let mut points = Vec::with_capacity(hours as usize);
    for i in 0..hours {
        let t = start + TimeDelta::hours(i);
        let label = t.format("%Y-%m-%dT%H:00:00Z").to_string();
        match by_bucket.get(&label) {
            Some((_, count, errors, credits, avg)) => points.push(json!({
                "t": label,
                "count": count,
                "errors": errors,
                "credits_micro": credits,
                "avg_latency_ms": avg,
            })),
            None => points.push(json!({
                "t": label,
                "count": 0,
                "errors": 0,
                "credits_micro": 0,
                "avg_latency_ms": 0.0,
            })),
        }
    }

    Ok(Json(json!({
        "ok": true,
        "bucket": "hour",
        "points": points,
    })))
}

pub async fn admin_stats(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let token = bearer(&headers)
        .ok_or_else(|| ApiError::Unauthorized("admin token required".into()))?;
    if token != state.config.admin_token {
        return Err(ApiError::Unauthorized("admin token required".into()));
    }
    let day_ago = (Utc::now() - TimeDelta::hours(24))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let stats = state
        .db
        .with(|conn| {
            let keys: i64 = conn.query_row("SELECT COUNT(*) FROM keys", [], |r| r.get(0))?;
            let (invocations_24h, credits_24h): (i64, i64) = conn.query_row(
                "SELECT COUNT(*), COALESCE(SUM(credits_micro), 0) FROM invocations WHERE ts >= ?1",
                [&day_ago],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let mut stmt = conn.prepare(
                "SELECT tool, COUNT(*) AS c FROM invocations WHERE ts >= ?1
                 GROUP BY tool ORDER BY c DESC LIMIT 5",
            )?;
            let top_tools: Vec<Value> = stmt
                .query_map([&day_ago], |r| {
                    Ok(json!({
                        "tool": r.get::<_, String>(0)?,
                        "count": r.get::<_, i64>(1)?,
                    }))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let payments_24h: i64 = conn.query_row(
                "SELECT COUNT(*) FROM payments WHERE ts >= ?1",
                [&day_ago],
                |r| r.get(0),
            )?;
            Ok(json!({
                "ok": true,
                "keys": keys,
                "invocations_24h": invocations_24h,
                "credits_charged_24h_micro": credits_24h,
                "top_tools": top_tools,
                "payments_24h": payments_24h,
            }))
        })
        .map_err(ApiError::Internal)?;
    Ok(Json(stats))
}
