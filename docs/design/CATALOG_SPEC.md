# jackfield — Catalog Spec

> Contract between the **backend** (implements executors + handlers) and the **catalog** (JSON
> manifests). A manifest may ONLY reference handlers listed here, with the exact config/params
> shown. Backend validates every manifest at boot; unknown handler/invalid config = manifest rejected.

## Files

`catalog/<category>.json` — each file is a JSON **array** of manifests. Tool names are globally
unique, `snake_case`, `^[a-z][a-z0-9_]{2,63}$` (MCP-safe). Convention: `<domain>_<verb/noun>`
(e.g. `text_uppercase`, `solana_get_balance`).

## Manifest shape

```json
{
  "name": "text_uppercase",
  "title": "Uppercase text",
  "description": "Convert text to UPPERCASE. One clear sentence, agent-facing.",
  "category": "text",
  "tags": ["text", "transform"],
  "price_credits": 1,
  "timeout_ms": 5000,
  "params_schema": { "type": "object", "properties": { "text": { "type": "string", "description": "Input text" } }, "required": ["text"], "additionalProperties": false },
  "examples": [ { "args": { "text": "hello" } } ],
  "executor": { "kind": "builtin", "handler": "text_transform", "config": { "op": "upper" } }
}
```

- `params_schema`: valid JSON Schema (draft 2020-12 subset), always `type: object`,
  always `additionalProperties: false`, every property has a `description`. Use `enum` where finite.
- `price_credits`: integer ≥ 1. Guidance: builtin 1, solana_rpc 3, http 5, web_fetch/qr 5, heavy 10.
- `timeout_ms`: builtin 5000, http/solana 10000, web_fetch 15000.
- `examples`: 1–2 entries with args that ACTUALLY validate against the schema and (for builtins) run.

## HTTP executor (`kind: "http"`)

```json
"executor": { "kind": "http", "config": {
  "method": "GET",
  "url": "https://api.open-meteo.com/v1/forecast?latitude={latitude}&longitude={longitude}&current_weather=true",
  "headers": { "User-Agent": "jackfield/0.1 (tool-gateway)" },
  "query": { "days": "{days?}" },
  "body": null,
  "response": { "pick": "/current_weather", "max_bytes": 65536 }
}}
```

Template rules (backend implements exactly this):
- `{param}` in `url`, `headers` values, `query` values, and string values inside `body` is replaced
  by the arg value. Values are URL-encoded in `url`/`query`, raw elsewhere. Non-string args render
  via JSON (numbers/bools as-is).
- `{param?}` optional: if the arg is absent, a `query` entry is DROPPED entirely; in `url` it renders
  as empty string (avoid; prefer `query` for optionals). `{param?default}` renders the default.
- `body`: JSON template. A string that is EXACTLY `"{param}"` is replaced by the arg's JSON value
  (preserving type); strings containing placeholders get string substitution.
- `response.pick`: optional RFC6901 JSON pointer applied when the upstream response is JSON.
  Non-JSON upstream → result `{ "content_type": "...", "text": "<body truncated to max_bytes>" }`.
- Upstream non-2xx → `upstream_error` with `details.upstream_status` and truncated body snippet.
- SSRF guard + 512 KiB hard cap always apply (see ARCHITECTURE.md).

## Builtin handler registry (`kind: "builtin"`)

Handler → params (arg names the schema must use) → config. "op-fanout" = one handler powering many
tools via `config.op`.

### text
- `text_transform` — params `{text}`; config `op` ∈ `upper|lower|title|snake|camel|kebab|reverse|slugify|trim|squeeze` → result `{ "text": "..." }`
- `text_stats` — `{text}` → `{chars, chars_no_ws, words, lines, sentences, bytes, avg_word_len}`
- `text_split` — `{text, delimiter, limit?}` → `{parts: [..], count}`
- `template_render` — `{template, variables: object}` (replace `{{key}}`) → `{text}`
- `regex_op` — `{pattern, text, replacement?}`; config `op` ∈ `test|extract|replace|split`.
  `test`→`{matched: bool, first_match: str|null}`; `extract`→`{matches: [{match, start, groups:[..]}]}` (cap 500);
  `replace` (requires replacement) → `{text, replacements}`; `split`→`{parts}`. Invalid pattern → execution_error. Pattern length cap 500.
