-- jackfield initial schema (PostgreSQL)

CREATE TABLE IF NOT EXISTS keys (
    id            TEXT PRIMARY KEY,
    key_hash      TEXT NOT NULL UNIQUE,
    key_prefix    TEXT NOT NULL,
    label         TEXT NOT NULL,
    balance_micro BIGINT NOT NULL DEFAULT 0,
    created_at    TIMESTAMPTZ NOT NULL
);

CREATE TABLE IF NOT EXISTS ledger (
    id           TEXT PRIMARY KEY,
    key_id       TEXT,
    ts           TIMESTAMPTZ NOT NULL,
    kind         TEXT NOT NULL,           -- charge | refund | topup | seed
    amount_micro BIGINT NOT NULL,         -- signed: negative = debit
    tool         TEXT,
    request_id   TEXT,
    note         TEXT
);
CREATE INDEX IF NOT EXISTS idx_ledger_key ON ledger(key_id, ts);

CREATE TABLE IF NOT EXISTS invocations (
    id            TEXT PRIMARY KEY,       -- uuid v7
    ts            TIMESTAMPTZ NOT NULL,
    key_id        TEXT,
    tool          TEXT NOT NULL,
    status        TEXT NOT NULL,          -- ok|error|invalid_args|payment_required|timeout|upstream_error
    http_status   INTEGER NOT NULL,
    credits_micro BIGINT NOT NULL,
    latency_ms    BIGINT NOT NULL,
    error_code    TEXT,
    source        TEXT NOT NULL,          -- rest | mcp
    args_bytes    BIGINT NOT NULL,
    result_bytes  BIGINT NOT NULL,
    request_id    TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_invocations_ts ON invocations(ts);
CREATE INDEX IF NOT EXISTS idx_invocations_key_ts ON invocations(key_id, ts);

CREATE TABLE IF NOT EXISTS payments (
    id            TEXT PRIMARY KEY,
    ts            TIMESTAMPTZ NOT NULL,
    network       TEXT NOT NULL,
    outcome       TEXT NOT NULL,          -- verified | settled | invalid | settle_failed
    amount_atomic TEXT,
    tx            TEXT,
    resource      TEXT
);
CREATE INDEX IF NOT EXISTS idx_payments_ts ON payments(ts);
