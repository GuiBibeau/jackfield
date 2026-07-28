#!/usr/bin/env python3
"""Validate jackfield catalog manifests against docs/design/CATALOG_SPEC.md.

Usage: validate_catalog.py [catalog_dir]

Checks every catalog/<category>.json (JSON array of tool manifests):
  - valid JSON, file is an array of objects
  - required manifest fields, name regex, global name uniqueness
  - category matches the filename
  - builtin handler is in the spec's registry whitelist (with config checks
    for op-fanout handlers)
  - executor config shape per kind (http: method + https url + User-Agent;
    builtin: handler)
  - params_schema structure: type object, additionalProperties false, every
    property described
  - price_credits / timeout_ms integer ranges
  - every example's args: all required props present, no unknown props,
    primitive types / enums / numeric bounds match the schema
  - template placeholders reference schema properties

Exits 0 and prints per-category counts when clean; otherwise prints every
violation and exits 1. Stdlib only.
"""

import json
import re
import sys
from pathlib import Path

NAME_RE = re.compile(r"^[a-z][a-z0-9_]{2,63}$")
PLACEHOLDER_RE = re.compile(r"\{([a-z][a-z0-9_]*)(\?[^{}]*)?\}")

REQUIRED_FIELDS = (
    "name", "title", "description", "category", "tags",
    "price_credits", "timeout_ms", "params_schema", "examples", "executor",
)

PRICE_MIN, PRICE_MAX = 1, 100
TIMEOUT_MIN, TIMEOUT_MAX = 1000, 30000
HTTP_METHODS = {"GET", "POST", "PUT", "PATCH", "DELETE", "HEAD"}
REQUIRED_USER_AGENT = "jackfield/0.1 (tool-gateway)"

# Builtin handler registry, copied from CATALOG_SPEC.md. Maps handler name to
# {config_key: allowed_values | None} for required config keys (None = any
# non-empty string). Handlers mapping to an empty dict take no required config.
BUILTIN_HANDLERS = {
    # text
    "text_transform": {"op": {"upper", "lower", "title", "snake", "camel",
                              "kebab", "reverse", "slugify", "trim", "squeeze"}},
    "text_stats": {},
    "text_split": {},
    "template_render": {},
    "regex_op": {"op": {"test", "extract", "replace", "split"}},
    "lorem_ipsum": {},
    "diff_text": {},
    # encoding
    "encode": {"op": {"base64_encode", "base64_decode", "base64url_encode",
                      "base64url_decode", "hex_encode", "hex_decode",
                      "url_encode", "url_decode", "html_escape",
                      "html_unescape", "rot13"}},
    "base58_encode": {},
    "base58_decode": {},
    "jwt_decode": {},
    # crypto
    "hash": {"algo": {"sha256", "sha512", "sha1", "md5", "crc32"}},
    "hmac_sign": {"algo": {"sha256", "sha512"}},
    "ed25519_keygen": {},
    "ed25519_sign": {},
    "ed25519_verify": {},
    "password_strength": {},
    # json_data
    "json_query": {},
    "json_format": {"style": {"pretty", "minify"}},
    "json_merge": {},
    "json_diff": {},
    "json_flatten": {},
    "json_schema_validate": {},
    "json_keys": {},
    "json_to_csv": {},
    "csv_to_json": {},
    "yaml_to_json": {},
    "json_to_yaml": {},
    # math
    "math_eval": {},
    "math_stats": {},
    "base_convert": {},
    "number_format": {},
    "percentage": {},
    # units
    "unit_convert": {"category": {"length", "mass", "temperature", "data",
                                  "duration", "speed", "area", "volume"}},
    # time
    "time_now": {},
    "time_convert_tz": {},
    "time_parse": {},
    "time_format": {},
    "time_diff": {},
    "time_add": {},
    "unix_convert": {"op": {"to_iso", "from_iso"}},
    "week_info": {},
    "cron_explain": {},
    # random
    "random_number": {},
    "random_string": {},
    "random_password": {},
    "random_choice": {},
    "random_bytes": {},
    "dice_roll": {},
    "random_shuffle": {},
    # identifiers
    "uuid_generate": {"version": {"v4", "v7"}},
    "nanoid_generate": {},
    "slug_id": {},
    # web
    "web_fetch": {},
    "http_check": {},
    "url_parse": {},
    "url_build": {},
    "html_to_text": {},
    "html_extract_links": {},
    "robots_check": {},
    # network
    "dns_lookup": {},
    "ip_calc": {},
    "ip_validate": {},
    "mime_lookup": {},
    # geo
    "geo_distance": {},
    "coord_validate": {},
    # dev
    "color_convert": {},
    "semver_compare": {},
    "semver_satisfies": {},
    "luhn_check": {},
    "iban_validate": {},
    "qr_generate": {},
    "markdown_to_html": {},
    "markdown_strip": {},
    # solana
    "solana_rpc": None,  # special-cased: config needs method + params
    "solana_address_validate": {},
    "solana_lamports_convert": {},
}


