#!/usr/bin/env node
// jackfield example agent — Node 18+, global fetch, no dependencies.
// Discovers tools, invokes a few, pays a 402 with the dev facilitator token,
// prints usage. Run the server first (`cargo run`), then:
//
//   node examples/agent.mjs
//
// Env (optional): JF_URL, JF_KEY, DEV_PAY_TOKEN (printed at server boot).

const BASE = process.env.JF_URL ?? "http://127.0.0.1:8402";

async function api(method, path, { body, headers } = {}) {
  const res = await fetch(BASE + path, {
    method,
    headers: { "Content-Type": "application/json", ...headers },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  return { status: res.status, headers: res.headers, json: await res.json() };
}
const say = (s) => console.log(`\n== ${s}`);

// 1. health
const { json: health } = await api("GET", "/v1/health");
say(`health: ${health.status} — ${health.tools} tools on the field (v${health.version})`);

// 2. key: use JF_KEY or create + dev-topup one (dev mode)
let key = process.env.JF_KEY;
if (!key) {
  say("no JF_KEY — creating a key and granting 1000 dev credits");
  const created = await api("POST", "/v1/keys", { body: { label: "example agent (node)" } });
  key = created.json.key;
  await api("POST", "/v1/credits/topup", {
    body: { credits: 1000, dev: true },
    headers: { Authorization: `Bearer ${key}` },
  });
}
const auth = { Authorization: `Bearer ${key}` };

// 3. discover
const { json: found } = await api("GET", "/v1/tools?q=uppercase&limit=3");
say(`discovery: ${found.total} match "uppercase"`);
for (const t of found.tools) console.log(`   ${t.name}  (${t.price_credits} cr) — ${t.description}`);

// 4. invoke a few
for (const [tool, args] of [
  ["text_uppercase", { text: "hello from node" }],
  ["solana_get_slot", {}],
]) {
  say(`invoke ${tool}`);
  const { status, headers, json } = await api("POST", `/v1/tools/${tool}/invoke`, {
    body: { args }, headers: auth,
  });
  if (json.ok) {
    console.log(`   result: ${JSON.stringify(json.result).slice(0, 120)}`);
    console.log(`   cost: ${json.usage.credits} cr (${headers.get("x-credits-charged")} ucr), ${json.usage.latency_ms} ms`);
  } else {
    console.log(`   ${status} ${json.error.code}: ${json.error.message}`);
  }
}

// 5. the 402 paywall: anonymous call, then pay with the dev token
say("anonymous invoke -> 402 x402 challenge");
const anon = await api("POST", "/v1/tools/text_uppercase/invoke", { body: { args: { text: "pay me" } } });
console.log(`   status: ${anon.status}`);
if (anon.status === 402) {
  const offer = anon.json.accepts[0];
  const err = anon.json.error;
  const errMsg = typeof err === "string" ? err : err.message;
  console.log(`   ${errMsg} — pay ${offer.maxAmountRequired} USDC atomic units to ${offer.payTo}`);
  const devToken = process.env.DEV_PAY_TOKEN;
  if (devToken) {
    const xPayment = Buffer.from(JSON.stringify({
      x402Version: 1, scheme: "exact", network: offer.network, payload: { devToken },
    })).toString("base64");
    say("retry with X-PAYMENT (dev facilitator) -> 200");
    const paid = await api("POST", "/v1/tools/text_uppercase/invoke", {
      body: { args: { text: "pay me" } }, headers: { "X-PAYMENT": xPayment },
    });
    console.log(`   status: ${paid.status}, result: ${JSON.stringify(paid.json.result)}`);
    const receipt = paid.headers.get("x-payment-response");
    if (receipt) console.log(`   settle receipt: ${Buffer.from(receipt, "base64")}`);
  } else {
    console.log("   (set DEV_PAY_TOKEN — printed at server boot — to run the paid retry)");
  }
}

// 6. usage
const { json: usage } = await api("GET", "/v1/usage?limit=5", { headers: auth });
const s = usage.summary;
say(`usage: ${s.count} calls, ${s.error_count} errors, ${s.credits_spent_micro / 1e6} credits spent, avg ${s.avg_latency_ms.toFixed(1)} ms`);
for (const i of usage.invocations)
  console.log(`   ${i.ts}  ${i.tool}  ${i.status}  ${i.credits_micro / 1e6} cr  ${i.latency_ms} ms [${i.source}]`);

const { json: me } = await api("GET", "/v1/keys/me", { headers: auth });
say(`balance: ${me.balance_credits} credits`);
