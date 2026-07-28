# jackfield — Phase 2 design: MPP + Firecracker compute tier

> Status: **roadmap / design-locked, not implemented.** Decided 2026-07-28. v0 ships with the
> builtin + SSRF-guarded HTTP executor tiers and x402 one-shot payments (see ARCHITECTURE.md).
> Phase 2 adds two coupled capabilities: the **Machine Payment Protocol (MPP)** and the
> **Firecracker microVM executor tier**. They are designed together because untrusted metered
> compute is MPP's first consumer.

## Why these two, together

v0 billing is one price per call, debited from a prepaid balance or paid one-shot via x402 (HTTP
402 → pay USDC on Solana → 200). That model breaks down for two things phase 2 introduces:

1. **Variable-cost compute.** A Firecracker tool (`run_python`, headless browser, ffmpeg) costs
   real, *variable* resources — vCPU-ms, memory-seconds, wall time. A flat `price_credits` either
   overcharges the cheap calls or loses money on the expensive ones.
2. **High-frequency agents.** Settling one Solana transaction per tool call is too slow and too
   expensive once an agent makes thousands of calls a minute. Machine economies need micropayments
   that settle *net*, not per-call.

MPP solves both: it is the payment layer, Firecracker is the first workload that requires it.

---

## Part A — Machine Payment Protocol (MPP)

MPP is jackfield's superset of x402: a machine-native protocol for agents to fund, meter, cap, and
settle spending without a human in the loop. x402 remains the entry point (an agent with no account
can always pay one-shot); MPP is what an agent graduates to for volume, streaming, and delegated budgets.

### A.1 Primitives

1. **Agent wallet + identity.** A key optionally binds a Solana pubkey. Requests can be Ed25519-signed
   (`X-MPP-Signature` over a canonical request digest + nonce) so the payer is cryptographically
   provable and replay is prevented. Reuses the existing `ed25519_*` builtins — an agent can sign
   with the same tooling the catalogue already exposes.

2. **Payment channels (the core scaling primitive).** Instead of one on-chain tx per call:
   - **Open:** agent locks USDC into a channel (on-chain deposit to a jackfield settlement program /
     escrow PDA). Returns a `channel_id` and starting balance.
   - **Spend:** each call carries a signed **voucher** — a monotonically increasing cumulative-spend
     authorization (`{channel_id, cumulative_micro, nonce, sig}`), verified off-chain in microseconds.
     No on-chain hop on the hot path.
   - **Close/settle:** either party settles the latest voucher on-chain; net amount moves, remainder
     refunds to the agent. Unilateral close with a challenge window guards against stale-voucher fraud.
   - This is what makes thousands of calls/minute cheap: O(1) on-chain ops per channel, not per call.

3. **Budgets & delegated allowances.** An owner funds a wallet and issues a scoped, signed
   **capability grant** to a sub-agent: max spend per window (hour/day), per-tool price ceilings,
   tool/category allowlist, expiry. The gateway enforces the envelope before every charge. Lets you
   hand an autonomous agent a leash, not the keys to the treasury.

4. **Streaming / metered settlement.** For long or resource-priced tools, the price is a *rate*, not
   a scalar. The gateway meters actual usage and debits the channel/balance at close. Vouchers can be
   re-signed mid-stream for very long jobs (checkpoint settlement).

5. **Escrow for fallible work.** Reserve an estimated max at start; on success settle the *actual*
   metered cost and refund the remainder; on failure/timeout, full refund. Atomic, same ledger
   discipline as v0's reserve→charge/refund, extended with a "settle actual ≤ reserved" step.

6. **Verifiable receipts.** Every settled call returns a signed receipt (extends x402's
   `X-PAYMENT-RESPONSE`): `{request_id, tool, metered, amount_micro, channel_id?, tx?, gateway_sig}`.
   Content-addressed and linked to the invocation audit row — the observability trail and the payment
   trail are the same trail.

7. **Machine-readable terms (discovery).** `GET /.well-known/mpp` advertises accepted networks/assets,
   channel program address, voucher schema, per-tool pricing model (flat vs metered rate), and budget
   grant format — so an agent can *plan* spend before it calls. Mirrors how `/v1/tools` advertises
   capability; MPP advertises cost.

8. **Settlement abstraction.** USDC-on-Solana is the default rail (SPL token, `payTo`, facilitator or
   the jackfield channel program). The verify/settle interface is rail-agnostic so additional assets
   or an alternate facilitator can slot in without touching the tool layer.

### A.2 Surface (reserved, not built)

