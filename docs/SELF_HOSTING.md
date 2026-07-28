# Self-hosting

jackfield is one binary and one SQLite file. Hosting it is deliberately boring:
the whole production footprint is a process, a database file, and a reverse
proxy for TLS. Idle RSS target is under 30 MB; a $4 VPS is not a compromise,
it is the design point.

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
Environment=JF_DB_PATH=/var/lib/jackfield/jackfield.db
Environment=JF_DEV_MODE=0
Environment=JF_LOG_FORMAT=json
Environment=JF_ADMIN_TOKEN=change-me-to-a-long-random-string
# x402 (optional):
#Environment=JF_FACILITATOR_URL=https://your-facilitator.example
#Environment=JF_PAYTO=YourSolanaUsdcAddress
#Environment=JF_NETWORK=solana
Restart=on-failure
RestartSec=2

# Hardening — the process needs the DB dir and outbound network, nothing else.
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
compile time. SQLite lives at `/data/jackfield.db` (`JF_DB_PATH` preset in the
image); keep the `/data` volume or your ledger leaves with the container.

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

## Durability: Litestream

SQLite in WAL mode on one box is a single point of failure with excellent
latency. [Litestream](https://litestream.io) streams the WAL to object storage
for near-real-time off-site replication, no code changes:

```yaml
# /etc/litestream.yml
dbs:
  - path: /var/lib/jackfield/jackfield.db
    replicas:
      - url: s3://your-bucket/jackfield
```

Run the `litestream` service alongside jackfield. Restore with
`litestream restore -o jackfield.db s3://your-bucket/jackfield`.

## Backups

Even with replication, take periodic snapshots. Use SQLite's online backup —
never `cp` a live WAL database:

```bash
sqlite3 /var/lib/jackfield/jackfield.db \
  ".backup '/var/backups/jackfield-$(date +%F).db'"
```

Cron it daily; the file compresses well. To restore: stop the service, put the
backup at `JF_DB_PATH` (remove any stale `-wal`/`-shm` files), start.

## Upgrades

1. Build the new binary (or pull the new image).
2. Optional but smart: `jackfield --validate` against your catalog first.
3. Replace the binary, `systemctl restart jackfield`.

Database migrations run automatically at boot.

## Scaling up, eventually

One box goes far: the hot path is an in-process catalog lookup, a JSON Schema
check, and one or two SQLite statements. When a single writer becomes the
bottleneck, the documented path is moving the ledger to Postgres — the SQL is
the same. Until then, enjoy the part where your database is a file.
