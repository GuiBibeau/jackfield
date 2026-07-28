# Self-hosting

jackfield is one stateless binary in front of one PostgreSQL database. Hosting
it is deliberately boring: the production footprint is a process, a Postgres
(managed free tier or a container on the same box), and a reverse proxy for
TLS. Idle RSS target is under 30 MB; a $4 VPS is not a compromise, it is the
design point — and because all state lives in Postgres, N replicas behind a
load balancer need nothing extra.

## Production checklist

- `JF_DEV_MODE=0` — disables the seeded key, open key creation, and the dev facilitator.
- `JF_ADMIN_TOKEN=<long random string>` — otherwise a fresh one is generated
  and printed at every boot.
- `JF_PAYTO=<your Solana address>` and `JF_FACILITATOR_URL=<facilitator>` if
  you take x402 payments (see [X402.md](X402.md)).
- `JF_LOG_FORMAT=json` — structured logs for your collector.
- Leave `JF_ALLOW_PRIVATE=0`. It exists for local dev; in production it turns
  the SSRF guard off for private ranges.
- Put TLS in front. x402 challenges advertise your public `resource` URL, and
  API keys travel in headers.

## Bare metal / VPS with systemd

Build and install:

```bash
cargo build --release
sudo install -m 0755 target/release/jackfield /usr/local/bin/jackfield
sudo useradd --system --home /var/lib/jackfield --shell /usr/sbin/nologin jackfield
sudo mkdir -p /var/lib/jackfield
sudo chown jackfield:jackfield /var/lib/jackfield
```

`/etc/systemd/system/jackfield.service`:

```ini
[Unit]
Description=jackfield tool gateway
After=network-online.target
Wants=network-online.target

[Service]
User=jackfield
Group=jackfield
ExecStart=/usr/local/bin/jackfield
Environment=JF_PORT=8402
Environment=JF_DATABASE_URL=postgres://jackfield:CHANGE_ME@127.0.0.1:5432/jackfield
Environment=JF_DEV_MODE=0
Environment=JF_LOG_FORMAT=json
Environment=JF_ADMIN_TOKEN=change-me-to-a-long-random-string
# x402 (optional):
#Environment=JF_FACILITATOR_URL=https://your-facilitator.example
#Environment=JF_PAYTO=YourSolanaUsdcAddress
#Environment=JF_NETWORK=solana
Restart=on-failure
RestartSec=2

# Hardening — the process needs outbound network only; state is in Postgres.
NoNewPrivileges=true
ProtectSystem=strict
ProtectHome=true
ReadWritePaths=/var/lib/jackfield
PrivateTmp=true
ProtectKernelTunables=true
ProtectControlGroups=true
RestrictSUIDSGID=true
MemoryMax=256M

[Install]
WantedBy=multi-user.target
```

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now jackfield
curl -s http://127.0.0.1:8402/v1/health
```

The server shuts down gracefully on SIGINT/SIGTERM, so `systemctl restart` and
deploys are clean.

## Docker

```bash
make docker-build
docker run -d --name jackfield \
  -p 8402:8402 \
  -v jackfield-data:/data \
  -e JF_DEV_MODE=0 \
  -e JF_ADMIN_TOKEN=change-me-to-a-long-random-string \
  jackfield:latest
```

The image is multi-stage: `rust:1-slim` builds, `debian:stable-slim` runs, and
only the binary is copied — portal assets and the catalog are embedded at
compile time. The container is stateless: point `JF_DATABASE_URL` at your
Postgres. The repo ships a `docker-compose.yml` that runs the gateway plus a
healthchecked `postgres:16-alpine` on a named volume — `docker compose up` is
the whole stack, and the gateway retries its DB connection at boot so start
order does not matter.

## Reverse proxy + TLS

Bind jackfield to localhost and terminate TLS in front.

Caddy (automatic certificates):

```
api.example.com {
    reverse_proxy 127.0.0.1:8402
}
```

nginx:

```nginx
server {
    listen 443 ssl;
    server_name api.example.com;
    ssl_certificate     /etc/letsencrypt/live/api.example.com/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/api.example.com/privkey.pem;

    location / {
        proxy_pass http://127.0.0.1:8402;
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
    }
}
```

Notes:

- One vhost covers everything: REST (`/v1/*`), MCP (`/mcp`), portal (`/`),
  `/metrics`, `/openapi.json`.
- `/metrics` carries no secrets, but most operators still restrict it to the
  scrape network at the proxy.
- Invoke bodies cap at 64 KiB server-side; the default proxy body limits are fine.

## Durability and backups

The ledger is money — treat the database accordingly.

- **Managed Postgres** (Neon, Supabase, RDS): point-in-time recovery is their
  problem; you set `JF_DATABASE_URL` and move on. Free tiers comfortably cover
  a prototype's write volume (two small rows per invocation).
- **Your own Postgres:** cron a nightly `pg_dump`:

```bash
pg_dump "$JF_DATABASE_URL" | gzip > /var/backups/jackfield-$(date +%F).sql.gz
```

  For continuous archiving, run [WAL-G](https://github.com/wal-g/wal-g) or
  `wal-e` against object storage. Restore into a fresh database and point
  `JF_DATABASE_URL` at it.

## Upgrades

1. Build the new binary (or pull the new image).
2. Optional but smart: `jackfield --validate` against your catalog first.
3. Replace the binary, `systemctl restart jackfield`.

Database migrations run automatically at boot.

## Scaling up, eventually

One gateway goes far: the hot path is an in-process catalog lookup, a JSON
Schema check, and one or two short Postgres statements over a warm pool. When
one instance stops being enough, run more — the gateway holds no state, and
the atomic charge (single conditional UPDATE + ledger insert per transaction)
stays correct at any replica count. Postgres becomes the scaling knob, which
is a well-worn path: connection pooling first, bigger instance second,
read replicas for the usage dashboards third.