def type_matches(value, t):
    if t == "string":
        return isinstance(value, str)
    if t == "integer":
        return isinstance(value, int) and not isinstance(value, bool)
    if t == "number":
        return isinstance(value, (int, float)) and not isinstance(value, bool)
    if t == "boolean":
        return isinstance(value, bool)
    if t == "array":
        return isinstance(value, list)
    if t == "object":
        return isinstance(value, dict)
    if t == "null":
        return value is None
    return True  # unknown type keyword: don't fail the example


def check_example_value(value, pschema):
    """Return list of problems for one example arg against its property schema."""
    problems = []
    t = pschema.get("type")
    if t is not None:
        types = t if isinstance(t, list) else [t]
        if not any(type_matches(value, tt) for tt in types):
            problems.append(f"type is {json.dumps(t)} but example value is "
                            f"{type(value).__name__}")
    if "enum" in pschema and value not in pschema["enum"]:
        problems.append(f"value {json.dumps(value)} not in enum {pschema['enum']}")
    if isinstance(value, (int, float)) and not isinstance(value, bool):
        if "minimum" in pschema and value < pschema["minimum"]:
            problems.append(f"value {value} < minimum {pschema['minimum']}")
        if "maximum" in pschema and value > pschema["maximum"]:
            problems.append(f"value {value} > maximum {pschema['maximum']}")
        if "exclusiveMinimum" in pschema and value <= pschema["exclusiveMinimum"]:
            problems.append(f"value {value} <= exclusiveMinimum "
                            f"{pschema['exclusiveMinimum']}")
    if isinstance(value, str):
        if "maxLength" in pschema and len(value) > pschema["maxLength"]:
            problems.append(f"string longer than maxLength {pschema['maxLength']}")
        if "minLength" in pschema and len(value) < pschema["minLength"]:
            problems.append(f"string shorter than minLength {pschema['minLength']}")
    if isinstance(value, list):
        if "maxItems" in pschema and len(value) > pschema["maxItems"]:
            problems.append(f"array longer than maxItems {pschema['maxItems']}")
        if "minItems" in pschema and len(value) < pschema["minItems"]:
            problems.append(f"array shorter than minItems {pschema['minItems']}")
    return problems


def iter_template_strings(value):
    """Yield every string inside a JSON-ish structure (dict/list/str)."""
    if isinstance(value, str):
        yield value
    elif isinstance(value, dict):
        for v in value.values():
            yield from iter_template_strings(v)
    elif isinstance(value, list):
        for v in value:
            yield from iter_template_strings(v)


def check_placeholders(strings, properties, required, where, err):
    """Placeholders without a default must reference schema properties.

    `required_only` semantics: for URL paths a missing optional arg renders as
    an empty string, so default-less URL placeholders must be required.
    """
    for s in strings:
        for m in PLACEHOLDER_RE.finditer(s):
            name, default = m.group(1), m.group(2)
            has_default = default is not None and len(default) > 1  # "?x" vs "?"
            if has_default:
                continue  # defaulted placeholders may reference non-arg names
            if name not in properties:
                err(f"{where}: placeholder {{{name}}} has no default and no "
                    f"matching property in params_schema")


def validate_params_schema(ps, err):
    if not isinstance(ps, dict):
        err("params_schema must be an object")
        return {}, []
    if ps.get("type") != "object":
        err("params_schema.type must be \"object\"")
    if ps.get("additionalProperties") is not False:
        err("params_schema.additionalProperties must be false")
    props = ps.get("properties")
    if not isinstance(props, dict):
        err("params_schema.properties must be an object (may be empty)")
        props = {}
    for pname, pdef in props.items():
        if not isinstance(pdef, dict):
            err(f"params_schema property '{pname}' must be an object")
            continue
        desc = pdef.get("description")
        if not isinstance(desc, str) or not desc.strip():
            err(f"params_schema property '{pname}' is missing a non-empty description")
    required = ps.get("required", [])
    if not isinstance(required, list) or not all(isinstance(r, str) for r in required):
        err("params_schema.required must be an array of strings")
        required = []
    for r in required:
        if r not in props:
            err(f"params_schema.required lists unknown property '{r}'")
    return props, required


