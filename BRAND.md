# jackfield — brand

**jackfield** (always lowercase) — the pro-audio name for a patchbay: a machined rack panel that is
literally a field of jacks, where one cable patches any source to any destination. One socket in
front (your HTTPS endpoint), hundreds of routable tools behind the panel, every patch visible and
metered.

- **Tagline:** Jack in once. Reach every tool.
- **Domain:** jackfield.dev (api.jackfield.dev / mcp.jackfield.dev)
- **Key prefix:** `jf` → API keys `jf_sk_...`, env vars `JF_*`
- **Positioning:** jackfield is the patchbay for AI agents: one HTTPS jack in front, hundreds of
  tools routed behind the panel — web fetch, Solana RPC, market data, utilities — every invocation
  logged, metered, and sandboxed. A single Rust binary that idles on a $5 VPS. Any agent can pay
  per call in USDC over x402 with no account, or run on prepaid credits. Where others sell
  integration platforms, jackfield sells a piece of infrastructure hardware you can hear click
  when the patch lands.

## Palette

| token | hex | role |
|---|---|---|
| `--bg` | `#0B0E12` | page background (gunmetal black) |
| `--surface` | `#141A21` | cards, panels, code blocks |
| `--text` | `#E7ECF1` | primary text |
| `--muted` | `#8B97A5` | secondary text (derived; AA on bg) |
| `--accent` | `#FF6A1A` | **the patch** — active routes, primary CTAs, the cable in the mark |
| `--accent2` | `#34D399` | **settled** — successful calls, paid 402s, healthy status |
| `--line` | `#232B35` | hairline borders (derived) |

Color roles are semantic: orange = an active patch / action; green = settled / success. Never swap them.

## Typography

Mono-first, like silkscreen on test equipment.
- Wordmark + headings: `ui-monospace, 'SF Mono', Menlo, Consolas, 'Liberation Mono', monospace` —
  wordmark always lowercase `jackfield`, regular weight, `-0.02em` tracking.
- Body/UI: `system-ui, -apple-system, 'Segoe UI', Roboto, Helvetica, Arial, sans-serif`.
- All metrics, prices, latencies, API keys: mono stack with `font-variant-numeric: tabular-nums`.
- Panel labels: 11px mono, uppercase, `0.08em` letter-spacing.
- No external fonts, ever. System stacks only.

## Logomark

Four jacks on a panel; one orange cable patched across the field. Works at 16px (favicon) and 200px.

```svg
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" fill="none" role="img" aria-label="jackfield logomark"><g stroke="currentColor" stroke-width="3.5"><circle cx="32" cy="20" r="6.5"/><circle cx="50" cy="20" r="6.5"/><circle cx="14" cy="44" r="6.5"/><circle cx="32" cy="44" r="6.5"/></g><path d="M14 20C14 38 50 26 50 44" stroke="#FF6A1A" stroke-width="4.5" stroke-linecap="round"/><circle cx="14" cy="20" r="7" fill="#FF6A1A"/><circle cx="14" cy="20" r="2.5" fill="#0B0E12"/><circle cx="50" cy="44" r="7" fill="#FF6A1A"/><circle cx="50" cy="44" r="2.5" fill="#0B0E12"/></svg>
```

Lockup: mark + lowercase mono wordmark, gap 0.5× mark width. On light backgrounds `currentColor`
goes `#0B0E12`; the orange never changes.

## Voice

Reads like the front panel of good test equipment: short declaratives, exact numbers, no adjective
you couldn't measure. Copy doubles as documentation because half the readers are agents. States
what a call costs, how long it took, and what to do next — never "seamless", never "unleash",
never an exclamation point. One line of dry infrastructural humor per screen, maximum.

Canonical microcopy:
- Empty state: `No signal. Point your agent at https://api.jackfield.dev/mcp and the field lights up.`
- Primary CTA: `Patch in`
- 402 body: `402 Payment Required. This jack meters per call: 0.0004 USDC via x402 on Solana. Pay the challenge header, retry, get your result. No account needed.`
- Success toast: `Patched. 132 tools on the field.`
