# Push API

Programs on the same computer send their own data to DegenView over HTTP. What they send is
charted as `CUSTOM:NAME` symbols, like any other [custom data](custom-data.md).

## Setting up

Settings ▸ Custom Sources ▸ Add a source ▸ Add a push source. The source gets a token, shown once.
DegenView keeps only its SHA-256, so a lost token is replaced with More ▸ New token.

DegenView listens on `http://127.0.0.1:8766` (the port can be changed) only while the app is open
and a push source is switched on. It is not reachable from other computers.

Every request carries the token:

```
Authorization: Bearer dvpush_…
```

`POST` and `PUT` also need `Content-Type: application/json`.

## Requests

| Request | Does | Needs |
| --- | --- | --- |
| `GET /v1/health` | `{"status":"ok","api":"v1"}` | |
| `GET /v1/schema` | JSON Schemas of the request bodies | |
| `GET /v1/symbols` | The source's symbols | |
| `GET /v1/symbols/{code}` | One symbol's description | |
| `PUT /v1/symbols/{code}` | Adds a symbol, or changes its description | "add and describe symbols" |
| `DELETE /v1/symbols/{code}` | Removes a symbol and its data | "remove symbols and history" |
| `GET /v1/symbols/{code}/availability` | Count, first and last time, last arrival | |
| `POST /v1/observations` | Adds and corrects observations | |
| `PUT /v1/symbols/{code}/history?from=&until=` | Puts observations in place of `[from, until)`, all or none | "remove symbols and history" |
| `DELETE /v1/symbols/{code}/history?from=&until=` | Removes `[from, until)` | "remove symbols and history" |
| `GET /v1/status` | Every symbol's availability, and request counts | |
| `GET /v1/diagnostics` | Request counts and the last 50 refusals | |

A token only ever sees and changes its own source's symbols. `{code}` is `NAME` or
`CUSTOM:NAME`: letters, digits and `_`, at most 32, case ignored, and unique across all sources.

### Symbols

A new symbol needs a `kind`: `candles`, `trades`, `ticks` (prices), `quotes` (bid and ask) or
`values` (any numbers). Candles also need `resolution` (`1m`, `1h`, `1D`, …), values need `fields`.
Everything else is optional: `name`, `description`, `class`, `currency`, `unit`, `decimals`,
`min_tick`, `time_zone`, `calendar`, `quote_side`, `has_volume`, `availability`,
`update_every_secs`, `stale_after_secs`, `retention_days`.

A later `PUT` changes what it names and keeps the rest. What stored data depends on cannot change:
the kind, the candle length, the availability and the existing fields (new fields can be added at
the end).

### Observations

One observation beside `symbol`, or up to 10,000 under `observations`:

```json
{ "symbol": "BTC_SENTIMENT", "time": "2026-03-01T12:00:00Z", "value": 0.82 }
```

```json
{ "symbol": "MY_FUND", "observations": [
  { "time": 1772323200000, "open": 101, "high": 103, "low": 100, "close": 102, "volume": 5000 }
] }
```

| Kind | Values |
| --- | --- |
| candles | `open`, `high`, `low`, `close`, optional `volume` |
| trades | `price`, optional `size` |
| ticks | `price` |
| quotes | `bid`, `ask` (one at least), optional `bid_size`, `ask_size` |
| values | `values: {"FIELD": 1.5}`, or `value` when the symbol has one field |

- `time` is Unix **milliseconds** (a number) or ISO 8601 text. A number that can only be seconds
  is refused. Text without an offset is read in the symbol's `time_zone`.
- `key` tells observations of one time apart, such as a trade id.
- The same time and key again is a correction: the new values replace the old.
- A symbol registered with `"availability": {"from": "published"}` needs `published` on each
  observation. Charts, scripts and alerts then show the value from that moment, not from `time`.

A request is taken whole or not at all. Send history in several requests of up to 10,000.

### Answers and errors

```json
{ "symbol": "CUSTOM:MY_FUND", "accepted": 3, "inserted": 2, "replaced": 1, "unchanged": 0 }
```

