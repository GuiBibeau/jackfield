# REST API

Base URL: `http://127.0.0.1:8402` in dev; `https://api.jackfield.dev` hosted.
All bodies are JSON. All responses carry an `X-Request-Id` header (UUID v7).
Times are RFC3339 UTC. Money is integer **microcredits**: 1 credit = 1,000,000 µcr;
1 USDC buys 10,000 credits.

The machine-readable version of this page is `GET /openapi.json` (OpenAPI 3.1) —
every catalog tool appears there as its own `POST /v1/tools/{name}/invoke` path
with its exact argument schema.

## Envelopes

Success (invoke):

```json
{
  "ok": true,
  "result": { },
  "usage": { "credits": 1.0, "credits_micro": 1000000, "latency_ms": 4, "request_id": "0198..." }
}
```

Error (everywhere):

```json
{ "ok": false, "error": { "code": "invalid_args", "message": "human-readable", "details": null } }
```

Error codes: `invalid_args`, `unknown_tool`, `unauthorized`, `payment_required`,
`insufficient_credits`, `rate_limited`, `timeout`, `upstream_error`,
`execution_error`, `payload_too_large`, `internal`, `not_found`, `bad_request`.

## Authentication

| method | header | good for |
|---|---|---|
| Prepaid key | `Authorization: Bearer jf_sk_...` | everything key-scoped |
| x402 payment | `X-PAYMENT: <base64 payload>` | invoke + topup, no account needed |
| none | — | health, tool discovery, openapi, metrics, portal, key creation (dev mode) |

Keys look like `jf_sk_<26 lowercase base32 chars>`. The server stores only a
SHA-256 of the key; the plaintext appears exactly once, in the `POST /v1/keys`
response.

## Rate limits

- Per key: 20 req/s, burst 60.
- Anonymous (per IP): 5 req/s, burst 20.
- Over: `429` with `Retry-After: 1`.

---

## Discovery

### GET /v1/health

```json
{ "ok": true, "status": "ok", "version": "0.1.0", "tools": 132, "uptime_s": 4242 }
```

### GET /v1/tools

Query params: `q` (case-insensitive substring over name/title/description/tags),
`category`, `limit` (default 500, max 500), `offset`.

```json
{
  "ok": true,
  "total": 132,
  "tools": [
    { "name": "text_uppercase", "title": "Uppercase text",
      "description": "Convert text to UPPERCASE.", "category": "text",
      "price_credits": 1.0, "tags": ["text", "transform"] }
  ]
}
```

### GET /v1/tools/{name}

`ToolSummary` plus `params_schema` (JSON Schema for `args`), `examples`
(`[{ "args": { ... } }]`), `timeout_ms`, and `executor_kind` (`"builtin"` or
`"http"`). Unknown name → `404` with `error.code = "unknown_tool"`.

### GET /v1/categories

```json
{ "ok": true, "categories": [ { "name": "text", "count": 12 } ] }
```

Sorted by name.

---

## Invocation

### POST /v1/tools/{name}/invoke

Request body (limit 64 KiB):

```json
{ "args": { "text": "hello" } }
```

Responses:

| status | meaning |
|---|---|
| `200` | success envelope. Headers: `X-Credits-Charged: <µcr int>`; when paid via x402, also `X-PAYMENT-RESPONSE: <base64 settle receipt>` |
| `400` | `invalid_args` — `details.errors` = `[ { "path": "/city", "message": "..." } ]` (all schema errors collected) |
| `401` | `unauthorized` — malformed or unknown key |
| `402` | x402 challenge body (see [X402.md](X402.md)). Sent when there is no key (`payment_required`) or the key's balance is too low (`insufficient_credits`) — same challenge body, `error.code` distinguishes |
| `404` | `unknown_tool` |
| `408` | `timeout` — the tool exceeded its manifest `timeout_ms` |
| `429` | `rate_limited` + `Retry-After` |
| `500` | `execution_error` or `internal` |
| `502` | `upstream_error` — the tool ran, upstream said no; `details.upstream_status` when applicable |

Charges are atomic with the ledger. A failed call refunds its reservation in
the same transaction; you are charged for results, not attempts.

---

## Keys and credits

### POST /v1/keys

Open in dev mode; otherwise requires `Authorization: Bearer <admin token>`.

```json
{ "label": "my agent" }
```

`201`:

```json
{ "ok": true, "key": "jf_sk_...", "key_id": "...", "label": "my agent", "balance_micro": 0 }
```

The plaintext `key` appears once, here. Store it.

### GET /v1/keys/me  (Bearer key)

```json
{
  "ok": true,
  "key_id": "...", "label": "my agent", "key_prefix": "jf_sk_c5k2",
  "balance_micro": 99000000, "balance_credits": 99.0,
  "created_at": "2026-07-28T12:00:00Z",
  "totals": { "invocations": 12, "credits_spent_micro": 17000000 }
}
```

### POST /v1/credits/topup  (Bearer key)

```json
{ "credits": 1000 }
```

- Without `X-PAYMENT`: `402` x402 challenge for `credits / 10000` USDC
  (1000 credits = 0.1 USDC).
- With a valid `X-PAYMENT`: `200`:

```json
{ "ok": true, "credited_micro": 1000000000, "balance_micro": 1000000000,
  "receipt": { "network": "solana", "tx": "...", "settled": true } }
```

- Dev mode shortcut: `{ "credits": 1000, "dev": true }` → instant grant,
  `receipt.network = "dev"`.

---

## Usage

### GET /v1/usage  (Bearer key)

Query params: `limit` (default 50), `since` (RFC3339). Newest first.

```json
{
  "ok": true,
  "summary": { "count": 12, "ok_count": 11, "error_count": 1,
               "credits_spent_micro": 17000000, "avg_latency_ms": 38.5 },
  "invocations": [
    { "id": "0198...", "ts": "2026-07-28T12:34:56Z", "tool": "web_fetch",
      "status": "ok", "credits_micro": 5000000, "latency_ms": 212,
      "error_code": null, "source": "rest" }
  ]
}
```

### GET /v1/usage/timeseries  (Bearer key)

Query param: `hours` (default 24). Zero-filled hourly buckets, oldest first.

```json
{
  "ok": true, "bucket": "hour",
  "points": [ { "t": "2026-07-28T11:00:00Z", "count": 40, "errors": 1,
                "credits_micro": 44000000, "avg_latency_ms": 51.2 } ]
}
```

---

## Admin

### GET /v1/admin/stats  (Bearer admin token)

```json
{ "ok": true, "keys": 3, "invocations_24h": 812, "credits_charged_24h_micro": 950000000,
  "top_tools": [ { "tool": "web_fetch", "count": 214 } ], "payments_24h": 9 }
```

The admin token is printed at boot unless `JF_ADMIN_TOKEN` is set.

---

## Everything else

- `GET /openapi.json` — OpenAPI 3.1 for the whole surface, generated from the catalog.
- `GET /metrics` — Prometheus text, no auth, contains no secrets. See [OBSERVABILITY.md](OBSERVABILITY.md).
- `POST /mcp` — MCP streamable HTTP endpoint. See [MCP.md](MCP.md).
- `/`, `/catalog/`, `/console/`, `/docs/` — embedded web portal. Unknown paths
  get a branded 404.
