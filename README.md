<div align="center">
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" width="96" height="96" fill="none" role="img" aria-label="jackfield logomark"><g stroke="currentColor" stroke-width="3.5"><circle cx="32" cy="20" r="6.5"/><circle cx="50" cy="20" r="6.5"/><circle cx="14" cy="44" r="6.5"/><circle cx="32" cy="44" r="6.5"/></g><path d="M14 20C14 38 50 26 50 44" stroke="#FF6A1A" stroke-width="4.5" stroke-linecap="round"/><circle cx="14" cy="20" r="7" fill="#FF6A1A"/><circle cx="14" cy="20" r="2.5" fill="#0B0E12"/><circle cx="50" cy="44" r="7" fill="#FF6A1A"/><circle cx="50" cy="44" r="2.5" fill="#0B0E12"/></svg>

# jackfield

**Jack in once. Reach every tool.**

</div>

A jackfield is a patchbay: a machined rack panel that is literally a field of jacks,
where one cable patches any source to any destination. This one is for AI agents.
One HTTPS jack in front — REST or MCP — and 170+ tools routed behind the panel:
web fetch, Solana RPC, market data, text, crypto, time, JSON, and more. Every
invocation logged, metered, and sandboxed.

It is one Rust binary. Portal, docs, and catalog are embedded. State lives in
PostgreSQL, so the gateway itself is stateless and scales to N replicas. Idle
RSS target is under 30 MB. The gateway runs on a $4 VPS, and any agent can pay
per call in USDC over x402 with no account — or run on prepaid credits.

Where others sell integration platforms, jackfield is a piece of infrastructure
hardware you can hear click when the patch lands.

## 60-second quickstart

Clone, then:

```bash
cargo run
```

The server listens on `http://127.0.0.1:8402`. Dev mode is on by default and
prints three things to stdout at boot:

- a seeded API key (`jf_sk_...`) loaded with **100,000 credits**
- an admin token (for `/v1/admin/*`)
- a dev pay token (for demoing the x402 payment loop locally)

Patch in a call (paste your seeded key):

```bash
curl -s -X POST http://127.0.0.1:8402/v1/tools/text_uppercase/invoke \
  -H "Authorization: Bearer jf_sk_..." \
  -H "Content-Type: application/json" \
  -d '{"args": {"text": "hello, field"}}'
```

```json
{
  "ok": true,
  "result": { "text": "HELLO, FIELD" },
  "usage": { "credits": 1.0, "credits_micro": 1000000, "latency_ms": 1, "request_id": "0198..." }
}
```

That call cost 1 credit ($0.0001). The `X-Credits-Charged` header says the same
thing in microcredits.

Wire it into Claude Code as an MCP server:

```bash
claude mcp add --transport http jackfield http://127.0.0.1:8402/mcp \
  --header "Authorization: Bearer jf_sk_..."
```

Then ask Claude for the current Solana slot or an uppercase string — the field
lights up. See [docs/MCP.md](docs/MCP.md) for Claude Desktop and other clients,
and [examples/](examples/) for runnable REST walkthroughs in bash, Python, and Node.

## Architecture

One process, one binary, one Postgres of state.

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
```

Every invocation — REST or MCP — runs the same pipeline:

```
resolve tool → authn (Bearer key | X-PAYMENT | anonymous)
  → rate limit (token bucket, per key or per IP)
  → validate args against the tool's JSON Schema (all errors collected)
  → billing gate: sufficient balance → reserve · valid x402 payment → proceed · neither → 402
  → execute under the manifest's timeout
  → charge or refund atomically, write the audit row, bump metrics
  → respond with envelope + X-Request-Id + X-Credits-Charged
