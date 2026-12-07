# Custom data sources

A user's own series (files, APIs, streams, databases, pushed from a script) as ordinary DegenView
markets. Built as a stack of changes; this page grows with it.

## Crates

| Crate | Holds | Runs on |
| --- | --- | --- |
| `degenview-data-core` (`crates/data-core`) | Series names and definitions, observations, what was known when, candles from observations, the storage trait and an in-memory store, connection states | anywhere, a browser included |

The crate does no I/O, starts no threads, reads no clock and says nothing to a person: the host
stores, fetches, tells the time and translates. `src/layout_tests.rs` holds it to that and CI
compiles it for `wasm32-unknown-unknown` (a compile check, not a run in a browser).

## Names

`CODE` or `CODE.FIELD`: ASCII letters, digits and underscores, up to 32, upper-cased. A code is
identity (saved charts, alerts and scripts keep it) and never changes. The display name does.

## Kinds of data

| Kind | One observation | Candle from it |
| --- | --- | --- |
| Candles | open, high, low, close, volume if known | joined into longer candles only; never split |
| Trades | price, size if known | prices; volume is the sizes |
| Ticks | price | prices; no volume |
| Quotes | bid, ask, sizes | the series' side (mid by default); `.BID`, `.ASK`, `.MID`, `.SPREAD` |
| Values | one or more named numbers | the first field, or `.FIELD` |

Several observations in one bar give first, largest, smallest and last. A bar with no observation
does not exist. A faulty observation (not a number, a high below the close, a negative size) is
refused, not repaired.

## Time

Every observation has the time it describes (`event_ms`), the time it became known
(`available_ms`) and the time it arrived (`ingested_ms`). Milliseconds since 1970, negative before.

A series says when its values become known: at their own time, at a publication time in the data,
or a fixed delay after. Only `Values` series can be late. Charts, scripts, alerts and replay read
what was **known** at each moment (`history::as_known`):

- a value appears at its publication time, never earlier;
- revising the newest period shows from the revision's publication;
- revising an older period changes the record (`history::latest`, used to inspect data) but not
  what the series reads, so no bar jumps back to an old period.

Sending an observation with the same event time, publication time and key corrects it. A new
publication time keeps both versions.

Days are cut at the midnight of the series' time zone, or by its session calendar (US stocks,
forex, futures).
