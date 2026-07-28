# Observability

Design goal #2: every invocation recorded. There are three surfaces — an
in-database audit log, Prometheus metrics, and per-key usage APIs — all fed by
the same pipeline, so they never disagree.

## Request IDs and logs

Every response carries `X-Request-Id` (UUID v7 — time-ordered, so IDs sort by
arrival). The same ID is the tracing span for the request and the `request_id`
column of the audit row. Given one header value you can find the log line and
the ledger entry.

Logs are `tracing`-structured: pretty by default, one JSON object per line with
`JF_LOG_FORMAT=json` — set that in production and point your collector at
stdout/journald.

## The invocation audit log

Each call writes one row to the `invocations` table in PostgreSQL:

| column | type/values | notes |
|---|---|---|
| `id` | UUID v7 | |
| `ts` | RFC3339 UTC | |
| `key_id` | nullable | null for anonymous/x402 calls |
| `tool` | string | catalog tool name |
| `status` | `ok` \| `error` \| `invalid_args` \| `payment_required` \| `timeout` \| `upstream_error` | |
| `http_status` | int | |
| `credits_micro` | int | charged (post-refund; failed calls are refunded) |
| `latency_ms` | int | |
| `error_code` | nullable | envelope error code |
| `source` | `rest` \| `mcp` | |
| `args_bytes` | int | argument payload size |
| `result_bytes` | int | result payload size |
| `request_id` | UUID v7 | matches `X-Request-Id` |

Sensitive handlers are marked no-audit-args (e.g. `password_strength` never
logs its input). The DB is yours — `psql "$JF_DATABASE_URL"` and query away.

## GET /metrics — Prometheus

Plain text exposition, no auth, contains no secrets.

| metric | type | labels | meaning |
|---|---|---|---|
| `invocations_total` | counter | `tool`, `status` | one per invocation |
| `invoke_latency_ms` | histogram | — | buckets: 5, 10, 25, 50, 100, 250, 500, 1000, 2500, 5000, 10000 |
| `credits_charged_micro_total` | counter | — | revenue in microcredits |
| `payments_total` | counter | `network`, `outcome` | x402 payment attempts |
| `http_requests_total` | counter | `route`, `code` | all HTTP traffic, portal included |
| process uptime | gauge | — | seconds since boot |

Scrape config:

```yaml
scrape_configs:
  - job_name: jackfield
    static_configs:
      - targets: ["127.0.0.1:8402"]
```

### PromQL starters

```promql
# invocations per second, by tool
sum by (tool) (rate(invocations_total[5m]))

# error ratio (everything that isn't status="ok")
sum(rate(invocations_total{status!="ok"}[5m]))
  / sum(rate(invocations_total[5m]))

# p95 invoke latency
histogram_quantile(0.95, sum by (le) (rate(invoke_latency_ms_bucket[5m])))

# revenue: credits charged per hour (µcr → credits)
sum(increase(credits_charged_micro_total[1h])) / 1e6

# x402 payment failures
sum by (network) (rate(payments_total{outcome!="ok"}[15m]))

# 4xx/5xx by route
sum by (route, code) (rate(http_requests_total{code=~"4..|5.."}[5m]))
```

Alert on the error ratio and on p95 latency; the histogram buckets were chosen
so 1 s and 10 s are exact bucket edges.

## Usage API — per-key, for dashboards and agents

Metrics are global; the usage API is scoped to the calling key, which makes it
the right feed for customer dashboards — or for an agent that wants to know
what it just spent.

```bash
# summary + recent invocations (newest first)
curl -s http://127.0.0.1:8402/v1/usage?limit=20 \
  -H "Authorization: Bearer jf_sk_..."

# hourly buckets for the last 24h, zero-filled
curl -s "http://127.0.0.1:8402/v1/usage/timeseries?hours=24" \
  -H "Authorization: Bearer jf_sk_..."

# balance + lifetime totals
curl -s http://127.0.0.1:8402/v1/keys/me \
  -H "Authorization: Bearer jf_sk_..."
```

`/v1/usage` returns `summary { count, ok_count, error_count,
credits_spent_micro, avg_latency_ms }` plus invocation rows; `?since=<rfc3339>`
narrows the window. `/v1/usage/timeseries` returns
`points [{ t, count, errors, credits_micro, avg_latency_ms }]`, oldest first.
Exact shapes: [API.md](API.md).

Operators get the cross-key view at `GET /v1/admin/stats` (admin token): key
count, 24h invocations and revenue, top tools, payment count.

## Response headers worth watching

| header | on | meaning |
|---|---|---|
| `X-Request-Id` | every response | correlate logs ↔ audit ↔ client |
| `X-Credits-Charged` | invoke `200` | microcredits actually charged |
| `X-PAYMENT-RESPONSE` | x402-paid `200` | base64 settle receipt |
| `Retry-After` | `429` | be a polite token bucket citizen |