- `lorem_ipsum` — `{words?: int<=1000 (default 50)}` → `{text}`
- `diff_text` — `{old, new}` → `{diff: "<unified diff>", changed: bool}` (similar crate)

### encoding
- `encode` — `{input}`; config `op` ∈ `base64_encode|base64_decode|base64url_encode|base64url_decode|hex_encode|hex_decode|url_encode|url_decode|html_escape|html_unescape|rot13` → `{output}`. Decode errors → execution_error with clear message.
- `base58_encode` — `{input, input_encoding?: "utf8"|"hex" (default utf8)}` → `{output}`
- `base58_decode` — `{input, output_encoding?: "utf8"|"hex" (default hex)}` → `{output}`
- `jwt_decode` — `{token}` → `{header: {}, payload: {}, signature_b64: "..", note: "signature NOT verified"}`

### crypto (hash/sign)
- `hash` — `{input, output?: "hex"|"base64" (default hex)}`; config `algo` ∈ `sha256|sha512|sha1|md5|crc32` → `{digest, algo}`
- `hmac_sign` — `{message, key, output?}`; config `algo` ∈ `sha256|sha512` → `{signature, algo}`
- `ed25519_keygen` — `{}` → `{public_key_base58, secret_key_base58 (64-byte keypair), warning}`
- `ed25519_sign` — `{message, secret_key_base58}` → `{signature_base58}`
- `ed25519_verify` — `{message, signature_base58, public_key_base58}` → `{valid: bool}`
- `password_strength` — `{password}` → `{entropy_bits, score_0_4, crack_time_desc, suggestions:[..]}` (never logged: handler marked no-audit-args)

### json_data
- `json_query` — `{json: string|object, pointer}` (RFC6901) → `{value}`
- `json_format` — `{json}`; config `style` ∈ `pretty|minify` → `{json: "..."}`
- `json_merge` — `{base, patch}` (RFC7386 merge-patch) → `{result}`
- `json_diff` — `{left, right}` → `{equal: bool, diffs: [{path, left, right}] (cap 200)}`
- `json_flatten` — `{json, delimiter? (default ".")}` → `{flat: {..}}`
- `json_schema_validate` — `{json, schema}` → `{valid, errors: [{path, message}]}`
- `json_keys` — `{json, pointer?}` → `{keys: [..], type}`
- `json_to_csv` — `{json: array-of-objects, delimiter?}` → `{csv, rows}`
- `csv_to_json` — `{csv, delimiter?, headers?: bool (default true)}` → `{rows: [..], count}` (cap 10k rows)
- `yaml_to_json` — `{yaml}` → `{json}` ; `json_to_yaml` — `{json}` → `{yaml}`

### math
- `math_eval` — `{expression, variables?: object<string,number>}` → `{result: f64, expression}`.
  Safe evaluator (shunting-yard): + - * / % ^, parens, unary minus, funcs sin cos tan asin acos atan
  sqrt cbrt ln log2 log10 abs floor ceil round exp min(a,b) max(a,b) pow(a,b), consts pi e. Expr cap 500 chars. Div-by-zero → inf per IEEE; parse error → invalid message.
- `math_stats` — `{numbers: [f64] (1..=10000)}` → `{count, sum, mean, median, mode: f64|null, min, max, std_dev, p50, p90, p99}`
- `base_convert` — `{value: string, from_base: 2..=36, to_base: 2..=36}` → `{result}`
- `number_format` — `{value: f64, decimals? (default 2), thousands_sep? (default ",")}` → `{formatted}`
- `percentage` — `{mode: "of"|"change"|"what_percent", a, b}` → `{result, explanation}`

