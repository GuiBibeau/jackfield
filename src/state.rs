//! AppState shared across handlers.

use crate::catalog::Catalog;
use crate::config::Config;
use crate::db::Db;
use crate::obs::Metrics;
use crate::ratelimit::RateLimiter;
use std::sync::Arc;
use std::time::Instant;

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub catalog: Arc<Catalog>,
    pub db: Arc<Db>,
    pub http: reqwest::Client,
    pub metrics: Arc<Metrics>,
    pub rate: Arc<RateLimiter>,
    pub started_at: Instant,
    pub openapi: Arc<String>,
}

impl AppState {
    pub async fn build(config: Config, catalog: Catalog) -> anyhow::Result<AppState> {
        let db = Db::connect(&config.database_url).await?;
        Self::build_with_db(config, catalog, db)
    }

    /// Assemble state around an already-connected pool (tests).
    pub fn build_with_db(config: Config, catalog: Catalog, db: Db) -> anyhow::Result<AppState> {
        let http = reqwest::Client::builder()
            .user_agent(crate::USER_AGENT)
            .connect_timeout(std::time::Duration::from_secs(5))
            .timeout(std::time::Duration::from_secs(30))
            .build()?;
        let openapi = crate::api::openapi::generate(&config, &catalog);
        Ok(AppState {
            config: Arc::new(config),
            catalog: Arc::new(catalog),
            db: Arc::new(db),
            http,
            metrics: Arc::new(Metrics::new()),
            rate: Arc::new(RateLimiter::new()),
            started_at: Instant::now(),
            openapi: Arc::new(openapi),
        })
    }

    pub fn uptime_s(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }
}
