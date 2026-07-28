//! GET /v1/usage, /v1/usage/timeseries, /v1/admin/stats.

use crate::billing;
use crate::db::fmt_ts;
use crate::error::ApiError;
use crate::state::AppState;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::Json;
use chrono::{DateTime, DurationRound, TimeDelta, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;

fn bearer(headers: &HeaderMap) -> Option<String> {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(|v| v.trim().to_string())
}

async fn require_key(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<billing::ApiKeyRecord, ApiError> {
    let token = bearer(headers)
        .ok_or_else(|| ApiError::Unauthorized("missing Authorization: Bearer <key>".into()))?;
    billing::lookup_key(&state.db, &token)
        .await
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
    let key = require_key(&state, &headers).await?;
    let limit = params.limit.unwrap_or(50).min(500);
    let since: DateTime<Utc> = match &params.since {
        Some(s) => chrono::DateTime::parse_from_rfc3339(s)
            .map_err(|_| ApiError::BadRequest("'since' must be RFC3339".into()))?
            .with_timezone(&Utc),
        None => DateTime::<Utc>::UNIX_EPOCH,
    };

    let summary_row = sqlx::query(
        "SELECT COUNT(*),
                COALESCE(SUM(CASE WHEN status = 'ok' THEN 1 ELSE 0 END), 0)::BIGINT,
                COALESCE(SUM(CASE WHEN status != 'ok' THEN 1 ELSE 0 END), 0)::BIGINT,
                COALESCE(SUM(credits_micro), 0)::BIGINT,
                COALESCE(AVG(latency_ms), 0.0)::DOUBLE PRECISION
         FROM invocations WHERE key_id = $1 AND ts >= $2",
    )
    .bind(&key.id)
    .bind(since)
    .fetch_one(state.db.pool())
    .await
    .map_err(|e| ApiError::Internal(e.into()))?;
    let summary = json!({
        "count": summary_row.get::<i64, _>(0),
        "ok_count": summary_row.get::<i64, _>(1),
        "error_count": summary_row.get::<i64, _>(2),
        "credits_spent_micro": summary_row.get::<i64, _>(3),
        "avg_latency_ms": summary_row.get::<f64, _>(4),
    });

    let rows = sqlx::query(
        "SELECT id, ts, tool, status, credits_micro, latency_ms, error_code, source
         FROM invocations WHERE key_id = $1 AND ts >= $2
         ORDER BY ts DESC LIMIT $3",
    )
    .bind(&key.id)
    .bind(since)
    .bind(limit as i64)
    .fetch_all(state.db.pool())
    .await
    .map_err(|e| ApiError::Internal(e.into()))?;
    let invocations: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<String, _>(0),
                "ts": fmt_ts(r.get::<DateTime<Utc>, _>(1)),
                "tool": r.get::<String, _>(2),
                "status": r.get::<String, _>(3),
                "credits_micro": r.get::<i64, _>(4),
                "latency_ms": r.get::<i64, _>(5),
                "error_code": r.get::<Option<String>, _>(6),
                "source": r.get::<String, _>(7),
            })
        })
        .collect();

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
    let key = require_key(&state, &headers).await?;
    let hours = params.hours.unwrap_or(24).clamp(1, 24 * 30);
    let now_hour = Utc::now()
        .duration_trunc(TimeDelta::hours(1))
        .map_err(|e| ApiError::Internal(anyhow::anyhow!(e)))?;
    let start = now_hour - TimeDelta::hours(hours - 1);

    let rows = sqlx::query(
        "SELECT date_trunc('hour', ts) AS bucket,
                COUNT(*),
                COALESCE(SUM(CASE WHEN status != 'ok' THEN 1 ELSE 0 END), 0)::BIGINT,
                COALESCE(SUM(credits_micro), 0)::BIGINT,
                COALESCE(AVG(latency_ms), 0.0)::DOUBLE PRECISION
         FROM invocations WHERE key_id = $1 AND ts >= $2
         GROUP BY bucket ORDER BY bucket",
    )
    .bind(&key.id)
    .bind(start)
    .fetch_all(state.db.pool())
    .await
    .map_err(|e| ApiError::Internal(e.into()))?;

    let by_bucket: std::collections::HashMap<String, (i64, i64, i64, f64)> = rows
        .iter()
        .map(|r| {
            (
                r.get::<DateTime<Utc>, _>(0)
                    .format("%Y-%m-%dT%H:00:00Z")
                    .to_string(),
                (
                    r.get::<i64, _>(1),
                    r.get::<i64, _>(2),
                    r.get::<i64, _>(3),
                    r.get::<f64, _>(4),
                ),
            )
        })
        .collect();

    // Zero-filled hour buckets, oldest first.
    let mut points = Vec::with_capacity(hours as usize);
    for i in 0..hours {
        let t = start + TimeDelta::hours(i);
        let label = t.format("%Y-%m-%dT%H:00:00Z").to_string();
        match by_bucket.get(&label) {
            Some((count, errors, credits, avg)) => points.push(json!({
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
    let day_ago = Utc::now() - TimeDelta::hours(24);

    let keys: i64 = sqlx::query("SELECT COUNT(*) FROM keys")
        .fetch_one(state.db.pool())
        .await
        .map_err(|e| ApiError::Internal(e.into()))?
        .get(0);
    let row = sqlx::query(
        "SELECT COUNT(*), COALESCE(SUM(credits_micro), 0)::BIGINT FROM invocations WHERE ts >= $1",
    )
    .bind(day_ago)
    .fetch_one(state.db.pool())
    .await
    .map_err(|e| ApiError::Internal(e.into()))?;
    let (invocations_24h, credits_24h): (i64, i64) = (row.get(0), row.get(1));
    let top_rows = sqlx::query(
        "SELECT tool, COUNT(*) AS c FROM invocations WHERE ts >= $1
         GROUP BY tool ORDER BY c DESC LIMIT 5",
    )
    .bind(day_ago)
    .fetch_all(state.db.pool())
    .await
    .map_err(|e| ApiError::Internal(e.into()))?;
    let top_tools: Vec<Value> = top_rows
        .iter()
        .map(|r| {
            json!({
                "tool": r.get::<String, _>(0),
                "count": r.get::<i64, _>(1),
            })
        })
        .collect();
    let payments_24h: i64 = sqlx::query("SELECT COUNT(*) FROM payments WHERE ts >= $1")
        .bind(day_ago)
        .fetch_one(state.db.pool())
        .await
        .map_err(|e| ApiError::Internal(e.into()))?
        .get(0);

    Ok(Json(json!({
        "ok": true,
        "keys": keys,
        "invocations_24h": invocations_24h,
        "credits_charged_24h_micro": credits_24h,
        "top_tools": top_tools,
        "payments_24h": payments_24h,
    })))
}
