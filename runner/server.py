#!/usr/bin/env python3
"""jackfield-runner — minimal code execution sandbox server.

POST /api/v2/execute  (Piston-compatible subset)
  { "language": "python", "files": [{"name": "main.py", "content": "..."}], "stdin": "...", "run_timeout": 10000 }
  -> { "run": { "stdout": "...", "stderr": "...", "code": 0, "signal": null, "output": "..." }, "language": "python", "version": "..." }

Supports: python, javascript (node), bash.
Isolation: subprocess runs as unprivileged user, hard timeout, output capped at 128KB.
"""

import json, os, subprocess, tempfile, shutil, sys

PORT = int(os.environ.get("PORT", 2000))
MAX_OUTPUT = 128 * 1024
DEFAULT_TIMEOUT = 10  # seconds

LANGUAGES = {
    "python":      {"extension": ".py",  "command": ["python3"],       "version": "3.12"},
    "python3":     {"extension": ".py",  "command": ["python3"],       "version": "3.12"},
    "javascript":  {"extension": ".js",  "command": ["node"],           "version": "18"},
    "javascript":  {"extension": ".js",  "command": ["node"],           "version": "18"},
    "js":          {"extension": ".js",  "command": ["node"],           "version": "18"},
    "node":        {"extension": ".js",  "command": ["node"],           "version": "18"},
    "bash":        {"extension": ".sh",  "command": ["bash"],           "version": "5.2"},
    "sh":          {"extension": ".sh",  "command": ["bash"],           "version": "5.2"},
}

from http.server import HTTPServer, BaseHTTPRequestHandler


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/api/v2/runtimes":
            runtimes = [
                {"language": lang, "version": info["version"], "aliases": []}
                for lang, info in LANGUAGES.items()
            ]
            self._json(200, runtimes)
        elif self.path == "/health":
            self._json(200, {"status": "ok"})
        else:
            self._json(404, {"message": "not found"})

    def do_POST(self):
        if self.path != "/api/v2/execute":
            self._json(404, {"message": "not found"})
            return

        try:
            length = int(self.headers.get("Content-Length", 0))
            body = json.loads(self.rfile.read(length))
        except Exception as e:
            self._json(400, {"message": f"invalid JSON: {e}"})
            return

        language = body.get("language", "")
        lang_info = LANGUAGES.get(language)
        if not lang_info:
            self._json(400, {"message": f"unsupported language: {language}"})
            return

        files = body.get("files", [])
        if not files:
            self._json(400, {"message": "no files provided"})
            return

        code = files[0].get("content", "")
        stdin_data = body.get("stdin", "")
        timeout = body.get("run_timeout", DEFAULT_TIMEOUT * 1000) / 1000.0
        timeout = min(timeout, 15)

        # Write code to a temp file
        tmpdir = tempfile.mkdtemp(prefix="run_")
        try:
            # Set permissions so the runner user can access the directory
            os.chmod(tmpdir, 0o777)
            ext = lang_info["extension"]
            script_path = os.path.join(tmpdir, f"main{ext}")
            with open(script_path, "w") as f:
                f.write(code)
            os.chmod(script_path, 0o666)

            cmd = lang_info["command"] + [script_path]
            result = subprocess.run(
                cmd,
                capture_output=True,
                text=True,
                timeout=timeout,
                input=stdin_data,
                user="runner",
                env={"HOME": tmpdir, "PATH": "/usr/local/bin:/usr/bin:/bin"},
                cwd=tmpdir,
            )

            stdout = result.stdout[:MAX_OUTPUT]
            stderr = result.stderr[:MAX_OUTPUT]
            output = stdout + ("\n" + stderr if stderr.strip() else "")
            if len(result.stdout) + len(result.stderr) > MAX_OUTPUT:
                output += "\n... output truncated"

            self._json(200, {
                "language": language,
                "version": lang_info["version"],
                "run": {
                    "stdout": stdout,
                    "stderr": stderr,
                    "code": result.returncode,
                    "signal": None,
                    "output": output.strip(),
                },
            })
        except subprocess.TimeoutExpired:
            self._json(200, {
                "language": language,
                "version": lang_info["version"],
                "run": {
                    "stdout": "",
                    "stderr": f"execution timed out after {timeout}s",
                    "code": None,
                    "signal": "SIGKILL",
                    "output": f"Error: execution timed out after {timeout}s",
                },
            })
        except Exception as e:
            self._json(500, {"message": f"execution error: {e}"})
        finally:
            shutil.rmtree(tmpdir, ignore_errors=True)

    def _json(self, status, data):
        body = json.dumps(data).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, format, *args):
        sys.stderr.write(f"{self.address_string()} - {format % args}\n")


if __name__ == "__main__":
    server = HTTPServer(("0.0.0.0", PORT), Handler)
    print(f"jackfield-runner listening on :{PORT}")
    print(f"languages: {', '.join(LANGUAGES.keys())}")
    server.serve_forever()
