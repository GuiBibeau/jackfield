# jackfield — API Contract (v1)

> Contract document. Backend implements exactly this; frontend and docs consume exactly this.
> All bodies are JSON. All responses carry `X-Request-Id`. Times are RFC3339 UTC.
> Money: integers in **microcredits** (1 credit = 1_000_000 µcr). 1 USDC buys 10,000 credits.

## Envelopes

Success (invoke): `{ "ok": true, "result": <any JSON>, "usage": { "credits": <f64>, "credits_micro": <int>, "latency_ms": <int>, "request_id": "<uuid>" } }`

Error (everywhere): `{ "ok": false, "error": { "code": "<snake_case>", "message": "<human>", "details": <any|null> } }`

Error codes: `invalid_args`, `unknown_tool`, `unauthorized`, `payment_required`, `insufficient_credits`,
`rate_limited`, `timeout`, `upstream_error`, `execution_error`, `payload_too_large`, `internal`, `not_found`, `bad_request`.

## Auth

- `Authorization: Bearer jf_sk_...` — prepaid key.
- OR `X-PAYMENT: <base64 x402 payload>` — pay-per-call, no account (invoke + topup only).
- Public (no auth): health, tools list/get/categories, openapi, metrics, docs/portal, key creation (dev mode).

## Endpoints

### GET /v1/health
200 `{ "ok": true, "status": "ok", "version": "0.1.0", "tools": 132, "uptime_s": 4242 }` (top-level, no envelope nesting beyond shown)

### GET /v1/tools?q=&category=&limit=50&offset=0
200 `{ "ok": true, "total": 132, "tools": [ToolSummary...] }`
`ToolSummary = { "name", "title", "description", "category", "price_credits": f64, "tags": [".."] }`
`q` matches name/title/description/tags (case-insensitive substring). `limit` max 500, default 500.

### GET /v1/tools/{name}
200 `{ "ok": true, "tool": ToolDetail }` — ToolDetail = ToolSummary + `"params_schema": {...}`,
`"examples": [{"args": {...}}]`, `"timeout_ms": int`, `"executor_kind": "builtin"|"http"`.
404 envelope `unknown_tool`.

### GET /v1/categories
200 `{ "ok": true, "categories": [ { "name": "text", "count": 12 }, ... ] }` (sorted by name)

### POST /v1/tools/{name}/invoke
Request: `{ "args": { ... } }` (body limit 64 KiB)
- 200 success envelope (above). Headers: `X-Credits-Charged: <micro int>`, and when paid via x402 `X-PAYMENT-RESPONSE: <base64 settle receipt>`.
- 400 `invalid_args` — `details` = `{ "errors": [ { "path": "/city", "message": "..." } ] }`
- 401 `unauthorized` (malformed/unknown key)
- 402 x402 challenge (see §x402) — no key, or `insufficient_credits` (same 402 body; `error.code` distinguishes: `payment_required` vs `insufficient_credits`)
- 404 `unknown_tool`
- 408 `timeout` | 429 `rate_limited` (+ `Retry-After`) | 502 `upstream_error` | 500 `execution_error`/`internal`
- Tool result errors (tool ran, upstream said no): 502 with `details.upstream_status` when applicable.

### POST /v1/keys  (dev mode: open; else requires `Authorization: Bearer <admin token>`)
Request `{ "label": "my agent" }` → 201 `{ "ok": true, "key": "jf_sk_...", "key_id": "...", "label": "...", "balance_micro": 0 }`
The plaintext key appears ONCE here, never again.

### GET /v1/keys/me  (Bearer key)
200 `{ "ok": true, "key_id", "label", "key_prefix", "balance_micro": int, "balance_credits": f64, "created_at", "totals": { "invocations": int, "credits_spent_micro": int } }`

### POST /v1/credits/topup  (Bearer key required to credit that key)
Request `{ "credits": 1000 }`
- Without `X-PAYMENT`: **402** x402 challenge for `credits / 10_000` USDC.
- With valid `X-PAYMENT`: 200 `{ "ok": true, "credited_micro": int, "balance_micro": int, "receipt": { "network", "tx": "...", "settled": bool } }`
- Dev mode extra: `{ "credits": 1000, "dev": true }` → instant grant, `receipt.network = "dev"`.