### units (op-fanout via config.category)
- `unit_convert` — `{value: f64, from, to}`; config `category` ∈ `length|mass|temperature|data|duration|speed|area|volume`.
  Units per category (from/to must be members; schema uses enum):
  length m|km|cm|mm|mi|yd|ft|in|nmi · mass kg|g|mg|t|lb|oz · temperature c|f|k ·
  data b|kb|mb|gb|tb|kib|mib|gib|tib|bit · duration ms|s|min|h|day|week ·
  speed mps|kmh|mph|knot · area m2|km2|ft2|acre|hectare · volume l|ml|m3|gal|floz|cup
  → `{result: f64, from, to}`

### time
- `time_now` — `{timezone? (IANA, default UTC), format?}` → `{iso, unix, unix_ms, timezone, weekday}`
- `time_convert_tz` — `{time (iso), to_timezone, from_timezone? (default UTC)}` → `{iso, timezone}`
- `time_parse` — `{input, format? (strftime; omit = try RFC3339, RFC2822, common)}` → `{iso, unix, weekday}`
- `time_format` — `{time: iso-or-unix-number-as-string, format (strftime), timezone?}` → `{formatted}`
- `time_diff` — `{start, end}` (iso) → `{seconds, minutes, hours, days, human}`
- `time_add` — `{time (iso), amount: int, unit: seconds|minutes|hours|days|weeks}` → `{iso}`
- `unix_convert` — `{value}`; config `op` ∈ `to_iso|from_iso` → `{iso}` or `{unix}`; to_iso accepts s or ms (heuristic > 1e12 = ms, report which)
- `week_info` — `{date (YYYY-MM-DD)}` → `{iso_week, iso_week_year, day_of_year, weekday, is_weekend, days_in_month, is_leap_year}`
- `cron_explain` — `{expression, count? (default 3)}` → `{next_runs: [iso], description}` (cron crate; 6/7-field or standard 5-field — accept 5-field by prepending "0 ")

### random
- `random_number` — `{min: int, max: int, count? 1..=100}` → `{values: [..]}`
- `random_string` — `{length 1..=256, charset?: alnum|alpha|numeric|hex|custom, custom_chars?}` → `{value}`
- `random_password` — `{length 8..=128 (default 20), symbols? bool, digits? bool, uppercase? bool}` → `{password, entropy_bits}`
- `random_choice` — `{options: [str] 1..=1000, count?, unique? bool}` → `{choices}`
- `random_bytes` — `{length 1..=1024, encoding?: hex|base64}` → `{value}`
- `dice_roll` — `{notation ("XdY+Z", X<=100, Y<=1000)}` → `{rolls: [..], modifier, total, notation}`
- `random_shuffle` — `{items: [any] <=1000}` → `{items}`

### identifiers
- `uuid_generate` — `{count? 1..=100}`; config `version` ∈ `v4|v7` → `{uuids: [..]}`
- `ulid_like` — none (skip; uuid v7 covers sortable)
- `nanoid_generate` — `{length? (default 21), count?}` → `{ids}` (alphabet: A-Za-z0-9_-, via rand)
- `slug_id` — `{words? 2..=5 (default 3)}` → `{slug}` (adjective-noun word lists embedded, e.g. "brave-copper-falcon")

