//! API keys, credit balances, and the atomic charge/refund ledger.
//! 1 credit = 1_000_000 microcredits. 1 USDC = 10_000 credits.

pub mod x402;

use crate::db::{now_rfc3339, Db};
use rand::Rng;
use sha2::{Digest, Sha256};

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
    pub created_at: String,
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
pub fn create_key(db: &Db, label: &str) -> anyhow::Result<(String, ApiKeyRecord)> {
    let plaintext = generate_key();
    let record = ApiKeyRecord {
        id: uuid::Uuid::now_v7().to_string(),
        label: label.to_string(),
        key_prefix: display_prefix(&plaintext),
        balance_micro: 0,
        created_at: now_rfc3339(),
    };
    let hash = hash_key(&plaintext);
    db.with(|conn| {
        conn.execute(
            "INSERT INTO keys (id, key_hash, key_prefix, label, balance_micro, created_at) VALUES (?1,?2,?3,?4,0,?5)",
            rusqlite::params![record.id, hash, record.key_prefix, record.label, record.created_at],
        )
    })?;
    Ok((plaintext, record))
}

pub fn lookup_key(db: &Db, plaintext: &str) -> anyhow::Result<Option<ApiKeyRecord>> {
    let hash = hash_key(plaintext);
    db.with(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, label, key_prefix, balance_micro, created_at FROM keys WHERE key_hash = ?1",
        )?;
        let mut rows = stmt.query_map([&hash], |row| {
            Ok(ApiKeyRecord {
                id: row.get(0)?,
                label: row.get(1)?,
                key_prefix: row.get(2)?,
                balance_micro: row.get(3)?,
                created_at: row.get(4)?,
            })
        })?;
        rows.next().transpose()
    })
}

pub fn key_count(db: &Db) -> anyhow::Result<i64> {
    db.with(|conn| conn.query_row("SELECT COUNT(*) FROM keys", [], |r| r.get(0)))
}

/// Atomic charge: decrement balance only when sufficient, and write the ledger
/// row in the same transaction. Returns false when the balance was too low.
pub fn charge(
    db: &Db,
    key_id: &str,
    amount_micro: i64,
    tool: &str,
    request_id: &str,
) -> anyhow::Result<bool> {
    let ledger_id = uuid::Uuid::now_v7().to_string();
    let ts = now_rfc3339();
    db.with(|conn| {
        let tx = conn.transaction()?;
        let updated = tx.execute(
            "UPDATE keys SET balance_micro = balance_micro - ?1 WHERE id = ?2 AND balance_micro >= ?1",
            rusqlite::params![amount_micro, key_id],
        )?;
        if updated == 0 {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO ledger (id, key_id, ts, kind, amount_micro, tool, request_id) VALUES (?1,?2,?3,'charge',?4,?5,?6)",
            rusqlite::params![ledger_id, key_id, ts, -amount_micro, tool, request_id],
        )?;
        tx.commit()?;
        Ok(true)
    })
}

/// Refund a reservation (execution failed after the charge).
pub fn refund(
    db: &Db,
    key_id: &str,
    amount_micro: i64,
    tool: &str,
    request_id: &str,
) -> anyhow::Result<()> {
    let ledger_id = uuid::Uuid::now_v7().to_string();
    let ts = now_rfc3339();
    db.with(|conn| {
        let tx = conn.transaction()?;
        tx.execute(
            "UPDATE keys SET balance_micro = balance_micro + ?1 WHERE id = ?2",
            rusqlite::params![amount_micro, key_id],
        )?;
        tx.execute(
            "INSERT INTO ledger (id, key_id, ts, kind, amount_micro, tool, request_id) VALUES (?1,?2,?3,'refund',?4,?5,?6)",
            rusqlite::params![ledger_id, key_id, ts, amount_micro, tool, request_id],
        )?;
        tx.commit()?;
        Ok(())
    })
}

/// Credit a key (topup or dev seed). Returns the new balance.
pub fn credit(
    db: &Db,
    key_id: &str,
    amount_micro: i64,
    kind: &str,
    note: &str,
) -> anyhow::Result<i64> {
    let ledger_id = uuid::Uuid::now_v7().to_string();
    let ts = now_rfc3339();
    db.with(|conn| {
        let tx = conn.transaction()?;
        tx.execute(
            "UPDATE keys SET balance_micro = balance_micro + ?1 WHERE id = ?2",
            rusqlite::params![amount_micro, key_id],
        )?;
        tx.execute(
            "INSERT INTO ledger (id, key_id, ts, kind, amount_micro, note) VALUES (?1,?2,?3,?4,?5,?6)",
            rusqlite::params![ledger_id, key_id, ts, kind, amount_micro, note],
        )?;
        let balance: i64 = tx.query_row(
            "SELECT balance_micro FROM keys WHERE id = ?1",
            [key_id],
            |r| r.get(0),
        )?;
        tx.commit()?;
        Ok(balance)
    })
}

pub fn balance(db: &Db, key_id: &str) -> anyhow::Result<i64> {
    db.with(|conn| {
        conn.query_row(
            "SELECT balance_micro FROM keys WHERE id = ?1",
            [key_id],
            |r| r.get(0),
        )
    })
}

/// (invocations, credits_spent_micro) totals for /v1/keys/me.
pub fn key_totals(db: &Db, key_id: &str) -> anyhow::Result<(i64, i64)> {
    db.with(|conn| {
        conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(credits_micro), 0) FROM invocations WHERE key_id = ?1",
            [key_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
    })
}
