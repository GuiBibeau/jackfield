# jackfield as an MCP server in Claude Code

Two commands and you're patched in. Start the server (`cargo run` — it prints
a seeded `jf_sk_...` key in dev mode), then:

```bash
claude mcp add --transport http jackfield http://127.0.0.1:8402/mcp \
  --header "Authorization: Bearer jf_sk_YOUR_KEY_HERE"
```

Check the patch landed:

```bash
claude mcp list          # should show: jackfield (http) - connected
```

or run `/mcp` inside a Claude Code session to see the server and its tools.

## Scopes

| command | effect |
|---|---|
| `claude mcp add --transport http jackfield <url> --header "..."` | this project, just you (local scope, default) |
| `... --scope user` | all your projects |
| `... --scope project` | written to `.mcp.json`, shared with the repo |

## The same thing as JSON

Project scope lives in `.mcp.json` at the repo root — hand-write it if you
prefer files to flags:

```json
{
  "mcpServers": {
    "jackfield": {
      "type": "http",
      "url": "http://127.0.0.1:8402/mcp",
      "headers": {
        "Authorization": "Bearer jf_sk_YOUR_KEY_HERE"
      }
    }
  }
}
```

For a client that can't set headers, jackfield also accepts the key as a query
param: `"url": "http://127.0.0.1:8402/mcp?key=jf_sk_YOUR_KEY_HERE"` (and drop
the `headers` block).

## Try it

Ask Claude Code things that route through the field:

- *"use jackfield to get the current solana slot"* — `solana_get_slot`, 3 credits
- *"fetch https://example.com and summarize it"* — `web_fetch`, 5 credits
- *"generate a QR code for jackfield.dev"* — `qr_generate`, 5 credits

Tool descriptions include the price (`... (cost: N credits)`), so the model
knows what a call costs before it makes it. Every MCP call is metered and
logged like REST — check what your session spent:

```bash
curl -s http://127.0.0.1:8402/v1/usage?limit=10 \
  -H "Authorization: Bearer jf_sk_YOUR_KEY_HERE"
```

Pointing at a hosted gateway instead of localhost? Same commands, swap the URL
for `https://mcp.jackfield.dev`. Claude Desktop setup and the full protocol
surface: [../../docs/MCP.md](../../docs/MCP.md).