def validate_examples(examples, props, required, err):
    if not isinstance(examples, list) or not (1 <= len(examples) <= 2):
        err("examples must be an array of 1-2 entries")
        return
    for i, ex in enumerate(examples):
        where = f"examples[{i}]"
        if not isinstance(ex, dict) or set(ex.keys()) != {"args"}:
            err(f"{where} must be an object with exactly one key: args")
            continue
        args = ex["args"]
        if not isinstance(args, dict):
            err(f"{where}.args must be an object")
            continue
        for r in required:
            if r not in args:
                err(f"{where}.args is missing required property '{r}'")
        for k, v in args.items():
            if k not in props:
                err(f"{where}.args has unknown property '{k}' "
                    f"(additionalProperties is false)")
                continue
            for problem in check_example_value(v, props[k]):
                err(f"{where}.args.{k}: {problem}")


def validate_executor(m, props, required, err):
    ex = m.get("executor")
    if not isinstance(ex, dict):
        err("executor must be an object")
        return
    kind = ex.get("kind")
    if kind == "builtin":
        handler = ex.get("handler")
        if not isinstance(handler, str) or not handler:
            err("builtin executor must set a handler")
            return
        if handler not in BUILTIN_HANDLERS:
            err(f"handler '{handler}' is not in the CATALOG_SPEC registry")
            return
        config = ex.get("config")
        if handler == "solana_rpc":
            if not isinstance(config, dict):
                err("solana_rpc executor requires a config object")
                return
            method = config.get("method")
            if not isinstance(method, str) or not method:
                err("solana_rpc config.method must be a non-empty string")
            params = config.get("params")
            if not isinstance(params, list):
                err("solana_rpc config.params must be an array")
            else:
                check_placeholders(iter_template_strings(params), props,
                                   required, "solana_rpc config.params", err)
            for k in config:
                if k not in ("method", "params"):
                    err(f"solana_rpc config has unknown key '{k}'")
            return
        spec = BUILTIN_HANDLERS[handler]
        for key, allowed in spec.items():
            if not isinstance(config, dict) or key not in config:
                err(f"handler '{handler}' requires config.{key}")
                continue
            val = config[key]
            if allowed is None:
                if not isinstance(val, str) or not val:
                    err(f"config.{key} must be a non-empty string")
            elif val not in allowed:
                err(f"config.{key} '{val}' not in allowed values "
                    f"{sorted(allowed)}")
        if isinstance(config, dict):
            for k in config:
                if k not in spec:
                    err(f"handler '{handler}' config has unknown key '{k}'")
    elif kind == "http":
        if "handler" in ex:
            err("http executor must not set a handler")
        config = ex.get("config")
        if not isinstance(config, dict):
            err("http executor requires a config object")
            return
        method = config.get("method")
        if method not in HTTP_METHODS:
            err(f"http config.method must be one of {sorted(HTTP_METHODS)}")
        url = config.get("url")
        if not isinstance(url, str) or not url.startswith("https://"):
            err("http config.url must be a string starting with https://")
        else:
            url_placeholders = []
            for m_ in PLACEHOLDER_RE.finditer(url):
                name, default = m_.group(1), m_.group(2)
                has_default = default is not None and len(default) > 1
                if not has_default:
                    url_placeholders.append(name)
            for name in url_placeholders:
                if name not in props:
                    err(f"url placeholder {{{name}}} has no matching "
                        f"params_schema property")
                elif name not in required:
                    err(f"url placeholder {{{name}}} has no default, so "
                        f"'{name}' must be required (absent args render as "
                        f"empty string in URLs)")
        headers = config.get("headers")
        if not isinstance(headers, dict) or headers.get("User-Agent") != REQUIRED_USER_AGENT:
            err(f"http config.headers must set User-Agent "
                f"\"{REQUIRED_USER_AGENT}\"")
        if isinstance(headers, dict):
            for hk, hv in headers.items():
                if not isinstance(hv, str):
                    err(f"http header '{hk}' must be a string")
        query = config.get("query")
        if query is not None:
            if not isinstance(query, dict):
                err("http config.query must be an object of string values")
            else:
                for qk, qv in query.items():
                    if not isinstance(qv, str):
                        err(f"http query '{qk}' must be a string template")
                check_placeholders(query.values(), props, required,
                                   "http config.query", err)
        body = config.get("body")
        if body is not None:
            check_placeholders(iter_template_strings(body), props, required,
                               "http config.body", err)
        resp = config.get("response")
        if resp is not None:
            if not isinstance(resp, dict):
                err("http config.response must be an object")
            else:
                pick = resp.get("pick")
                if pick is not None and (not isinstance(pick, str)
                                         or not pick.startswith("/")):
                    err("http response.pick must be an RFC6901 pointer "
                        "starting with '/'")
                mb = resp.get("max_bytes")
                if mb is not None and (not isinstance(mb, int)
                                       or isinstance(mb, bool)
                                       or not (1 <= mb <= 524288)):
                    err("http response.max_bytes must be an integer in "
                        "1..524288 (512 KiB hard cap)")
                for k in resp:
                    if k not in ("pick", "max_bytes"):
                        err(f"http response has unknown key '{k}'")
    else:
        err(f"executor.kind must be \"builtin\" or \"http\", got {kind!r}")