```

## The catalog

Tools are declarative JSON manifests in `catalog/*.json`: name, description,
price, timeout, a strict JSON Schema for arguments, and an executor. The server
validates every manifest at boot; `--validate` checks the whole catalog and
exits 1 listing every problem. 170+ tools ship across these categories:

| category | tools | examples |
|---|---|---|
| solana | 27+ | `solana_get_balance`, `solana_get_transaction`, `solana_get_epoch_info` |
| encoding | 14 | base64, hex, url, html, base58, `jwt_decode` |
| text | 12+ | `text_uppercase`, regex ops, diff, templates |
| json_data | 12 | query, merge-patch, diff, schema validate, csv↔json, yaml↔json |
| crypto | 11 | sha/hmac digests, ed25519 keygen/sign/verify |
| dev_data | 10 | GitHub repos/users, npm, PyPI, crates.io, Hacker News |
| math | 9 | safe expression eval, stats, base conversion |
| time | 9 | timezone convert, parse/format, `cron_explain` |
| dev | 9 | color convert, semver, `qr_generate`, markdown→html |
| units | 8 | length, mass, temperature, data, duration, speed, area, volume |
| knowledge | 8 | Wikipedia, dictionary, Open Library, REST Countries |
| web | 7 | `web_fetch`, `http_check`, URL parse/build, link extraction |
| random | 7 | numbers, passwords, `dice_roll`, shuffle |
| crypto_prices | 5 | CoinGecko prices/trending/markets, Coinbase spot |
| network | 4 | DNS lookup, CIDR calc, IP validate |
| weather | 4 | Open-Meteo forecast, air quality, geocoding |
| geo | 4 | haversine distance, Nominatim geocode/reverse |
| fun | 4 | xkcd, IP lookup, Open Food Facts |
| finance | 3 | Frankfurter FX rates, convert, historical |
| identifiers | 4 | UUID v4/v7, nanoid, human slugs |

Discovery is self-describing: `GET /v1/tools?q=weather`, `GET /v1/categories`,
`GET /v1/tools/{name}` for the full schema and examples, and `GET /openapi.json`
for the whole surface as OpenAPI 3.1. Manifest format:
[docs/design/CATALOG_SPEC.md](docs/design/CATALOG_SPEC.md).

## Payments

Money is integer microcredits. 1 credit = 1,000,000 µcr. **1 USDC = 10,000
credits**, so 1 credit = $0.0001. Builtin tools cost 1 credit, Solana RPC 3,
HTTP tools 5. Two ways to pay:

**Prepaid credits.** Create a key, top it up, spend it down. Charges are atomic
with the ledger — a call that fails is refunded in the same transaction.

**x402 pay-per-call.** No account, no key. Call a tool anonymously and the
server answers `402 Payment Required` with a machine-readable challenge: this
exact amount of USDC (6 decimals) on Solana, to this address. The agent pays,
retries with an `X-PAYMENT` header, and gets its `200` plus a settlement
receipt in `X-PAYMENT-RESPONSE`.

```
agent ── POST /v1/tools/web_fetch/invoke ──────────────► 402 + x402 challenge
agent ── pays 0.0005 USDC, retries with X-PAYMENT ─────► 200 + result
                                                          + X-PAYMENT-RESPONSE receipt
```

In dev mode a built-in **dev facilitator** accepts a token printed at boot, so
the full 402 → pay → 200 loop runs locally with no chain involved — honestly
labeled, no real settlement. Point `JF_FACILITATOR_URL` at a real x402
facilitator for production. Full flow with exact JSON bodies:
[docs/X402.md](docs/X402.md).

## Isolation

Tools run on your server, so the blast radius is engineered down:

- **Tier 0 — builtin.** Vetted pure-Rust handlers. Panics caught. Args capped
  at 64 KiB, output capped at 256 KiB (truncated results say `truncated: true`).
- **Tier 1 — http.** Egress allowed only to the host in the tool's manifest —
  the manifest is the allowlist. SSRF guard on every hop: http/https only;
  loopback, RFC1918, link-local, CGNAT, ULA, and multicast denied; max 3
  redirects, each re-checked; 512 KiB response cap; 5 s connect timeout.
  Builtins that take arbitrary URLs (`web_fetch`, `http_check`) go through the
  same guard. `JF_ALLOW_PRIVATE=1` lifts the private-range block for local dev only.
- **Tier 2 — wasm.** Roadmap. The executor slot exists; it currently returns a
  clear `unimplemented` error. This is the path for third-party tools.

Plus strict per-tool timeouts, per-key rate limits (20 req/s, burst 60) and
per-IP anonymous limits (5 req/s, burst 20).

## Observability

Every invocation writes an audit row: tool, status, credits, latency, sizes,
source (rest/mcp), request id. Three ways to read it back:

- **`GET /metrics`** — Prometheus text: `invocations_total{tool,status}`,
  an `invoke_latency_ms` histogram, `credits_charged_micro_total`,
  `payments_total{network,outcome}`, `http_requests_total{route,code}`, uptime.
- **Usage API** — `GET /v1/usage` (summary + recent invocations for your key)
  and `GET /v1/usage/timeseries?hours=24` (zero-filled hourly buckets).
- **Logs** — structured tracing with a span per request; `JF_LOG_FORMAT=json`
  for machines, pretty for humans. Every response carries `X-Request-Id`.

Reference and example PromQL: [docs/OBSERVABILITY.md](docs/OBSERVABILITY.md).

## What it costs to run

The design goal is a gateway whose infrastructure bill is a rounding error.

- **One static binary.** Portal, docs, and catalog embedded. Nothing else to deploy.
- **PostgreSQL for state, and only state.** The gateway is stateless — a
  managed free tier (Neon, Supabase) or the shipped `docker-compose.yml`
  postgres container covers it; the ledger stays consistent at any replica count.
- **Idle RSS under 30 MB** (design target). Fits the smallest instance every
  cloud sells.

Concrete arithmetic:

| item | number |
|---|---|
| Hetzner CX22 (2 vCPU, 4 GB) | ~$4.30/month |
| fly.io shared-cpu-1x, 256 MB | ~$2/month |
| credits to cover a $4.30 VPS | 43,000 builtin calls (1 credit each) |
| same, in HTTP tool calls | 8,600 calls at 5 credits |
| audit row size | a few hundred bytes; ~3.7M rows/year at 10k calls/day ≈ ~1 GB |

At 10,000 builtin invocations a day you gross ~$30/month against ~$4 of
infrastructure. The margin is the point. The gateway is already stateless —
run N replicas against one Postgres to scale horizontally.

## Configuration

Everything is environment variables, prefix `JF_`:

| var | default | notes |
|---|---|---|
| `JF_PORT` | `8402` | listen port |
| `JF_DATABASE_URL` | `postgres://jackfield:jackfield@127.0.0.1:5433/jackfield` | PostgreSQL connection string; migrations run at boot with connect retry |
| `JF_DEV_MODE` | `1` | seeds a funded key, enables the dev facilitator and open key creation. Set `0` in production |
| `JF_ADMIN_TOKEN` | random at boot (printed) | auth for admin endpoints |
| `JF_FACILITATOR_URL` | (empty) | x402 facilitator base URL; empty + dev mode = built-in dev facilitator |
| `JF_PAYTO` | `11111111111111111111111111111111` | Solana address receiving USDC |
| `JF_NETWORK` | `solana` | x402 network id: `solana` \| `solana-devnet` |
| `JF_RPC_URL` | `https://api.mainnet-beta.solana.com` | upstream for the `solana_rpc` handler |
| `JF_ALLOW_PRIVATE` | `0` | disable the SSRF private-range block — dev only |
| `JF_LOG_FORMAT` | `pretty` | `json` in production |

Flags: `--port <n>` overrides the port, `--validate` checks the catalog and exits.

## Development

```bash
make build         # cargo build --release
make run           # dev server, dev mode on
make test          # cargo test
make validate      # cargo run -- --validate  (lints every catalog manifest)
make docker-build  # multi-stage image, binary only
make docker-run    # docker compose up: gateway + postgres
```

Docs live in [docs/](docs/): [API.md](docs/API.md) · [MCP.md](docs/MCP.md) ·
[X402.md](docs/X402.md) · [SELF_HOSTING.md](docs/SELF_HOSTING.md) ·
[OBSERVABILITY.md](docs/OBSERVABILITY.md). Design contracts are in
[docs/design/](docs/design/).

## Roadmap

- **wasm executor tier** — sandboxed third-party tools, the Tier 2 slot in the
  executor enum.
- **Production x402 settlement** — first-class facilitator integrations and
  on-chain settlement hardening beyond the dev loop.
- **Catalog namespaces + versioning** — `vendor/tool@version`, so catalogs can
  be published, pinned, and diffed.

## License

MIT. See [LICENSE](LICENSE). The panel is yours; patch what you like.
