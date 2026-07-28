//! PostgreSQL access: one sqlx PgPool shared across handlers.
//! Connect retries briefly at boot so `docker compose up` ordering doesn't matter;
//! embedded migrations run once the pool is up.

use anyhow::Context;
use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;
use std::time::Duration;

pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

const MAX_CONNECTIONS: u32 = 10;
const CONNECT_ATTEMPTS: u32 = 6;

pub struct Db {
    pool: PgPool,
}

impl Db {
    /// Connect with backoff (~10 s total), then run embedded migrations.
    pub async fn connect(url: &str) -> anyhow::Result<Db> {
        let mut delay = Duration::from_millis(500);
        let mut last_err: Option<sqlx::Error> = None;
        for attempt in 1..=CONNECT_ATTEMPTS {
            match PgPoolOptions::new()
                .max_connections(MAX_CONNECTIONS)
                .acquire_timeout(Duration::from_secs(5))
                .connect(url)
                .await
            {
                Ok(pool) => {
                    MIGRATOR.run(&pool).await.context("running migrations")?;
                    return Ok(Db { pool });
                }
                Err(e) => {
                    if attempt < CONNECT_ATTEMPTS {
                        tracing::warn!(attempt, error = %e, "postgres not ready, retrying");
                        tokio::time::sleep(delay).await;
                        delay = delay.saturating_mul(2).min(Duration::from_secs(4));
                    }
                    last_err = Some(e);
                }
            }
        }
        Err(anyhow::anyhow!(
            "could not connect to postgres at the configured JF_DATABASE_URL: {}",
            last_err.map(|e| e.to_string()).unwrap_or_default()
        ))
    }

    /// Wrap an existing pool (tests).
    pub fn from_pool(pool: PgPool) -> Db {
        Db { pool }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }
}

/// RFC3339 with milliseconds, UTC — the API's timestamp format.
pub fn fmt_ts(dt: chrono::DateTime<chrono::Utc>) -> String {
    dt.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub fn now_rfc3339() -> String {
    fmt_ts(chrono::Utc::now())
}