def validate_manifest(m, category, errors, seen_names):
    ident = m.get("name") if isinstance(m, dict) else None

    def err(msg):
        errors.append(f"[{category}/{ident or '?'}] {msg}")

    if not isinstance(m, dict):
        err("manifest must be a JSON object")
        return

    for f in REQUIRED_FIELDS:
        if f not in m:
            err(f"missing required field '{f}'")
    for f in m:
        if f not in REQUIRED_FIELDS:
            err(f"unknown field '{f}'")

    name = m.get("name")
    if not isinstance(name, str) or not NAME_RE.match(name):
        err(f"name {name!r} does not match ^[a-z][a-z0-9_]{{2,63}}$")
    elif name in seen_names:
        err(f"duplicate tool name '{name}' (first seen in {seen_names[name]})")
    else:
        seen_names[name] = category

    for f in ("title", "description"):
        v = m.get(f)
        if not isinstance(v, str) or not v.strip():
            err(f"{f} must be a non-empty string")

    if m.get("category") != category:
        err(f"category {m.get('category')!r} does not match filename "
            f"'{category}.json'")

    tags = m.get("tags")
    if (not isinstance(tags, list) or not tags
            or not all(isinstance(t, str) and t for t in tags)):
        err("tags must be a non-empty array of non-empty strings")

    price = m.get("price_credits")
    if not isinstance(price, int) or isinstance(price, bool) \
            or not (PRICE_MIN <= price <= PRICE_MAX):
        err(f"price_credits must be an integer in {PRICE_MIN}..{PRICE_MAX}")

    timeout = m.get("timeout_ms")
    if not isinstance(timeout, int) or isinstance(timeout, bool) \
            or not (TIMEOUT_MIN <= timeout <= TIMEOUT_MAX):
        err(f"timeout_ms must be an integer in {TIMEOUT_MIN}..{TIMEOUT_MAX}")

    props, required = validate_params_schema(m.get("params_schema"), err)
    validate_examples(m.get("examples"), props, required, err)
    validate_executor(m, props, required, err)


def main():
    if len(sys.argv) > 2:
        print(__doc__)
        return 2
    if len(sys.argv) == 2:
        catalog_dir = Path(sys.argv[1])
    else:
        catalog_dir = Path(__file__).resolve().parent.parent / "catalog"
    if not catalog_dir.is_dir():
        print(f"error: catalog directory not found: {catalog_dir}")
        return 1

    files = sorted(catalog_dir.glob("*.json"))
    if not files:
        print(f"error: no *.json files in {catalog_dir}")
        return 1

    errors = []
    seen_names = {}
    counts = {}
    for path in files:
        category = path.stem
        try:
            data = json.loads(path.read_text())
        except (json.JSONDecodeError, UnicodeDecodeError) as e:
            errors.append(f"[{category}] invalid JSON: {e}")
            continue
        if not isinstance(data, list):
            errors.append(f"[{category}] file must be a JSON array of manifests")
            continue
        counts[category] = len(data)
        for m in data:
            validate_manifest(m, category, errors, seen_names)

    total = sum(counts.values())
    for category in sorted(counts):
        print(f"{category:15s} {counts[category]:4d}")
    print(f"{'total':15s} {total:4d}")

    if total < 120:
        errors.append(f"[catalog] only {total} tools; spec requires >= 120")

    if errors:
        print(f"\n{len(errors)} violation(s):")
        for e in errors:
            print(f"  - {e}")
        return 1
    print("\ncatalog OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())
