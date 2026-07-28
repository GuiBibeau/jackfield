# jackfield-runner — minimal code execution sandbox for jackfield.
# Accepts code via HTTP, runs it in a subprocess with a hard timeout.
# Supports python3, node, bash. Designed for Fly.io shared-cpu.

FROM python:3.12-slim

RUN apt-get update \
 && apt-get install -y --no-install-recommends nodejs \
 && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY server.py .

# Create unprivileged user for code execution
RUN useradd --system --shell /usr/sbin/nologin runner

ENV PORT=2000
EXPOSE 2000

CMD ["python3", "/app/server.py"]
