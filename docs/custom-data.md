# Custom data sources

A user's own series (files, APIs, streams, databases, pushed from a script) as ordinary DegenView
markets. Built as a stack of changes; this page grows with it.

## Crates

| Crate | Holds | Runs on |
| --- | --- | --- |
| `degenview-data-core` (`crates/data-core`) | Series names and definitions, observations, what was known when, candles from observations, the storage trait and an in-memory store, connection states | anywhere, a browser included |
| `degenview-data` (`crates/data`) | File formats, column mapping, timestamps, format detection, web requests as a state machine, source definitions. Bytes in, observations out | anywhere, a browser included |
| `degenview-data-sqlite` (`crates/data-sqlite`) | The storage trait in a SQLite file (`custom-data.sqlite`), and reading a user's SQLite file | native and mobile |

`data-core` and `data` do no I/O, start no threads, read no clock and say nothing to a person: the
host stores, fetches, tells the time and translates. `src/layout_tests.rs` holds them to that and CI
compiles them for `wasm32-unknown-unknown` (a compile check, not a run in a browser).
`cargo run -p degenview-data --example headless` goes from bytes to candles without the app.

## Storage

Observations live in a file of their own, apart from the settings database: bulk data does not slow
it and is neither synced nor backed up with it. `PRAGMA user_version` stamps the layout; a build
refuses a newer one and leaves the file alone. Every change to a series raises its revision and
records the earliest time it touched, so a reader refreshes only from there. The last 4,096 revisions
are remembered; a reader further behind reloads the series. `SqliteStore::data_version` tells a
reader that another connection, or another process, committed. A long scan has a connection of its
own, so a short read never waits for it.

A series the settings no longer or do not yet describe reads as "No series of this name is set up on
this computer": what a synced layout or watchlist shows on a Mac without the source.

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

## Candles from observations

`degenview_data_core::candles` reads a series once, with `ObservationStore::scan`, one observation at
a time: memory grows with the candles asked for, not with the observations behind them. It finds where
the newest candles start by looking up one observation for each, so a short timeframe over a long
series reads only its end. A series published late is read from its start, since a revision is only
known to be one beside the periods before it.

The `custom` venue reads through `CandleCache`, which keeps what it built: after an append only the
new observations are folded in, and after a correction the series is read again from the candle it
is in. Its answers equal a fresh read's (`resample/tests.rs` walks both through appends, late rows,
corrections and removals). There are no rollup tables: nothing derived is stored.

## As a market

A series is the market `CUSTOM:CODE` (`CUSTOM:CODE.FIELD` for one field) of `DataSource::Custom`.

- **One read path.** Whatever brings the data only writes observations. The `custom` venue
  (`crates/market/src/custom`) reads them for candles, search, quotes and glances, so charts,
  watchlists, scripts and alerts take it like any market. It shows what was known by now: a value
  published for later is not seen early.
- **Facts.** A built-in market's facts are written in `market-core`; a series' are published
  there by the app (`market::custom`): where its bars are cut, decimal places, currency,
  `syminfo.type`, whether it has volume, how soon it is stale. `service::custom::set_definitions`
  does that when the app or its alert service starts and after each change.