### web
- `web_fetch` — `{url, max_bytes? <=131072 (default 65536)}` → `{status, content_type, title: str|null, text (html stripped to text, truncated), truncated: bool, final_url}` [SSRF-guarded]
- `http_check` — `{url}` → `{status, ok, latency_ms, headers: {content_type?, server?, content_length?}}` [SSRF-guarded; HEAD then GET fallback]
- `url_parse` — `{url}` → `{scheme, host, port, path, query: {..}, fragment}`
- `url_build` — `{base, path?, query?: object}` → `{url}`
- `html_to_text` — `{html}` → `{text}` (tag-strip + entity decode; script/style dropped)
- `html_extract_links` — `{html, base_url?}` → `{links: [{href, text}] (cap 500)}`
- `robots_check` — `{robots_txt, user_agent?, path}` → `{allowed: bool}` (pure parser — takes the robots.txt CONTENT, not a URL)

### network
- `dns_lookup` — `{hostname}` → `{addresses: [..]}` (tokio lookup_host; A/AAAA)
- `ip_calc` — `{cidr}` → `{network, broadcast, first_host, last_host, hosts, netmask, prefix}` (v4 only)
- `ip_validate` — `{ip}` → `{valid, version: 4|6|null, is_private, is_loopback}`
- `mime_lookup` — `{filename}` → `{mime}`
- `useragent_gen` — none (skip)

### geo
- `geo_distance` — `{lat1, lon1, lat2, lon2, unit?: km|mi (default km)}` → `{distance, unit}` (haversine)
- `coord_validate` — `{lat, lon}` → `{valid, hemisphere_ns, hemisphere_ew}`

### dev
- `color_convert` — `{color ("#rrggbb"|"rgb(..)"|"hsl(..)")}` → `{hex, rgb: {r,g,b}, hsl: {h,s,l}, luminance, is_dark}`
- `semver_compare` — `{a, b}` → `{ordering: "lt"|"eq"|"gt", a_valid, b_valid}`
- `semver_satisfies` — `{version, requirement ("^1.2")}` → `{satisfies}`
- `luhn_check` — `{number}` → `{valid, type_hint: str|null}` (visa/mc/amex prefix heuristic)
- `iban_validate` — `{iban}` → `{valid, country, formatted}`
- `qr_generate` — `{data <=1024 chars, size?: 128..=512}` → `{svg: "<svg..>", data}` (qrcode crate, SVG string)
- `markdown_to_html` — `{markdown <=64KiB}` → `{html}` (pulldown-cmark; raw HTML in input escaped)
- `markdown_strip` — `{markdown}` → `{text}`
- `checksum_file` — none (skip; no file IO)

### solana (op-fanout via config: `method`, `params` template, plus fixed extras)
- `solana_rpc` — config `{ "method": "getBalance", "params": ["{address}", {"commitment": "{commitment?finalized}"}] }`.
  Backend substitutes: a string that is EXACTLY `"{name}"` → arg JSON value; `"{name?default}"` →
  arg or default string; objects/arrays recursed; entries whose ONLY placeholder arg is absent and
  has no default are dropped (for optional trailing params). POST to JF_RPC_URL, JSON-RPC 2.0.
  Result: the RPC `result` field verbatim → `{result}`; RPC error → upstream_error with code/message.
- `solana_address_validate` — `{address}` → `{valid_base58, length_ok, on_curve: bool|null}` (ed25519 decompress check)
- `solana_lamports_convert` — `{value: f64, direction: "sol_to_lamports"|"lamports_to_sol"}` → `{result}`
- `solana_keygen` — alias manifest of ed25519_keygen with Solana copy (reuse handler `ed25519_keygen`)

Catalog MUST include these solana_rpc-backed tools (params per Solana JSON-RPC):
`solana_get_balance(address)`, `solana_get_slot()`, `solana_get_block_height()`, `solana_get_epoch_info()`,
`solana_get_latest_blockhash()`, `solana_get_account_info(address)` (encoding base64 fixed in config),
`solana_get_token_supply(mint)`, `solana_get_token_account_balance(account)`,
`solana_get_token_accounts_by_owner(owner, mint)` (encoding jsonParsed),
`solana_get_transaction(signature)` (maxSupportedTransactionVersion 0, encoding json),
`solana_get_signatures_for_address(address, limit?)`, `solana_get_supply()`, `solana_get_version()`,
`solana_get_health()`, `solana_get_genesis_hash()`, `solana_get_inflation_rate()`,
`solana_get_vote_accounts()` (price 5 — big), `solana_get_cluster_nodes()` (price 5),
`solana_get_recent_prioritization_fees(addresses?)`, `solana_get_minimum_balance_for_rent_exemption(size)`,
`solana_get_stake_minimum_delegation()`, `solana_get_first_available_block()`, `solana_get_block_time(slot)`,
`solana_get_fee_for_message(message_base64)`.

