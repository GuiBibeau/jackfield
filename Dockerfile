# jackfield — multi-stage build.
# Stage 1 compiles the binary; stage 2 ships it and nothing else.
# Portal assets and the catalog are embedded in the binary at compile time
# (include_dir), so the runtime image copies exactly one file.

FROM rust:1-slim AS builder
WORKDIR /build
RUN apt-get update \
 && apt-get install -y --no-install-recommends build-essential \
 && rm -rf /var/lib/apt/lists/*
# .dockerignore keeps the context to src/, catalog/, portal/, Cargo.*
COPY . .
RUN cargo build --release

FROM debian:stable-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --home /data --shell /usr/sbin/nologin jackfield \
 && mkdir -p /data \
 && chown jackfield:jackfield /data

COPY --from=builder /build/target/release/jackfield /usr/local/bin/jackfield

# SQLite database lives here; mount a volume to keep it.
VOLUME /data

ENV JF_DB_PATH=/data/jackfield.db \
    JF_LOG_FORMAT=json

# Dev mode defaults to on (seeded key + dev facilitator, printed to stdout).
# For production, run with -e JF_DEV_MODE=0 and set JF_ADMIN_TOKEN + JF_PAYTO.

USER jackfield
EXPOSE 8402
ENTRYPOINT ["/usr/local/bin/jackfield"]