```
GET  /.well-known/mpp                     machine-readable payment terms
POST /v1/mpp/channels                     open a channel (body: deposit tx / amount) -> {channel_id, balance_micro}
GET  /v1/mpp/channels/{id}                channel state {balance, spent, last_nonce, status}
POST /v1/mpp/channels/{id}/close          settle latest voucher on-chain -> receipt
POST /v1/mpp/grants                        mint a delegated budget grant (owner-signed) -> capability token
```
Per-call MPP headers (in addition to today's `Authorization` / `X-PAYMENT`):
```
X-MPP-Channel:   <channel_id>
X-MPP-Voucher:   base64({channel_id, cumulative_micro, nonce, sig})
X-MPP-Grant:     <capability token>          (optional, delegated budget)
X-MPP-Signature: <ed25519 sig over request digest>   (optional, provable payer)
```
Invoke pipeline gains a branch: authn already resolves `key | X-PAYMENT | anonymous`; MPP adds
`channel-voucher` as a fourth payer type, gated by grant envelope, settled per §A.1.5/6.

### A.3 Solana specifics

- Asset: USDC SPL mint (mainnet `EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v`), 6 decimals; anchor
  price unchanged (1 USDC = 10,000 credits, so 1 credit = $0.0001).
- Channels: a small on-chain program with per-channel escrow PDAs (deposit, unilateral-close with
  challenge window, cooperative-close fast path). Pinocchio is a natural fit for a lean program (aligns
  with the house stack); a facilitator can front verify/settle for agents that don't want to sign txs.
- Vouchers settle off-chain; only open/close touch the chain. Net O(1) on-chain cost per channel.

---

## Part B — Firecracker microVM executor tier (Tier 2)

Adds an executor kind for untrusted, arbitrary compute that builtins (vetted, in-process) and HTTP
tools (execute upstream) can't safely offer.

### B.1 Model

- **Boundary:** hardware virtualization (KVM/AMD-V). Each call runs in a fresh Firecracker microVM;
  the VM is destroyed after the call. ~125 ms cold boot, ms-level snapshot-restore, ~5 MB VMM overhead.
- **Warm pool:** pre-booted, snapshot-restored VMs per runtime image, sized to host cores; a call
  claims one, runs, the VM is torn down and the pool refills. Keeps p50 latency low.
- **Images:** minimal kernel + rootfs per runtime (`python3.12`, `node22`, `bash`, headless-chromium,
  `ffmpeg`). Read-only rootfs + ephemeral overlay.
- **Egress:** per-VM TAP interface, default-deny nftables; the SSRF policy that today lives in the HTTP
  executor moves to L3 for this tier (no private ranges, no metadata IP, explicit allowlist per tool).
- **Command channel:** vsock; host sends `{entry, args, limits}`, VM streams stdout/stderr/exit +
  a resource meter (vCPU-ms, peak RSS, wall time).
- **Isolation extras:** seccomp (Firecracker's built-in filter), jailer (cgroups + namespaces +
  chroot), no host FS mounts, hard wall-clock + memory + output caps, one call per VM lifetime.

### B.2 Reserved manifest shape

```json
"executor": { "kind": "microvm", "config": {
  "image": "python3.12",
  "entry": "python3 /work/main.py",
  "vcpus": 1,
  "mem_mib": 256,
  "wall_ms": 20000,
  "egress": []
}}
```
Until the worker pool ships, the `microvm` executor variant exists in the enum and returns a clear
`execution_error`: *"microvm tier not yet enabled on this host."* Tools of this kind can be listed in
the catalogue but are marked `available: false` in `/v1/tools` on non-KVM hosts.

### B.3 Candidate tools (added to catalogue with MPP metered pricing)

`run_python`, `run_node`, `run_bash`, `render_html` (headless screenshot/PDF), `transcode_media`
(ffmpeg), `run_sql_sqlite` (ephemeral in-VM db). Priced as a metered rate, not a flat credit.

### B.4 Host requirements

Requires a KVM-capable (bare-metal) worker host — verified present on the current box (AMD EPYC 9555P,
AMD-V, `/dev/kvm` available, kernel 6.12). The gateway itself stays portable; only microVM workers
need bare metal. Workers can be a separate fleet the gateway dispatches to, keeping the stateless
gateway/one-Postgres topology intact.

---

## Part C — Where MPP meets Firecracker (the reason they ship together)

A Firecracker call is the canonical MPP workload:

1. Agent invokes `run_python` with a channel (or one-shot x402). Manifest declares a **metered rate**
   (e.g. base + N credits per vCPU-second + M per MB-second), plus an estimated-max.
2. Gateway **escrows** the estimated max against the channel/balance (§A.1.5) — refuses if the budget
   grant envelope (§A.1.3) forbids it.
3. Warm microVM claimed; code runs under hard caps; vsock meter reports **actual** vCPU-ms / RSS /
   wall time.
4. Gateway computes actual cost from the metered rate, **settles ≤ escrow**, refunds the remainder.
   On crash/timeout/OOM: full refund, `execution_error`, audit row records the (unbilled) attempt.
5. Returns result + a signed MPP receipt tying `request_id` ↔ metered usage ↔ amount ↔ (voucher/tx).

Net effect: an agent with **no account** can `X-PAYMENT` an escrow, get a hardware-isolated sandbox,
run arbitrary code, and pay **exactly** for the CPU it burned — the machine-payments-for-machine-compute
story end to end.

---

## Phase-2 workstreams (tracked)

1. On-chain: jackfield channel/escrow program (Solana, pinocchio) + facilitator verify/settle.
2. Gateway: MPP payer branch in the invoke pipeline (channels, vouchers, grants, escrow settle-actual),
   `/v1/mpp/*` + `/.well-known/mpp`, signed receipts, reserved headers.
3. Compute: Firecracker worker pool (images, jailer, warm pool, vsock protocol, nftables egress),
   `microvm` executor wired to metered billing.
4. Catalogue: compute tools with metered pricing; `available` flag by host capability.
5. Docs/portal: MPP guide (channels vs x402), metered-pricing display, budget-grant UX in the console.

Non-goals for phase 2: fiat rails, a third-party plugin marketplace (the wasm tier stays shelved unless
author-uploaded compute is needed), cross-gateway A2A clearing (possible later; MPP receipts are the seam).
