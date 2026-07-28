#!/usr/bin/env python3
"""jackfield example agent — stdlib only, no pip installs.

Discovers tools, invokes a few, hits a 402 paywall and pays it with the dev
facilitator token, then prints its own usage. This is the whole client an
agent needs: HTTP + JSON.

Run the server first (`cargo run`), then:

    python3 examples/agent.py

Environment (all optional):
    JF_URL          gateway base URL (default http://127.0.0.1:8402)
    JF_KEY          existing API key (default: create one — dev mode)
    DEV_PAY_TOKEN   dev pay token printed at server boot; enables the paid
                    402 retry. Without it the 402 challenge is shown and the
                    paid step is skipped.
"""

import base64
import json
import os
import sys
import urllib.error
import urllib.request

BASE = os.environ.get("JF_URL", "http://127.0.0.1:8402")


def request(method, path, body=None, headers=None):
    """Return (status, headers, parsed-json-or-None). Never raises on HTTP errors."""
    req = urllib.request.Request(BASE + path, method=method)
    req.add_header("Accept", "application/json")
    for k, v in (headers or {}).items():
        req.add_header(k, v)
    data = None
    if body is not None:
        data = json.dumps(body).encode()
        req.add_header("Content-Type", "application/json")
    try:
        with urllib.request.urlopen(req, data) as resp:
            return resp.status, resp.headers, json.loads(resp.read())
    except urllib.error.HTTPError as e:
        raw = e.read()
        try:
            parsed = json.loads(raw)
        except ValueError:
            parsed = {"raw": raw.decode(errors="replace")}
        return e.code, e.headers, parsed
    except urllib.error.URLError as e:
        sys.exit(f"cannot reach {BASE} ({e.reason}) — is the server running? try: cargo run")


def say(title):
    print(f"\n== {title}")


def main():
    # -- 1. health -------------------------------------------------------------
    status, _, health = request("GET", "/v1/health")
    say(f"health: {health['status']} — {health['tools']} tools on the field "
        f"(v{health['version']}, up {health['uptime_s']}s)")

    # -- 2. get a key ----------------------------------------------------------
    key = os.environ.get("JF_KEY", "")
    if not key:
        say("no JF_KEY set — creating one (dev mode) and topping up 1000 credits")
        status, _, resp = request("POST", "/v1/keys", {"label": "example agent (python)"})
        if status != 201:
            sys.exit(f"key creation failed ({status}): {resp}")
        key = resp["key"]
        print(f"   key: {resp['key_id']} (plaintext shown once — this is that once)")
        status, _, resp = request(
            "POST", "/v1/credits/topup", {"credits": 1000, "dev": True},
            headers={"Authorization": f"Bearer {key}"},
        )
        print(f"   topup: {resp.get('credited_micro', 0) / 1e6:.0f} credits "
              f"(receipt.network={resp.get('receipt', {}).get('network')})")
    auth = {"Authorization": f"Bearer {key}"}

    # -- 3. discover tools -----------------------------------------------------
    say("discover: GET /v1/tools?q=uppercase")
    _, _, found = request("GET", "/v1/tools?q=uppercase&limit=3")
    for t in found["tools"]:
        print(f"   {t['name']:<24} {t['price_credits']:>4g} cr  {t['description']}")

    _, _, cats = request("GET", "/v1/categories")
    say("categories: " + ", ".join(f"{c['name']}({c['count']})" for c in cats["categories"]))

    # -- 4. invoke a few tools ---------------------------------------------------
    for tool, args in [
        ("text_uppercase", {"text": "hello from python"}),
        ("solana_get_slot", {}),
    ]:
        say(f"invoke {tool} {json.dumps(args)}")
        status, hdrs, resp = request("POST", f"/v1/tools/{tool}/invoke", {"args": args}, auth)
        if status == 200 and resp.get("ok"):
            u = resp["usage"]
            print(f"   result: {json.dumps(resp['result'])[:120]}")
            print(f"   cost: {u['credits']} credits ({hdrs.get('X-Credits-Charged')} ucr), "
                  f"{u['latency_ms']} ms, request_id {u['request_id']}")
        else:
            err = resp.get("error", {})
            print(f"   {status} {err.get('code')}: {err.get('message')}")

    # -- 5. the 402 paywall ------------------------------------------------------
    say("anonymous invoke (no key) -> expect 402 with an x402 challenge")
    status, _, challenge = request(
        "POST", "/v1/tools/text_uppercase/invoke", {"args": {"text": "pay me"}}
    )
    print(f"   status: {status}")
    if status == 402:
        offer = challenge["accepts"][0]
        err = challenge.get("error", {})
        print(f"   challenge: {err.get('message', err) if isinstance(err, dict) else err}")
        print(f"   pay {offer['maxAmountRequired']} atomic units of USDC "
              f"on {offer['network']} to {offer['payTo']}")

        dev_token = os.environ.get("DEV_PAY_TOKEN", "")
        if dev_token:
            # Dev facilitator: payment is valid iff scheme == "exact" and
            # payload.devToken matches the token printed at server boot.
            payment = base64.b64encode(json.dumps({
                "x402Version": 1,
                "scheme": "exact",
                "network": offer["network"],
                "payload": {"devToken": dev_token},
            }).encode()).decode()
            say("retry with X-PAYMENT (dev facilitator) -> expect 200")
            status, hdrs, resp = request(
                "POST", "/v1/tools/text_uppercase/invoke",
                {"args": {"text": "pay me"}}, {"X-PAYMENT": payment},
            )
            print(f"   status: {status}, result: {json.dumps(resp.get('result'))}")
            receipt = hdrs.get("X-PAYMENT-RESPONSE")
            if receipt:
                print(f"   settle receipt: {base64.b64decode(receipt).decode(errors='replace')}")
        else:
            print("   (set DEV_PAY_TOKEN — printed at server boot — to pay and retry)")

    # -- 6. what did all that cost? ----------------------------------------------
    say("usage: GET /v1/usage")
    _, _, usage = request("GET", "/v1/usage?limit=5", headers=auth)
    s = usage["summary"]
    print(f"   {s['count']} calls, {s['ok_count']} ok, {s['error_count']} errors, "
          f"{s['credits_spent_micro'] / 1e6:g} credits, avg {s['avg_latency_ms']:.1f} ms")
    for inv in usage["invocations"]:
        print(f"   {inv['ts']}  {inv['tool']:<24} {inv['status']:<10} "
              f"{inv['credits_micro'] / 1e6:>6g} cr  {inv['latency_ms']} ms  [{inv['source']}]")

    _, _, me = request("GET", "/v1/keys/me", headers=auth)
    say(f"balance: {me['balance_credits']:g} credits "
        f"({me['totals']['invocations']} lifetime invocations)")


if __name__ == "__main__":
    main()
