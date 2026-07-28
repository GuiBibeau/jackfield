# jackfield — Architecture

> Contract document. All build agents MUST conform to this. Where this doc, API_CONTRACT.md and
> CATALOG_SPEC.md disagree with your instincts, the docs win.

## What this is

jackfield is a **gateway + tool router for AI agents**: one HTTPS endpoint that any agent can point
at (REST or MCP) to discover and invoke a catalogue of 100s of tools. Our servers run the tools.
Design goals, in priority order:

1. **Great agentic experience** — self-describing API, JSON-Schema'd tools, MCP endpoint, precise errors.
2. **Observability** — every invocation recorded (Postgres), Prometheus `/metrics`, usage APIs for dashboards.
3. **Isolation** — sandboxed execution tiers, SSRF guards, strict timeouts and size caps, per-key rate limits.
4. **Cheap + fast** — single static Rust binary, embedded portal assets; state in PostgreSQL
   (managed free tier or a container on the same box). Gateway runs on a $5 VPS. Idle RSS target < 30 MB.
5. **Machine-native payments** — prepaid credits + x402 (HTTP 402) pay-per-call, USDC on Solana. An agent with no account can pay per request.

## Runtime shape

One Rust binary (`jackfield`), one process:

```
                    ┌──────────────────────────────────────────────┐
 agent (REST) ────► │ axum HTTP server                             │
 agent (MCP)  ────► │  ├─ /v1/*  REST API        ├─ /mcp  MCP      │
 browser      ────► │  ├─ /       portal (embedded static assets)  │
                    │  ├─ /metrics prometheus    ├─ /openapi.json  │
                    │  │                                           │
                    │  ├─ Catalog (loaded from catalog/*.json)     │
                    │  ├─ Executors: builtin | http   (wasm: v2)   │
                    │  ├─ Billing: keys, credits ledger, x402      │
                    │  └─ Obs: invocation audit log, metrics reg   │
                    │        PostgreSQL (sqlx pool)                │
                    └──────────────────────────────────────────────┘

**Why Postgres (not SQLite):** the credits ledger is shared, money-bearing state; the gateway must
scale to N replicas behind a load balancer with one source of truth, and a ledger is the worst
thing to migrate later. The binary stays static and stateless — all state is in PG.
```

## Crate layout (single crate, binary name `jackfield`)

```
Cargo.toml
src/
  main.rs            — clap-less arg parsing (env + simple flags: --validate, --port), tracing init, serve
  config.rs          — Config from env (see below), Dev mode
  state.rs           — AppState { config, catalog, db, http_client, metrics, started_at }
  db.rs              — sqlx PgPool (max 10 conns); embedded migrations (sqlx::migrate! on ./migrations)
  error.rs           — ApiError enum -> IntoResponse with the error envelope from API_CONTRACT.md
  catalog/
    mod.rs           — Catalog { tools: Vec<Arc<ToolManifest>>, by_name: HashMap }, load + validate
    manifest.rs      — serde types exactly matching CATALOG_SPEC.md
  exec/
    mod.rs           — enum Executor dispatch; pub async fn invoke(state, manifest, args) -> InvokeOutcome
    builtin/         — one module per handler family (text, encode, hash, json_tools, mathx, timex,
                       randomx, ids, netx, geo, dev, solana) + registry: fn handle(name, config, args)
    http.rs          — templated HTTP executor + SSRF guard (see below)
  billing/
    mod.rs           — ApiKey create/lookup (sha256 of key), balances, ledger, charge/refund
    x402.rs          — 402 challenge builder, X-PAYMENT decode, facilitator client, dev facilitator
  api/
    mod.rs           — router assembly
    tools.rs         — list/get/categories/search
    invoke.rs        — the invoke pipeline (below)
    credits.rs       — keys, topup, me
    usage.rs         — usage + timeseries queries
    openapi.rs       — generate OpenAPI 3.1 JSON from catalog at startup (cached)
  mcp.rs             — MCP streamable-HTTP endpoint (initialize, tools/list, tools/call)
  obs.rs             — metrics registry (hand-rolled counters/histograms -> prometheus text), audit writes
  portal.rs          — include_dir!("portal") served at /, with correct content-types; / -> index.html
```

