//! API keys, credit balances, and the atomic charge/refund ledger.
//! 1 credit = 1_000_000 microcredits. 1 USDC = 10_000 credits.

pub mod x402;

use crate::db::Db;
use chrono::{DateTime, Utc};
use rand::Rng;
use sha2::{Digest, Sha256};
use sqlx::Row;

pub const MICRO_PER_CREDIT: i64 = 1_000_000;
pub const CREDITS_PER_USDC: i64 = 10_000;

const KEY_ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz234567"; // lowercase base32
const KEY_RANDOM_LEN: usize = 26;
pub const KEY_PREFIX: &str = "jf_sk_";

#[derive(Debug, Clone)]
pub struct ApiKeyRecord {
    pub id: String,
    pub label: String,
    pub key_prefix: String,
    pub balance_micro: i64,
    pub created_at: DateTime<Utc>,
}

pub fn generate_key() -> String {
    let mut rng = rand::thread_rng();
    let suffix: String = (0..KEY_RANDOM_LEN)
        .map(|_| KEY_ALPHABET[rng.gen_range(0..KEY_ALPHABET.len())] as char)
        .collect();
    format!("{}{}", KEY_PREFIX, suffix)
}

pub fn hash_key(plaintext: &str) -> String {
    hex::encode(Sha256::digest(plaintext.as_bytes()))
}

fn display_prefix(plaintext: &str) -> String {
    plaintext.chars().take(10).collect()
}

/// Create a key. Returns (plaintext, record); the plaintext is shown once.
pub async fn create_key(db: &Db, label: &str) -> anyhow::Result<(String, ApiKeyRecord)> {
    let plaintext = generate_key();
    let record = ApiKeyRecord {
        id: uuid::Uuid::now_v7().to_string(),
        label: label.to_string(),
        key_prefix: display_prefix(&plaintext),
        balance_micro: 0,
        created_at: Utc::now(),
    };
    let hash = hash_key(&plaintext);
    sqlx::query(
        "INSERT INTO keys (id, key_hash, key_prefix, label, balance_micro, created_at) VALUES ($1,$2,$3,$4,0,$5)",
    )
    .bind(&record.id)
    .bind(&hash)
    .bind(&record.key_prefix)
    .bind(&record.label)
    .bind(record.created_at)
    .execute(db.pool())
    .await?;
    Ok((plaintext, record))
}

pub async fn lookup_key(db: &Db, plaintext: &str) -> anyhow::Result<Option<ApiKeyRecord>> {
    let hash = hash_key(plaintext);
    let row = sqlx::query(
        "SELECT id, label, key_prefix, balance_micro, created_at FROM keys WHERE key_hash = $1",
    )
    .bind(&hash)
    .fetch_optional(db.pool())
    .await?;
    Ok(row.map(|r| ApiKeyRecord {
        id: r.get(0),
        label: r.get(1),
        key_prefix: r.get(2),
        balance_micro: r.get(3),
        created_at: r.get(4),
    }))
}

pub async fn key_count(db: &Db) -> anyhow::Result<i64> {
    let row = sqlx::query("SELECT COUNT(*) FROM keys")
        .fetch_one(db.pool())
        .await?;
    Ok(row.get(0))
}

/// Atomic charge: decrement balance only when sufficient, and write the ledger
/// row in the same transaction. Returns false when the balance was too low.
pub async fn charge(
    db: &Db,
    key_id: &str,
    amount_micro: i64,
    tool: &str,
    request_id: &str,
) -> anyhow::Result<bool> {
    let ledger_id = uuid::Uuid::now_v7().to_string();
    let mut tx = db.pool().begin().await?;
    let updated = sqlx::query(
        "UPDATE keys SET balance_micro = balance_micro - $1 WHERE id = $2 AND balance_micro >= $1",
    )
    .bind(amount_micro)
    .bind(key_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if updated == 0 {
        tx.rollback().await?;
        return Ok(false);
    }
    sqlx::query(
        "INSERT INTO ledger (id, key_id, ts, kind, amount_micro, tool, request_id) VALUES ($1,$2,$3,'charge',$4,$5,$6)",
    )
    .bind(&ledger_id)
    .bind(key_id)
    .bind(Utc::now())
    .bind(-amount_micro)
    .bind(tool)
    .bind(request_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(true)
}

/// Refund a reservation (execution failed after the charge).
pub async fn refund(
    db: &Db,
    key_id: &str,
    amount_micro: i64,
    tool: &str,
    request_id: &str,
) -> anyhow::Result<()> {
    let ledger_id = uuid::Uuid::now_v7().to_string();
    let mut tx = db.pool().begin().await?;
    sqlx::query("UPDATE keys SET balance_micro = balance_micro + $1 WHERE id = $2")
        .bind(amount_micro)
        .bind(key_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO ledger (id, key_id, ts, kind, amount_micro, tool, request_id) VALUES ($1,$2,$3,'refund',$4,$5,$6)",
    )
    .bind(&ledger_id)
    .bind(key_id)
    .bind(Utc::now())
    .bind(amount_micro)
    .bind(tool)
    .bind(request_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Credit a key (topup or dev seed). Returns the new balance.
pub async fn credit(
    db: &Db,
    key_id: &str,
    amount_micro: i64,
    kind: &str,
    note: &str,
) -> anyhow::Result<i64> {
    let ledger_id = uuid::Uuid::now_v7().to_string();
    let mut tx = db.pool().begin().await?;
    sqlx::query("UPDATE keys SET balance_micro = balance_micro + $1 WHERE id = $2")
        .bind(amount_micro)
        .bind(key_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO ledger (id, key_id, ts, kind, amount_micro, note) VALUES ($1,$2,$3,$4,$5,$6)",
    )
    .bind(&ledger_id)
    .bind(key_id)
    .bind(Utc::now())
    .bind(kind)
    .bind(amount_micro)
    .bind(note)
    .execute(&mut *tx)
    .await?;
    let balance: i64 = sqlx::query("SELECT balance_micro FROM keys WHERE id = $1")
        .bind(key_id)
        .fetch_one(&mut *tx)
        .await?
        .get(0);
    tx.commit().await?;
    Ok(balance)
}

pub async fn balance(db: &Db, key_id: &str) -> anyhow::Result<i64> {
    let row = sqlx::query("SELECT balance_micro FROM keys WHERE id = $1")
        .bind(key_id)
        .fetch_one(db.pool())
        .await?;
    Ok(row.get(0))
}

/// (invocations, credits_spent_micro) totals for /v1/keys/me.
pub async fn key_totals(db: &Db, key_id: &str) -> anyhow::Result<(i64, i64)> {
    let row = sqlx::query(
        "SELECT COUNT(*), COALESCE(SUM(credits_micro), 0)::BIGINT FROM invocations WHERE key_id = $1",
    )
    .bind(key_id)
    .fetch_one(db.pool())
    .await?;
    Ok((row.get(0), row.get(1)))
}