### GET /v1/usage  (Bearer key) ?limit=50&since=<rfc3339>
200 `{ "ok": true, "summary": { "count", "ok_count", "error_count", "credits_spent_micro", "avg_latency_ms": f64 }, "invocations": [ { "id", "ts", "tool", "status", "credits_micro", "latency_ms", "error_code": str|null, "source": "rest"|"mcp" } ] }` (newest first)

### GET /v1/usage/timeseries  (Bearer key) ?hours=24
200 `{ "ok": true, "bucket": "hour", "points": [ { "t": "<rfc3339 hour>", "count": int, "errors": int, "credits_micro": int, "avg_latency_ms": f64 } ] }` (zero-filled buckets, oldest first)

### GET /v1/admin/stats  (Bearer admin token)
200 `{ "ok": true, "keys": int, "invocations_24h": int, "credits_charged_24h_micro": int, "top_tools": [ { "tool", "count" } ], "payments_24h": int }`

### GET /openapi.json — OpenAPI 3.1. Info from brand; every catalog tool becomes
`POST /v1/tools/{name}/invoke` path entry with its params_schema as request `args` schema.

### GET /metrics — Prometheus text (no auth; contains no secrets).

## §x402 — HTTP 402 flow

402 response body (both invoke and topup). The 402 body is the x402 challenge
extended with the standard jackfield error envelope:
```json
{
  "x402Version": 1,
  "ok": false,
  "error": {
    "code": "payment_required",
    "message": "Payment required: 0.0005 USDC",
    "details": null
  },
  "accepts": [{
    "scheme": "exact",
    "network": "solana",
    "maxAmountRequired": "500",
    "resource": "https://host/v1/tools/web_fetch/invoke",
    "description": "Invoke web_fetch (5 credits)",
    "mimeType": "application/json",
    "payTo": "<JF_PAYTO>",
    "asset": "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v",
    "maxTimeoutSeconds": 60,
    "extra": { "decimals": 6, "pricing": "1 USDC = 10000 credits" }
  }]
}
```
The `error` field is the envelope object from §Envelope (not a bare string), so
`error.code` distinguishes `payment_required` from `insufficient_credits`.
(`maxAmountRequired` is a string in USDC atomic units, 6 decimals.)

Client retries with header `X-PAYMENT: base64(json { "x402Version": 1, "scheme": "exact", "network": "solana", "payload": { ... } })`.
Server: decode → verify (facilitator `POST {facilitator}/verify` with `{ "paymentPayload", "paymentRequirements" }` → `{ "isValid": true }`)
→ run tool → settle (`POST {facilitator}/settle` → `{ "success": true, "transaction": "<sig>" }`)
→ 200 with `X-PAYMENT-RESPONSE: base64(json settle result)`.
Dev facilitator (dev mode, no JF_FACILITATOR_URL): payload valid iff `payload.devToken == <dev pay token printed at boot>`.
Invalid payment → 402 with the same challenge body. `error.code` stays `"payment_required"`, `error.message` becomes `"invalid payment: <reason>"`. (Agents loop on 402 bodies.)

## MCP endpoint — POST /mcp (streamable HTTP, stateless)

Auth: `Authorization: Bearer <key>` or `?key=` query param. JSON-RPC 2.0, single message per POST,
respond `application/json`. Supported: `initialize` (echo protocolVersion, `capabilities: { "tools": {} }`,
serverInfo `{ name: "jackfield", version }`; return `Mcp-Session-Id` header), `notifications/initialized` (202 empty),
`ping` (`{}`), `tools/list` (all tools: `{ name, description, inputSchema }` — description = title + " — " + description + " (cost: N credits)"),
`tools/call` (`params: { name, arguments }` → run invoke pipeline; success: `{ "content": [{ "type": "text", "text": "<result JSON pretty>" }], "isError": false }`;
tool/billing errors: `isError: true` with the error message text, incl. topup instructions on insufficient credits).
GET /mcp → 405. Unknown method → JSON-RPC error -32601.

## Rate limits

Per key: 20 req/s, burst 60. Anonymous (per IP): 5 req/s, burst 20. 429 + `Retry-After: 1`.

## Static portal routes (embedded)

`/` landing · `/catalog/` browser · `/console/` console · `/docs/` docs index (+ `/docs/<page>.html`)
`/assets/*` css/js/svg. 404 for unknown paths falls through to a branded 404 page.
