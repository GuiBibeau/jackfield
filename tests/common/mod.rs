//! Shared Postgres test scaffolding: each caller gets its own ephemeral
//! database (jf_test_<uuid>) created from JF_TEST_DATABASE_URL and dropped
//! with FORCE on cleanup. Requires a reachable Postgres (the local
//! jackfield-postgres container by default).

use jackfield::db::Db;
use sqlx::postgres::PgPoolOptions;
use sqlx::{Connection, Executor, PgConnection};

pub fn base_url() -> String {
    std::env::var("JF_TEST_DATABASE_URL")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "postgres://jackfield:jackfield@127.0.0.1:5433/jackfield".to_string())
}

pub struct TestPg {
    pub db_name: String,
    pub url: String,
}

fn with_db_name(base: &str, name: &str) -> String {
    let mut u = url::Url::parse(base).expect("JF_TEST_DATABASE_URL must be a valid URL");
    u.set_path(&format!("/{}", name));
    u.to_string()
}

pub async fn ephemeral_db() -> (Db, TestPg) {
    let base = base_url();
    let name = format!("jf_test_{}", uuid::Uuid::new_v4().simple());
    let mut admin = PgConnection::connect(&base).await.expect(
        "connect to test postgres (set JF_TEST_DATABASE_URL or start the jackfield-postgres container)",
    );
    admin
        .execute(format!("CREATE DATABASE {}", name).as_str())
        .await
        .expect("create ephemeral test database");
    let url = with_db_name(&base, &name);
    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(&url)
        .await
        .expect("connect ephemeral test database");
    jackfield::db::MIGRATOR
        .run(&pool)
        .await
        .expect("run migrations on ephemeral test database");
    (Db::from_pool(pool), TestPg { db_name: name, url })
}

/// Best-effort teardown; WITH (FORCE) also kicks out any open connections.
pub async fn drop_db(pg: TestPg) {
    if let Ok(mut admin) = PgConnection::connect(&base_url()).await {
        let _ = admin
            .execute(format!("DROP DATABASE IF EXISTS {} WITH (FORCE)", pg.db_name).as_str())
            .await;
    }
}