**No workspace, no proc-macro-heavy deps beyond serde.** Keep compile lean.

## Allowed dependencies (pin to these; minor versions free)

tokio (rt-multi-thread, macros, net, time, signal), axum 0.8, tower, tower-http (cors, trace),
serde, serde_json, serde_yaml, sqlx (runtime-tokio, tls-rustls, postgres, chrono, uuid, migrate —
runtime query API only, NO query!/query_as! compile-time macros so builds don't need a live DB),
uuid (v4, v7, serde), chrono (serde), chrono-tz,
tracing, tracing-subscriber (env-filter, fmt, json), reqwest (default-features=false; rustls-tls,
json, gzip), jsonschema, sha1, sha2, md-5, hmac, crc32fast, hex, base64, bs58, ed25519-dalek (rand_core),
rand 0.8, regex, percent-encoding, url, pulldown-cmark, similar, semver, cron, csv, qrcode,
mime_guess, include_dir, anyhow, thiserror, http, futures.

**axum 0.8 gotcha:** path params use `/{name}` syntax (curly braces), NOT `/:name`.

## The invoke pipeline (REST and MCP share it)

```
resolve tool -> authn (Bearer key | X-PAYMENT | anonymous)
  -> rate limit (per key or per IP token bucket, in-memory)
  -> validate args against manifest.params_schema (jsonschema crate; collect all errors)
  -> billing gate:
       key with sufficient balance        -> reserve price
       valid X-PAYMENT (x402)             -> verify (facilitator or dev), proceed, settle after
       neither                            -> 402 + x402 challenge body (see API_CONTRACT.md)
  -> execute with tokio::time::timeout(manifest.timeout_ms)
  -> on success: charge (ledger row), audit row, metrics; on error: refund reservation, audit, metrics
  -> respond with envelope + X-Request-Id (uuid v7) + X-Credits-Charged headers
```

Charges are **atomic** with the ledger: `UPDATE keys SET balance_micro = balance_micro - $1 WHERE id=$2 AND balance_micro >= $1`
then insert ledger row in the same transaction; if 0 rows updated -> 402.

## Isolation model

- **Tier 0 (builtin):** vetted pure-Rust handlers. Panics caught (`catch_unwind` around sync core),
  strict input size caps (args JSON <= 64 KiB), output cap 256 KiB (truncate + `truncated: true`).
- **Tier 1 (http):** egress only to the manifest's host (derived from its URL template) — the manifest
  IS the allowlist. SSRF guard: scheme must be http/https; resolve every hop; deny loopback,
  RFC1918, link-local, CGNAT, ULA/multicast; max 3 redirects, re-check each hop; response cap
  512 KiB; connect timeout 5 s. Builtins that take arbitrary URLs (web.fetch, net.http_check)
  use the same guard. `JF_ALLOW_PRIVATE=1` disables the private-range denial for local dev ONLY.
- **Tier 2 (microvm, roadmap — decided 2026-07-28):** Firecracker microVMs for untrusted-compute
  tools (`run_python`, `run_node`, shell, headless browser, ffmpeg). Hardware-virt boundary
  (KVM/AMD-V), ~125 ms cold boot / ms-level snapshot-restore, ~5 MB VMM overhead; warm pool,
  VM destroyed after every call; per-VM TAP + default-deny nftables egress (SSRF policy at L3).
  Manifest shape reserved: `"executor": {"kind": "microvm", "config": {"image": "python3.12",
  "entry": "...", "vcpus": 1, "mem_mib": 256}}` — the enum variant exists and returns a clear
  `execution_error` ("microvm tier not yet enabled on this host") until the FC worker pool ships.
  Deployment note: this tier requires KVM-capable (bare-metal) worker hosts; the gateway itself
  still runs anywhere. wasm was considered and demoted: only reconsider if a third-party
  plugin marketplace needs lightweight author-uploaded compute.

## Observability

- `invocations` table: id (uuidv7), ts, key_id?, tool, status (ok|error|invalid_args|payment_required|timeout|upstream_error),
  http_status, credits_micro, latency_ms, error_code?, source (rest|mcp), args_bytes, result_bytes, request_id.
- Metrics (hand-rolled registry in obs.rs, rendered as Prometheus text at /metrics):
  `invocations_total{tool,status}`, `invoke_latency_ms` histogram (buckets 5,10,25,50,100,250,500,1000,2500,5000,10000),
  `credits_charged_micro_total`, `payments_total{network,outcome}`, `http_requests_total{route,code}`, process uptime gauge.
- tracing: JSON logs when `JF_LOG_FORMAT=json`, pretty otherwise; span per request with request_id.

## Billing model

- 1 credit = 1_000_000 microcredits. Anchor price: **1 USDC = 10,000 credits** (1 credit = $0.0001).
- Tool prices in the manifest (`price_credits`), typical: builtin 1, http 5, solana_rpc 3.
- API keys: format `jf_sk_<26 lowercase base32 chars>`; store only sha256 hex; keep first
  10 chars as display prefix. Dev mode seeds one key with 100,000 credits, printed to stdout at boot.
- x402: see API_CONTRACT.md §x402. Facilitator client POSTs /verify and /settle. When
  `JF_FACILITATOR_URL` is unset and dev mode is on, the built-in **dev facilitator** accepts payloads
  with `scheme:"exact"` and `payload.devToken == config.dev_pay_token` — enough to demo the full
  402 → pay → 200 loop locally, honestly labeled in docs.

## Config (env)

| var | default | notes |
|---|---|---|
| JF_PORT | 8402 | |
| JF_DATABASE_URL | postgres://jackfield:jackfield@127.0.0.1:5433/jackfield | sqlx PgPool; migrations run at boot |
| JF_DEV_MODE | 1 | seeds key, enables dev facilitator + open key creation |
| JF_ADMIN_TOKEN | random at boot (printed) | admin endpoints |
| JF_FACILITATOR_URL | (empty) | x402 facilitator base URL |
| JF_PAYTO | 11111111111111111111111111111111 | Solana address receiving USDC |
| JF_NETWORK | solana | x402 network id (`solana` \| `solana-devnet`) |
| JF_RPC_URL | https://api.mainnet-beta.solana.com | for solana_rpc handler |
| JF_ALLOW_PRIVATE | 0 | disable SSRF private-range block (dev only) |
| JF_LOG_FORMAT | pretty | `json` in prod |

`(env prefix "JF_" here is a placeholder — the real prefix is the brand key_prefix uppercased; the
backend agent will receive the final name and must use it consistently.)`

## Boot sequence

1. Load config; init tracing.
2. Connect PgPool (retry ~10s with backoff so `docker compose up` ordering doesn't matter); run embedded migrations.
3. Load + validate catalog from `./catalog/*.json` (also embedded via include_dir as fallback when
   the dir is missing — embed the catalog dir too). Invalid manifest => log warn + skip; `--validate` flag => exit 1 listing every problem.
4. Build OpenAPI doc (cached Arc<String>).
5. Seed dev key if dev mode and no keys exist.
6. Serve. Graceful shutdown on SIGINT/SIGTERM.

## Deployment story (docs agent)

Dockerfile: multi-stage, `FROM rust:1-slim` build -> `FROM gcr.io/distroless/cc` (or debian:stable-slim)
run stage, copy binary only (assets embedded). docker-compose.yml: gateway + postgres:16-alpine.
README cost math: gateway on shared-cpu-1x fly.io / $4 Hetzner; Postgres = managed free tier
(Neon/Supabase) or the same box's container. Horizontal scale: N stateless gateway replicas, one PG.
