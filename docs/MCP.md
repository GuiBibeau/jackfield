# MCP

jackfield speaks MCP (Model Context Protocol) at `POST /mcp` — streamable HTTP,
stateless, one JSON-RPC 2.0 message per POST, `application/json` responses.
Every catalog tool is exposed as an MCP tool with its full JSON Schema, so an
MCP client discovers all 120+ tools in one `tools/list`.

- Dev URL: `http://127.0.0.1:8402/mcp`
- Hosted: `https://mcp.jackfield.dev` (or `https://api.jackfield.dev/mcp`)

## Auth

Either works:

- Header: `Authorization: Bearer jf_sk_...`
- Query param: `?key=jf_sk_...` — for clients that cannot set headers

Without a key, `tools/list` still works (discovery is public); `tools/call`
returns an `isError` result telling the agent how to pay or top up.

## Claude Code

```bash
claude mcp add --transport http jackfield http://127.0.0.1:8402/mcp \
  --header "Authorization: Bearer jf_sk_..."
```

Scopes: add `--scope project` to write the config into the repo's `.mcp.json`
so teammates get it, or `--scope user` to make it available in all your
projects. Verify with `/mcp` inside Claude Code — it should show `jackfield`
connected with the tool list.

Equivalent `.mcp.json` (project scope), if you prefer to write it by hand:

```json
{
  "mcpServers": {
    "jackfield": {
      "type": "http",
      "url": "http://127.0.0.1:8402/mcp",
      "headers": { "Authorization": "Bearer jf_sk_..." }
    }
  }
}
```

Then ask: *"use jackfield to get the current solana slot, then uppercase the
result"*. Two patches, four credits.

## Claude Desktop

Claude Desktop launches stdio servers, so bridge to the HTTP endpoint with
`mcp-remote`. In `claude_desktop_config.json`
(Settings → Developer → Edit Config):

```json
{
  "mcpServers": {
    "jackfield": {
      "command": "npx",
      "args": ["-y", "mcp-remote", "http://127.0.0.1:8402/mcp?key=jf_sk_..."]
    }
  }
}
```

The `?key=` form avoids header-quoting issues in the bridge. Restart Claude
Desktop; the tools appear under the search-and-tools menu.

## Any other MCP client

Point a streamable-HTTP MCP client at the URL with the `Authorization` header
(or `?key=`). The endpoint implements:

| method | behavior |
|---|---|
| `initialize` | echoes `protocolVersion`, `capabilities: { "tools": {} }`, `serverInfo: { "name": "jackfield", "version": ... }`; returns an `Mcp-Session-Id` header |
| `notifications/initialized` | `202`, empty body |
| `ping` | `{}` |
| `tools/list` | every tool as `{ name, description, inputSchema }`; description = `title — description (cost: N credits)` so agents see prices |
| `tools/call` | `params: { name, arguments }` → runs the same invoke pipeline as REST (validation, rate limit, billing, audit) |
| anything else | JSON-RPC error `-32601` |

`GET /mcp` returns `405` — this endpoint is POST-only.

`tools/call` success:

```json
{
  "content": [ { "type": "text", "text": "{\n  \"text\": \"HELLO\"\n}" } ],
  "isError": false
}
```

Tool and billing failures come back as `isError: true` with a plain-text
message — including top-up instructions when the key is out of credits — so
the agent can recover without a human reading logs.

## Raw curl smoke test

```bash
# list tools
curl -s http://127.0.0.1:8402/mcp \
  -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}'

# call one
curl -s "http://127.0.0.1:8402/mcp?key=jf_sk_..." \
  -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"text_uppercase","arguments":{"text":"hello"}}}'
```

MCP calls are metered, logged, and rate-limited exactly like REST — usage shows
up in `GET /v1/usage` with `"source": "mcp"`.
