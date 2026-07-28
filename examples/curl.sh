#!/usr/bin/env bash
# jackfield — end-to-end REST walkthrough in curl.
#
# Start the server first:            cargo run
# Then run this from anywhere:       bash examples/curl.sh
#
# Environment (all optional):
#   JF_URL         gateway base URL          (default http://127.0.0.1:8402)
#   JF_KEY         an existing API key       (default: creates one — dev mode)
#   DEV_PAY_TOKEN  the dev pay token printed at server boot; enables the
#                  402 -> pay -> 200 section. Without it, you still see the
#                  402 challenge, just not the paid retry.
#
# Requires: curl. Uses python3 for pretty-printing when present.

set -euo pipefail

JF_URL="${JF_URL:-http://127.0.0.1:8402}"
JF_KEY="${JF_KEY:-}"
DEV_PAY_TOKEN="${DEV_PAY_TOKEN:-}"

say() { printf '\n\033[1;33m== %s\033[0m\n' "$*"; }
pp()  { python3 -m json.tool 2>/dev/null || cat; }

# ---------------------------------------------------------------- discovery --
say "health — is the panel powered on?"
curl -s "$JF_URL/v1/health" | pp

say "categories"
curl -s "$JF_URL/v1/categories" | pp

say "search the catalog: q=uppercase"
curl -s "$JF_URL/v1/tools?q=uppercase&limit=5" | pp

say "tool detail — full params_schema, price, timeout, examples"
curl -s "$JF_URL/v1/tools/text_uppercase" | pp

# --------------------------------------------------------------------- keys --
# In dev mode key creation is open. In production it requires the admin token.
if [ -z "$JF_KEY" ]; then
  say "create an API key (dev mode) — plaintext shown exactly once"
  KEY_RESP=$(curl -s -X POST "$JF_URL/v1/keys" \
    -H "Content-Type: application/json" \
    -d '{"label": "curl walkthrough"}')
  printf '%s\n' "$KEY_RESP" | pp
  JF_KEY=$(printf '%s' "$KEY_RESP" | sed -n 's/.*"key":"\([^"]*\)".*/\1/p')

  say "dev topup — grant 1000 credits instantly (dev mode only)"
  curl -s -X POST "$JF_URL/v1/credits/topup" \
    -H "Authorization: Bearer $JF_KEY" \
    -H "Content-Type: application/json" \
    -d '{"credits": 1000, "dev": true}' | pp
fi

# ------------------------------------------------------------------- invoke --
say "invoke text_uppercase (1 credit) — note X-Credits-Charged + X-Request-Id"
curl -si -X POST "$JF_URL/v1/tools/text_uppercase/invoke" \
  -H "Authorization: Bearer $JF_KEY" \
  -H "Content-Type: application/json" \
  -d '{"args": {"text": "hello, field"}}'

say "invoke solana_get_slot (3 credits) — a live Solana RPC through the gateway"
curl -s -X POST "$JF_URL/v1/tools/solana_get_slot/invoke" \
  -H "Authorization: Bearer $JF_KEY" \
  -H "Content-Type: application/json" \
  -d '{"args": {}}' | pp

say "bad args -> 400 invalid_args, every schema error listed in details.errors"
curl -s -X POST "$JF_URL/v1/tools/text_uppercase/invoke" \
  -H "Authorization: Bearer $JF_KEY" \
  -H "Content-Type: application/json" \
  -d '{"args": {"nope": 1}}' | pp

say "unknown tool -> 404 unknown_tool"
curl -s -X POST "$JF_URL/v1/tools/no_such_jack/invoke" \
  -H "Authorization: Bearer $JF_KEY" \
  -H "Content-Type: application/json" \
  -d '{"args": {}}' | pp

# -------------------------------------------------------------------- usage --
say "who am I — balance and lifetime totals"
curl -s "$JF_URL/v1/keys/me" -H "Authorization: Bearer $JF_KEY" | pp

say "usage — summary + recent invocations (newest first)"
curl -s "$JF_URL/v1/usage?limit=5" -H "Authorization: Bearer $JF_KEY" | pp

say "usage timeseries — hourly buckets, zero-filled"
curl -s "$JF_URL/v1/usage/timeseries?hours=24" -H "Authorization: Bearer $JF_KEY" | pp

# ---------------------------------------------------------------- x402 flow --
# Anonymous call: no key, no X-PAYMENT -> 402 with a machine-readable challenge.
say "anonymous invoke -> 402 Payment Required (x402 challenge body)"
curl -s -X POST "$JF_URL/v1/tools/text_uppercase/invoke" \
  -H "Content-Type: application/json" \
  -d '{"args": {"text": "pay me"}}' | pp

if [ -n "$DEV_PAY_TOKEN" ]; then
  # Dev facilitator: a payment is valid iff scheme == "exact" and
  # payload.devToken matches the token the server printed at boot.
  # X-PAYMENT is base64(JSON payment payload) per x402 v1.
  X_PAYMENT=$(printf '{"x402Version":1,"scheme":"exact","network":"solana","payload":{"devToken":"%s"}}' \
    "$DEV_PAY_TOKEN" | base64 | tr -d '\n')

  say "retry with X-PAYMENT -> 200 + X-PAYMENT-RESPONSE settle receipt"
  curl -si -X POST "$JF_URL/v1/tools/text_uppercase/invoke" \
    -H "Content-Type: application/json" \
    -H "X-PAYMENT: $X_PAYMENT" \
    -d '{"args": {"text": "pay me"}}'

  say "topup via x402: without X-PAYMENT -> 402 challenge for credits/10000 USDC"
  curl -s -X POST "$JF_URL/v1/credits/topup" \
    -H "Authorization: Bearer $JF_KEY" \
    -H "Content-Type: application/json" \
    -d '{"credits": 1000}' | pp

  say "topup with X-PAYMENT -> 200 + receipt"
  curl -s -X POST "$JF_URL/v1/credits/topup" \
    -H "Authorization: Bearer $JF_KEY" \
    -H "X-PAYMENT: $X_PAYMENT" \
    -H "Content-Type: application/json" \
    -d '{"credits": 1000}' | pp
else
  say "skip paid retry — set DEV_PAY_TOKEN (printed at server boot) to run the full 402 -> pay -> 200 loop"
fi

# ------------------------------------------------------------ observability --
say "prometheus metrics (first 20 lines)"
curl -s "$JF_URL/metrics" | head -n 20

say "done — the whole API, machine-readable: $JF_URL/openapi.json"