## HTTP-tool catalogue (kind: "http") — public keyless APIs

Include tools for (grouped by category; ~40 tools; all with proper User-Agent "jackfield/0.1 (tool-gateway)"):
- **weather**: open-meteo forecast (lat/lon, current_weather), 7-day daily forecast, air quality, geocoding (city→coords, `https://geocoding-api.open-meteo.com/v1/search?name={city}&count=5`)
- **finance**: frankfurter latest rates (`https://api.frankfurter.dev/v1/latest?base={base?EUR}`), convert (amount/from/to), historical (date)
- **crypto_prices**: coingecko simple price (`https://api.coingecko.com/api/v3/simple/price?ids={ids}&vs_currencies={vs?usd}`), trending, coin markets (top N by mcap), global stats; coinbase spot (`https://api.coinbase.com/v2/prices/{pair}/spot`)
- **knowledge**: wikipedia summary (`https://en.wikipedia.org/api/rest_v1/page/summary/{title}`), wikipedia search (`https://en.wikipedia.org/w/rest.php/v1/search/page?q={q}&limit={limit?5}`), dictionary (`https://api.dictionaryapi.dev/api/v2/entries/en/{word}`), openlibrary search (`https://openlibrary.org/search.json?q={q}&limit={limit?5}` pick /docs), openlibrary ISBN, restcountries by name (`https://restcountries.com/v3.1/name/{name}?fields=name,capital,population,currencies,languages,region,flag`), restcountries by code, zippopotam US zip (`https://api.zippopotam.us/us/{zip}`)
- **geo**: nominatim geocode (`https://nominatim.openstreetmap.org/search?q={q}&format=json&limit={limit?3}`), nominatim reverse (lat/lon)
- **dev_data**: github repo (`https://api.github.com/repos/{owner}/{repo}`), github user, github search repos (`.../search/repositories?q={q}&per_page={limit?5}` pick /items), github latest release, npm package (`https://registry.npmjs.org/{package}/latest`), pypi package (`https://pypi.org/pypi/{package}/json` pick /info), crates_io crate (`https://crates.io/api/v1/crates/{crate}` pick /crate), hn top stories (`https://hacker-news.firebaseio.com/v0/topstories.json` — note: returns array; pair with hn item), hn item (`.../item/{id}.json`), spaceflight news (`https://api.spaceflightnewsapi.net/v4/articles/?limit={limit?5}` pick /results)
- **fun**: xkcd current (`https://xkcd.com/info.0.json`), xkcd by number, ipapi lookup (`https://ipapi.co/{ip}/json/`), openfoodfacts barcode (`https://world.openfoodfacts.org/api/v2/product/{barcode}?fields=product_name,brands,nutriscore_grade,ingredients_text` )

Use `response.pick` + tight `fields`/limit params wherever the upstream is chatty. Every http tool:
`price_credits: 5` (coingecko/github: 5; simple: 5), `timeout_ms: 10000`.

## Size target

≥ 120 tools total. Roughly: text 12+, encoding 14, crypto 10, json_data 11, math 9, units 8,
time 9, random 7, identifiers 3, web 7, network 4, geo 4 (2 builtin + 2 http), dev 9,
solana 27+, weather 4, finance 3, crypto_prices 5, knowledge 8, dev_data 10, fun 4.
