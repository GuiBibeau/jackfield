//! SQLite access: a small pool of WAL connections behind std mutexes.
//! All statements are short; contention is negligible at jackfield's scale.

use anyhow::Context;
use rusqlite::Connection;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

const POOL_SIZE: usize = 4;

const MIGRATIONS: &str = r#"
CREATE TABLE IF NOT EXISTS keys (
    id            TEXT PRIMARY KEY,
    key_hash      TEXT NOT NULL UNIQUE,
    key_prefix    TEXT NOT NULL,
    label         TEXT NOT NULL,
    balance_micro INTEGER NOT NULL DEFAULT 0,
    created_at    TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS ledger (
    id           TEXT PRIMARY KEY,
    key_id       TEXT,
    ts           TEXT NOT NULL,
    kind         TEXT NOT NULL,           -- charge | refund | topup | seed
    amount_micro INTEGER NOT NULL,        -- signed: negative = debit
    tool         TEXT,
    request_id   TEXT,
    note         TEXT
);
CREATE INDEX IF NOT EXISTS idx_ledger_key ON ledger(key_id, ts);
CREATE TABLE IF NOT EXISTS invocations (
    id            TEXT PRIMARY KEY,       -- uuid v7
    ts            TEXT NOT NULL,
    key_id        TEXT,
    tool          TEXT NOT NULL,
    status        TEXT NOT NULL,          -- ok|error|invalid_args|payment_required|timeout|upstream_error
    http_status   INTEGER NOT NULL,
    credits_micro INTEGER NOT NULL,
    latency_ms    INTEGER NOT NULL,
    error_code    TEXT,
    source        TEXT NOT NULL,          -- rest | mcp
    args_bytes    INTEGER NOT NULL,
    result_bytes  INTEGER NOT NULL,
    request_id    TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_invocations_ts ON invocations(ts);
CREATE INDEX IF NOT EXISTS idx_invocations_key_ts ON invocations(key_id, ts);
CREATE TABLE IF NOT EXISTS payments (
    id            TEXT PRIMARY KEY,
    ts            TEXT NOT NULL,
    network       TEXT NOT NULL,
    outcome       TEXT NOT NULL,          -- verified | settled | invalid | settle_failed
    amount_atomic TEXT,
    tx            TEXT,
    resource      TEXT
);
CREATE INDEX IF NOT EXISTS idx_payments_ts ON payments(ts);
"#;

pub struct Db {
    conns: Vec<Mutex<Connection>>,
    next: AtomicUsize,
}

impl Db {
    pub fn open(path: &Path) -> anyhow::Result<Db> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("creating db dir {}", parent.display()))?;
            }
        }
        let mut conns = Vec::with_capacity(POOL_SIZE);
        for i in 0..POOL_SIZE {
            let conn = Connection::open(path)
                .with_context(|| format!("opening sqlite db {}", path.display()))?;
            conn.pragma_update(None, "journal_mode", "WAL")?;
            conn.pragma_update(None, "synchronous", "NORMAL")?;
            conn.busy_timeout(std::time::Duration::from_secs(5))?;
            if i == 0 {
                conn.execute_batch(MIGRATIONS).context("running migrations")?;
            }
            conns.push(Mutex::new(conn));
        }
        Ok(Db {
            conns,
            next: AtomicUsize::new(0),
        })
    }

    /// Run a closure against one pooled connection.
    pub fn with<T>(
        &self,
        f: impl FnOnce(&mut Connection) -> rusqlite::Result<T>,
    ) -> anyhow::Result<T> {
        let idx = self.next.fetch_add(1, Ordering::Relaxed) % self.conns.len();
        let mut guard = self.conns[idx]
            .lock()
            .map_err(|_| anyhow::anyhow!("db connection mutex poisoned"))?;
        f(&mut guard).context("sqlite error")
    }
}

pub fn now_rfc3339() -> String {
    chrono::Utc::now()
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