- **Formulas.** A series may be a leg of a formula (`CUSTOM:GOLD/BINANCE:BTCUSDT`):
  [Formula charts](formula-symbols.md#the-users-data).
- **Never traded.** `DataSource::is_tradable` is false: paper and live orders are refused and a
  portfolio cannot hold one.
- **Chart type.** A series of values (`DataSource::series_of_values`) opens as a line: one number
  for a moment has no candle body. A chart keeps the type chosen for values apart from the one
  chosen for prices (`ChartStyle::follow_market`), and a look saved on one kind does not set the
  type on the other.
- **Artwork.** None is looked up: a name a person chose is not sent to an icon service.
- **Picker.** Listed under All and Watchlists, and alone through the venue filter, once there is a
  series. A row's description is the series' name, or its description when the name only repeats the
  code. The preview draws the series' newest values at whatever spacing they have, not "the last
  day", which a daily figure has one point of.
- **Where it is kept.** Descriptions in the settings database (`data_series` and `data_source`,
  local only), observations in `custom-data.sqlite`. None of it is synced.
- **MCP clients** reach it only with `data_sources.read`: see [MCP](#mcp).

## Files

CSV (any of `, ; tab |`), a JSON document (a list of rows, or parallel arrays, at a JSON pointer)
and newline-delimited JSON. `detect` proposes a format, the columns and the time format from a
sample; a person confirms it. Dates that read both day first and month first are flagged.

A mapping only names things: columns, JSON pointers, a time format, a time zone, a scale. Nothing
in a file or a mapping is run.

- **Time.** Unix seconds to nanoseconds, ISO 8601, or a `strftime` pattern, in a named time zone
  when the text carries none. A local time that a clock change makes happen twice or never is
  refused, not guessed.
- **Rows.** A row that cannot be read is refused and counted; the rest are kept. Candles and values
  are one per time, so a later row corrects an earlier one. Trades, ticks and quotes of one time are
  all kept.
- **Reading again** adds and corrects, and removes nothing: rows taken out of a file stay in the
  series until it is cleared.
- **Limits.** 1 MiB a line, 1,024 columns, 256 MiB a JSON document (which is held whole). CSV and
  NDJSON are read in chunks.

## Parquet

`degenview_data::columnar` (feature `parquet`, on in the app, off in the browser check). A Parquet
file is not read as it arrives: the host gives `Ranges`, any part of the file, so size is no limit
beyond one row group (1 GB unpacked).

- Flat columns only, at most 500. Lists and maps are left out; a struct's parts are `outer.inner`.
- Timestamps become ISO 8601 text, with `Z` where the file says UTC; without it the source's time
  zone applies. Dates, decimals, unsigned integers and half floats are converted; INT96 times (old
  Spark files) are read as UTC.
- Codecs: snappy, gzip, zstd, LZ4 and brotli. zstd is C code, the rest Rust.
- A damaged or unfinished file is an error, also where the `parquet` crate would panic. A watched
  file is read whole on each change.
- Files only: a web API or stream answering with Parquet is refused.

## Reading sources

`service::custom`: `catalog` keeps a source with its series, `supervisor` runs one thread for each
enabled source, `import` reads one file. A code belongs to one source.

A watched file is looked at every two seconds and read whole once it has stopped changing, or after
ten seconds up to its last whole line. It is not read again sooner than five times what the last
reading took. Once a source is stopped or removed nothing more of it is written.

## Web APIs

`degenview_data::rest` decides what to ask and what an answer means; `service::custom::web` sends it.
A `Pull` gives one request at a time and takes the status, headers and body back, so the rules below
are tested without a network and hold for any host.

- **Request.** GET, POST or PUT; headers and a body that hold no secret. `{since}`, `{since_ms}`,
  `{since_iso}`, the same for `until`, `{page}`, `{offset}` and `{cursor}` are filled into the
  address and body. `since` is how far the last pulls got, else the source's start date.
- **Answers.** CSV, JSON or JSON Lines, read with the same mapping as a file. Up to 32 MiB each.
- **Paging.** Page numbers, offsets (both end at an empty page), a cursor or next address at a JSON
  Pointer, the `Link` header, or time windows from the start date to now. At most 1,000 answers a
  pull, and a page or cursor that repeats ends it. What arrived before a failure is kept.
- **Often.** When the app starts and every "Check every" seconds after (5 at least). Failures double
  the wait up to 15 minutes; `429` waits as `Retry-After` says; a refused sign-in is not tried again
  until the source is saved or "Read now" is pressed.
- **Checkpoint.** `Pull::complete_up_to` says up to where nothing is missing
  (`ObservationStore::checkpoint`). A time window long past advances it even when empty, a recent
  one only as far as rows were seen, so what is published late is asked for again (`LATE_MS`, two
  days). Pages that run oldest first advance it from the second on; anything else only when the pull
  ends well, so a failure halfway through newest-first pages leaves no gap. A series behind the
  others of its source keeps its own, up to `LATE_MS` or three of its candles or update intervals,
  and `{since}` is the oldest. Refused rows hold it back until a read brings nothing new
  (`web::may_move_on`): a server may put them right, and one that does not cannot stall the source.
- **What is not seen.** A later pull asks from there on, so a server that corrects older rows
  is only believed after "Clear data". A feed of "the latest N trades" without trade ids can number
  trades of one millisecond differently from one pull to the next: map the id column.

**Secrets** (a bearer token, a header or query key, or a Basic password) live in the system's
password storage (`service::keychain::data_secrets`), one item per source, in the group the app
shares with its alert service. They are never in the database, a setup file or a source definition.

- An item remembers the server it was typed for and is given out for no other, so a source pointed
  elsewhere asks for its key again.
- Redirects and next-page links are followed only on the same scheme, host and port.
- HTTPS is required beyond this computer unless "Allow plain http" is switched on.
- An address with a user name, a password or a parameter that looks like a key, and headers such
  as `Authorization`, are refused: they would be stored in the clear.
- A server that repeats the secret in its answer has it replaced before anything reads, stores or
  shows the answer (secrets of six characters or more).

Certificates are checked as everywhere in the app. The proxy setting applies. A request that comes
from a setup file is never sent on loading it, and does not bring "Allow plain http" with it.

## Streams

`degenview_data::stream` says how to connect, what to send and what a message holds;
`service::custom::stream` keeps the connection. One thread per source reads the socket and writes,
every 250 ms at most, so a slow disk slows the reading instead of filling memory.

- **Messages.** Text messages of JSON, up to 4 MiB. The row or rows are at a JSON Pointer (the
  message itself by default), as an object, an array of values or a list of either. Anything else,
  and an object without the time column, is a greeting or an acknowledgement and is passed over.
  Binary messages are not read.
- **Gaps.** Every reconnect, and every jump of the sequence number where one is named, is a gap.
  The inspector counts them since the app started.
- **History.** An optional web request, with all of the rules above, asked when connecting and
  after each gap, on a thread of its own so that listening goes on. It is read with the stream's
  mapping, so it must name its columns alike. A server that answers in parts is asked again until
  the history reaches what listening has or brings nothing new. While no gap is open the stream
  moves the checkpoint along, so `{since}` asks only for what is missing. Without a history, what was sent while there
  was no connection is lost.
- **Why it closed.** A server that hangs up without giving a reason, before any row, is quoted by the
  last message it sent (`the server closed the connection: …`): a sign-in sent in messages is refused
  that way (dxLink's `ERROR UNAUTHORIZED`). Such a sign-in is still retried with the usual back-off.
- **Reconnecting.** At once at first, then doubling to a minute; after a connection that brought
  data, short again. A refused sign-in is not tried again until "Reconnect" or a save. A
  connection silent for the set seconds (60) is made again.
- **Heartbeat.** `StreamSettings::heartbeat`: a message the client sends on its own every 1 to 3,600
  seconds (30 in the form), counted from the connection being made, for a server that closes a client
  that says nothing (dxFeed's dxLink wants `{"type":"KEEPALIVE"}` within its 60 seconds, and
  closes with `TIMEOUT` at 61, whatever data it has sent). It is sent as written, so it cannot hold
  the secret (`{secret}` or a key written out is refused), and a failed send ends the connection like
  any other error. The first look (`sample`) sends it too. A server's own heartbeat messages are
  still passed over like greetings.
- **Secrets** are kept and guarded as for web APIs. They go in the handshake (bearer, header,
  query, Basic) or in a message where it says `{secret}`. WSS is required beyond this computer
  unless allowed, redirects are not followed, and what the server sends has the secret removed
  before it is stored or shown. The history is signed only on the stream's own server.
- **Not seen.** A server that answers its own heartbeat with a message the client must answer
  (rather than one it sends on a timer) is not served. Trades without an id that a server repeats
  after reconnecting are stored twice.

The alert service connects to a stream that feeds an enabled alert, as it asks a web API.

## Databases

A SQLite file or a PostgreSQL server, asked with one query of the user's own, again and again.

- **Core.** `degenview_data::database` holds the settings, checks the query and turns rows into
  JSON Lines, which are then read like any other.
- **The query** is one `SELECT` (or `WITH`). `{since}`, `{since_ms}`, `{since_iso}` and the same
  for `until` are written without quotes. SQLite gets them as bound parameters, PostgreSQL as
  literals the app writes from numbers.
- **What is new.** `{since}` is the newest time held. `>= {since}` misses nothing: rows read again
  are the same observations, not further ones.
- **Size.** One run gives at most 100,000 rows or 64 MB and may take 30 seconds. A longer answer is
  read in several runs, which needs `{since}` (the database is then asked for the rows sorted by the time column); otherwise it is
  refused, not cut short.
- **Read only.** SQLite is opened read-only with an authorizer that allows reading and nothing
  else (`degenview_data_sqlite::query`). PostgreSQL gets one prepared statement in a
  `BEGIN READ ONLY` transaction. Give the app a role that may only read all the same: a read-only
  transaction does not limit what a role may see, or what a server's functions do outside it.
- **Connection.** Beyond this computer PostgreSQL is encrypted and its certificate checked against
  the system's roots; there is no "prefer" that falls back to plain. A plain connection is a switch
  the user turns on. It goes through the app's proxy setting. Not supported: client certificates,
  channel binding, a server's own certificate authority that the system does not trust, Unix
  sockets.
- **Password.** Kept with the other data secrets, for one user, host and port. A setup file holds
  neither the user name, the password nor a SQLite file's path.
- **Tests** against a server run only where `DEGENVIEW_TEST_POSTGRES=host:port/database` and
  `DEGENVIEW_TEST_POSTGRES_USER` (with `..._PASSWORD`) are set.

## Push

Programs on this computer send data to DegenView: the requests, answers, errors and examples are in
[push-api.md](push-api.md).

- `degenview_data::push` decides what a request means, from its method, path and body, against the
  series there are and an `ObservationStore`. It knows no HTTP library, no clock and no token.
- `src/ingest/` serves it on `127.0.0.1` while a push source is enabled (`ingest::follow`, each
  app frame), checks the token, Host, Origin, size and rate, and registers series through
  `service::custom::catalog` on its own threads. `src/http_server/` is the connection serving it
  shares with MCP.
- A `Connector::Push` source keeps the SHA-256 of its token and two permissions. It has no mapping
  and may have no series yet.
- `service::custom::push_writes` is read-locked while a request writes; a catalog change waits, so
  a removed series is not written to again.
- Not served: while the app is closed (the alert service listens for nothing), and from other
  computers.

## Live updates

Every write goes through `service::custom::changes`, which counts per series any change and, apart,
rewrites: a correction to anything before the newest, an older row, a removal or a changed
description. Appending, changing the newest (a forming candle) and trimming by age are not rewrites:
a script and its alerts go on through them.

- A chart or overlay reads its series again as soon as the count moves, and wakes an idle window.
  As much is asked for as is on screen, so a correction far back shows too
  (`DataSource::restates_history`). After a rewrite the answer replaces what is held; otherwise the
  oldest candle stays, as on a venue's chart.
- The cache behind `request.security` asks from its newest candle on after an append, and for the
  whole series after a rewrite. A script that read a rewritten series is run again from the start.
- A script on the chart of the series needs nothing of its own: changed bars rerun it.

**Stale.** A series that says how often it updates is marked "Stale" in its chart's header once its
newest value is older than that allows, by the same rule the watchlist uses
(`evaluate_freshness`). Not during a replay.

Not covered: a requested series that had nothing at all when a script first ran fills in on live
bars only, until the script is run again.

## Scripts

A script on a series and `request.security("CUSTOM:CODE", …)` read the same bars a chart draws.
`pine::compiler::program::SymbolInfo::of_market` is the one place a market's facts are gathered for
a script, on a chart and in an alert.

- `syminfo.type` follows what the series measures (`index`, `economic`, `fund`, else `custom`);
  `syminfo.currency` is empty for bare numbers; `syminfo.mintick` is the declared step, else the
  last declared decimal place, else worked out from the bars.
- Trading hours and `syminfo.timezone` follow the series' calendar and time zone, never its type.
- A strategy runs on a series only where its values are prices: classed **Price** or **Index**, or
  left as **Other** with observations that are prices (candles, trades, ticks, quotes). Elsewhere it
  stops with `PINE4045`. Any script, strategies included, may read any series.
- `barmerge.lookahead_on` is ignored for a series whose values are published after the times they
  describe (a publication-time column or a fixed lag), and the Pine Logs say so once. Looking ahead
  there would hand a bar a figure nobody had yet.

## Alerts

- **Current.** A price alert judges only a current value. For a series that is one no older than its
  `stale_after_secs` (set, or a few missed updates of "New data expected every"), else five
  minutes, so an import of history sets nothing off. The alert editor says so for a series with no
  schedule (`PriceAlertDraft::freshness_note`).
- **Corrections.** The engine keeps the time of the value it last judged
  (`PriceAlert::previous_at_ms`). A quote of the same or an earlier time that says something else
  is a restatement: the alert takes it as where the series is now and fires nothing. Two different
  values stamped with one millisecond read as a correction too.
- A candle series' quote is stamped with when its newest candle last arrived while forming, and with
  the end of its time after that, so an update in place is a later quote and an old candle is not.
- **Any level.** Levels, percentages and dragged lines may be zero or negative
  (`DataSource::takes_alert_levels_below_zero`). A percentage is of the value's size, so "rises" from −50 goes
  towards zero.
- **Scripts.** A script alert starts over without notifying when its chart's candles, or a series
  it requests, were rewritten. Script alerts run only while the app is open.
- **App closed.** The alert service reads the descriptions the app saved and, while no app is open,
  the watched files, web APIs and databases that feed active alerts (`service::custom::away`). The app holds a shared lock
  on `app_open.lock` while it runs. macOS may ask before the service reads a folder such as
  Downloads.

## MCP

Four permissions, all off: `data_sources.read`, `.symbols.write`, `.ingest`, `.sync`. Code in
`mcp/data/` (reads, on a worker) and `host/mcp/data.rs` (changes, on the app thread).

**Reading is one permission over every tool**, not only the data tools. Names, codes and levels the
user typed stay visible; a value of own data does not:

| Path to a value | Where it is refused |
| --- | --- |
| A call naming `source: custom`, or a formula made with a series (search, quotes, candles, add chart, alert, watchlist) | `mcp::tools::names_own_data`, before the call starts |
| A search naming no source | `custom` is left out of what is searched |
| A chart's candles, readings, session statistics, drawings, scripts, picture | `host::mcp::own_data::check`, from `McpCommand::shown_chart` |
| `include_quotes` on a watchlist | the quote of an own market is left out |
| Moving or resuming a price alert on own data; the replay of a workspace that shows it | `host::mcp::own_data::check` |
| A percent alert's reference and target; a script alert's runtime error text | `host::mcp::own_data::redact` |

A chart "shows own data" when its market is `custom` or a formula made with a series, a compared market is, or a script on it asked
for one (`SeriesHold::read_own_data`, set when asked and kept by the runs that follow). A new MCP
command answers `shown_chart` itself; the matches have no wildcard.

**Data tools:** `list_data_sources`, `list_data_symbols`, `get_data_observations`,
`get_data_diagnostics` (read); `register_data_symbol`, `add_data_observations` (500 a call);
`read_data_source`. Changes run the push API's own rules, so a client gets no more than a program
holding the source's token: push sources only, registering only where the source allows it. No
tool creates or edits a connection or removes anything. A source is described by a file's name or a
server (scheme, host, port), never a path, an address's rest, a user or a secret. Changes by a
client with remote access wait for the user's approval, like every MCP change.

## Settings ▸ Data Sources

`ui::settings::data_sources` draws, `host::custom` acts, `model::custom::Draft` holds a source
being set up and says what is still wrong with it.

Adding a file takes three steps: the file (with its first rows), what the columns mean (with what
the sample rows read as, so a wrong column or format shows at once) and the symbols. Everything is
proposed from the file; for a plain candle or price file a person only presses Continue and Add.
A file with a column naming its series becomes one symbol per name found in the first rows.

With no source yet the page shows one card per kind (`data_sources/kinds.rs`: File, Web API, Stream,
Database, Push source, MetaTrader 5, dxFeed, Twelve Data), so nothing has to be opened to see what can be added; once there
is a source, **Add a source** opens a menu of the same kinds. Both are built from `Kind::ALL`: a new
kind is added there once, with its icon, titles, one-line detail and what starts it. The cards are two
columns, one below 430 points, all as tall as the tallest in the language in use; a detail longer than
three lines is cut.

Adding a web API takes the same steps with a request in place of the file: the address, the sign-in
and "Test request", which sends it once. Continue is offered only for the request as tested.

Adding a database takes them too, with the file or server and the query in place of the file, and
"Test query".

A push source has a sheet of its own: a name, the port and what programs may do. Its token and the
commands to send with it are shown once.

**Add MetaTrader 5…** skips the form: `host::custom::push::metatrader` adds a push source named
"MetaTrader 5" (adds symbols, removes none) and opens the sheet with the steps for the
[DegenView MT5 Bridge](https://github.com/degenview/mt5-bridge) beside the token. The sheet looks the
source up in the page's rows while it is open: **Waiting for the bridge to connect…** until the bridge
has registered a symbol, then **Receiving** with the symbols and what arrived. A source is not marked
as made for the bridge (`PushSheet::preset` lives only in the sheet), so **New token…** later shows
the general sheet. Choosing **Add MetaTrader 5…** again does not add a second source: a source of that
name that holds no symbols (nothing ever sent to it) gets a new token and its sheet; one that holds
symbols is left alone, because replacing its token would cut off a running bridge, and a line says
where to make a new one (`push::metatrader`, `MetaTrader::InUse`). The bridge sends to port 8766 unless told; another port adds a line saying so.

**Add dxFeed…** opens a sheet of its own (`data_sources/dxfeed.rs`) and adds an ordinary stream source:
`model::custom::DxFeedForm::build` writes the dxLink conversation (SETUP, AUTH when signing in,
CHANNEL_REQUEST `FEED`, FEED_SETUP asking for objects, one FEED_SUBSCRIPTION adding a `Candle` per
symbol from now minus the days of history) and a 20-second KEEPALIVE heartbeat, reads rows at `/data`
and takes the series from `eventSymbol`. The sheet asks for the public demo
(`wss://demo.dxfeed.com/market-data/dxlink-ws`, US stocks and ETFs about 15 minutes late) or for an
account's address and token; the token goes to the keychain and `{secret}` stands for it in the AUTH
message, as for any stream. Up to 50 symbols, one candle length (1m, 5m, 15m, 1h, 1D) and one market
(which sets the calendar and time zone) per source. A symbol becomes the series `DX_` plus the symbol
with anything but letters and digits turned to `_` (`BRK.B` is `DX_BRK_B`, `/ES:XCME` is `DX_ES_XCME`),
named as dxFeed knows it. dxFeed writes a candle's symbol back in its own spelling (`SPY{=5m}`,
`SPY{=m}`, `SPY{=h}`, `SPY{=d}`), which is the alias of each series. Nothing is remembered about
the preset: **Edit** shows the generated source like any other stream, and the history is asked for
again after every reconnect (candles are corrected by their time, so nothing is stored twice). Not
checked: an account's endpoint and token (only the public demo was reachable), futures roots such as
`/ES:XCME` and which candle lengths an account's subscription allows. A symbol dxFeed does not know
simply sends nothing.

**Add Twelve Data…** opens a sheet of its own (`data_sources/twelvedata.rs`) and adds ordinary web API
sources: `model::custom::TwelveDataForm::build` makes **one source and one series for each symbol**,
because `time_series` answers for one symbol at a time and its rows do not say which. A source is
named `Twelve Data AAPL`, its series `TD_AAPL` (`EUR/USD` is `TD_EUR_USD`, `AAPL:NASDAQ` is
`TD_AAPL_NASDAQ`). `host::custom::save_twelvedata` adds all of them or none, and starts them with one
`activate`. The request is `https://api.twelvedata.com/time_series?symbol=…&interval=…&order=asc&outputsize=5000&timezone=UTC&start_date={since_iso}`
read at `/values`, with the API key as the query parameter `apikey` (`Auth::Query`: the key is in the
keychain, one item for each source, bound to `https://api.twelvedata.com`). `start_date` is
inclusive, so a check begins at the newest candle held and the one still forming is read again;
`order=asc` means that a gap over 5,000 candles (a first read of many days of 1m candles) is caught up
5,000 at a time over as many checks as it takes instead of leaving a hole. The first check starts at
the days of history (3 days of 1m up to 730 of 1D by default), and checks come every 60 s for 1m, 300
for 5m, 900 for 15m, 1,800 for 30m and an hour for 1h and 1D unless the person types another number,
5 to 86,400. Intraday candles are asked for in UTC (`timezone=UTC`); a day's candle is dated by the
exchange, which the API cannot change, so a `1D` source reads its dates in the market's zone (New York
for US stocks, else UTC). Twelve Data gives no volume for forex pairs and coins, so only US stocks and
futures series say they have one. Nothing is remembered about the preset: **Edit** shows the generated
source like any other web API. Twelve Data answers a request with an HTTP status of its own (`401` for a
bad key, `429` past the plan's 8 requests a minute or 800 a day, `400` for an unknown symbol or when
nothing is newer than the date asked for); the source shows it and tries again with the usual back-off.
Checked on 2026-12-22 against the live API with its `demo` key (AAPL, EUR/USD and BTC/USD answers,
the `start_date` forms, `AAPL:NASDAQ`); not checked with an account's key: a symbol's own exchange,
plan limits on intraday history and the volume of crypto candles.

Each source shows its state, symbols, file, how much it holds and which days, and rows refused.
It can be switched off, read now, edited, duplicated, cleared or removed. Removing takes its
symbols and their data; the file is never touched.

**Editing** reopens the sheet on the source. Symbol codes stay as they are. When the change alters
how rows are read (path, format, columns, kind, candle length, availability or fields) the series are
cleared and the file is read from scratch (`Draft::rereads`); the sheet says so before saving.
**Duplicating** starts a new source from the same setup under new codes.

**Setups.** "Export setup…" writes `degenview_data::source::Setup`: format, columns and symbols as
versioned JSON, without the file's path or the source's id. "Use a saved setup…" reads another file
with it. A setup from a newer version is refused.

**Details** shows one series: counts and coverage, gaps and revised values
(`degenview_data_core::inspect`, over the newest 20,000 observations), the newest observations with
when each became known, what the last reading refused or skipped, and the first lines of the file.
It is loaded on a thread of its own, again when the series or the last reading changes.

**Retention.** "Keep data for (days)" drops older rows as they are read and removes what has aged,
after each reading and hourly. A push token or MCP client
needs the permission to remove history to shorten it.

## Performance

Apple M2 Max, release build, 2026-12-08. Run them again after changing the read or write path:

```bash
cargo run --release -p degenview-data-sqlite --example bench -- ticks
```

(`import`, `ticks` or `push`; run one under `/usr/bin/time -l` for its peak memory.)

| What | Result | Peak memory |
| --- | --- | --- |
| Import 1,000,000 candle rows (42 MB CSV) | 2.8 s, 353,000 rows/s | 101 MB |
| Import 1,000,000 price rows (20 MB CSV) | 2.2 s, 460,000 rows/s | 101 MB |
| Write 10,000,000 ticks (719 MB file) | 17.9 s, 558,000 rows/s | 15 MB |
| Newest 500 1m candles from them, first read | 55 ms | |
| The same for 1h (278 candles) or 1D (13): every tick is read | 1.5 s | |
| One more tick on a chart already showing them, 1m to 1D | 0.03 ms | |
| Push, one observation per request (without HTTP) | 22,500 requests/s | 15 MB |
| Push, 500 observations per request | 479,000 observations/s | |

With 1,000 series (`cargo test --release -p degenview --lib what_a_thousand_series_cost -- --ignored
--nocapture`): the Data Sources page reads its rows in 1.0 ms (once in a while, not each frame), the
symbol picker lists them in 0.15 ms and searches them in 0.08 ms, and a market's facts take 60 ns.

Built-in markets are not slower: their facts and candle buckets cost the same within 1 ns before
and after this work (each lookup gained one comparison with `Custom`; no venue, network or stream code
changed).

The first read of a long candle over millions of ticks is the slow case. It runs off the UI thread
and once per chart; a source that only needs candles should send candles.

## Changing it

- **A new kind of source** is a `Connector` variant, its settings and decoding in `degenview-data`,
  a driver in `service::custom` and a page of the sheet. It only writes observations: charts,
  scripts, alerts and replay need nothing.
- **A new fact about a series** goes in `market::custom::CustomMarket`, answered by a `DataSource`
  method that takes the symbol.
- **Reading** goes through `candles`, `CandleCache` or `latest_value`, so that every reader sees the
  same bars and none sees a value before it was published.
- **A store** implements `ObservationStore`; every write raises the series' revision and says the
  earliest time it touched, which is all `CandleCache` and the live updates go by.
- **The file's layout** is stamped in `user_version`: raise it and bring older files up to it.