```json
{ "error": { "code": "invalid_observation", "message": "…",
             "details": [ { "index": 1, "message": "close is missing" } ] } }
```

`code` is stable; `message` is for people and may change.

| Status | Codes |
| --- | --- |
| 400 | `invalid_json`, `invalid_request`, `invalid_symbol`, `invalid_observation` |
| 401 | `unauthorized` |
| 403 | `forbidden`, `source_disabled`, `bad_host`, `origin_refused` |
| 404 | `not_found`, `unknown_symbol` |
| 405 | `method_not_allowed` |
| 408 | `timeout` |
| 409 | `symbol_taken`, `symbol_fixed`, `too_many_symbols` |
| 413 | `too_large` (4 MiB), `too_many_observations` |
| 415 | `unsupported_media_type` |
| 429 | `rate_limited`: wait the `Retry-After` seconds |
| 503 | `store_unavailable` |

Limits: 100 requests a second per source (bursts of 200), 8 requests at a time, 500 symbols per
source. Version 1 only gains fields, routes and codes.

## Security

- Loopback only. Requests with an `Origin` header (web pages) are refused, and so are requests
  whose one `Host` header is not `127.0.0.1` or `localhost`, with or without the port.
- A token grants its own source only, and removing data needs a permission that is off by default.
- Wrong tokens are rate limited; a good token is not slowed by them.
- Keep the token out of source control. Any program that has it can write to that source.
- What is sent is data only. Nothing in it is run.

## Examples

### cURL

```bash
curl -X PUT http://127.0.0.1:8766/v1/symbols/BTC_SENTIMENT \
  -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/json" \
  -d '{"kind":"values","fields":["value"],"name":"Bitcoin sentiment"}'
```

```bash
curl -X POST http://127.0.0.1:8766/v1/observations \
  -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/json" \
  -d '{"symbol":"BTC_SENTIMENT","time":"2026-03-01T12:00:00Z","value":0.82}'
```

### Python (standard library only)

```python
import json, os, time, urllib.error, urllib.request

URL = os.environ.get("DEGENVIEW_URL", "http://127.0.0.1:8766")
TOKEN = os.environ["DEGENVIEW_TOKEN"]


def call(method, path, body=None):
    request = urllib.request.Request(
        URL + path,
        data=None if body is None else json.dumps(body).encode(),
        method=method,
        headers={"Authorization": f"Bearer {TOKEN}", "Content-Type": "application/json"},
    )
    while True:
        try:
            with urllib.request.urlopen(request, timeout=30) as answer:
                return json.load(answer)
        except urllib.error.HTTPError as error:
            if error.code != 429:
                raise RuntimeError(error.read().decode()) from None
            time.sleep(int(error.headers.get("Retry-After", 1)))


call("PUT", "/v1/symbols/BTC_SENTIMENT", {"kind": "values", "fields": ["value"]})
call("POST", "/v1/observations", {
    "symbol": "BTC_SENTIMENT",
    "time": int(time.time() * 1000),
    "value": 0.82,
})
```

### A trading bot

The bot reports its equity and its fills. Both are charted beside the market it trades; DegenView
never trades on them. Uses `call` from above.

```python
call("PUT", "/v1/symbols/BOT_EQUITY", {
    "kind": "values", "fields": ["equity"], "currency": "USD", "stale_after_secs": 300,
})
call("PUT", "/v1/symbols/BOT_FILLS", {"kind": "trades", "currency": "USD"})


def on_fill(fill):
    # The exchange's trade id as the key: sending the same fill twice stores it once.
    call("POST", "/v1/observations", {
        "symbol": "BOT_FILLS", "time": fill.time_ms, "key": fill.id,
        "price": fill.price, "size": fill.quantity,
    })


def every_minute(account):
    call("POST", "/v1/observations", {
        "symbol": "BOT_EQUITY", "time": int(time.time() * 1000), "value": account.equity,
    })
```

If DegenView is closed the connection is refused. A bot that must not lose data keeps what it
could not send and sends it again later: repeats change nothing.
