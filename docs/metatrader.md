# MetaTrader 5

`DataSource::MetaTrader` (slug `MT5`, MCP `metatrader`): the markets of the user's own broker, read
from the MetaTrader 5 terminal running on this computer: over its pipe on Windows, over its own MCP
server on macOS and Linux. Off until turned on in Settings ▸ MetaTrader 5. Read only: the app never launches the terminal, signs in, or places orders.
Nothing is downloaded up front.

## Parts

| Where | What |
| --- | --- |
| `crates/data/src/metatrader/` | `ServerClock`: the broker's server time rules and how they are found |
| `crates/market-core/src/market/metatrader.rs` | The symbols and clock the host publishes; `Kind` from a symbol's path |
| `crates/market-core/src/market/grammar/metatrader.rs` | Names kept as the broker writes them, case included |
| `crates/market/src/ports/terminal.rs` | The read-only `Terminal` port |
| `crates/market/src/metatrader/` | The venue: candles, search, quotes |
| `src/service/metatrader/` | The port's implementation: connection, symbol list, clock |
| `src/service/metatrader/terminal.rs` | Windows only, the only file that names the `metatrader5` crate |
| `src/service/metatrader/mcp/` | macOS and Linux: the terminal's MCP server |
| `src/ui/settings/metatrader.rs` | Settings ▸ MetaTrader 5; its switch is also the Setup Assistant step |

`layout_tests.rs::the_metatrader_terminal_is_only_read` fails if another file names the crate or if
this one gains a call that trades, signs in or launches.

## macOS and Linux: the MCP server

The terminal (build 6060 and newer) listens on `127.0.0.1:22346`, on by default, and wants the key
shown in Tools ▸ Options ▸ MCP. The key is kept in secure storage (`DataSecrets`, source
`metatrader`), given out for that address only, and never synced. `mcp/mod.rs` can name five tools
(terminal info, account, symbols, add to Market Watch, chart history); `layout_tests.rs` holds it to
that, because the same key lets its holder trade and write files. Where `mcp_trade_allowed` is true,
Settings says how to turn it off (Options ▸ AI Assistant ▸ Trading: Disabled).

Measured on macOS, build 6410, demo account (2026-12-28):

- History is asked by time range. A `limit` drops the forming bar, so none is sent, and the range is
  widened until it holds enough bars.
- At most 100,000 bars an answer, and nothing older than "Max bars in chart" (Options ▸ Charts).
- A history still downloading answers `ok: true` with its newest bars only, about 250 more every
  1.6 s. It is asked again while it grows, for 20 s at most.
- History the terminal has not downloaded answers `ok: false` after about 11 s and fills in over
  later requests.
- The symbol catalog stops at 4,096; Market Watch is read too. A symbol past the cap shows once the
  user adds it there.
- A hidden symbol has no data until added to Market Watch.
- Tool names differ between builds (`get_terminal_info`, `terminal_get_info`).

The [mt5-bridge](https://github.com/degenview/mt5-bridge) Expert Advisor stays offered on these
platforms: its token cannot trade.

## Loading

- A chart opens with 5,000 bars of its own timeframe (`DataSource::opening_candles`). Older pages
  come as it is scrolled back, 5,000 bars each (`history::page`; web providers keep 1,000: the
  terminal is on this computer and answers thousands of bars in a few hundred milliseconds).
  A refresh reads the newest bars only (the app's candle cache), once a second
  (`TERMINAL_REFRESH_INTERVAL`; a formula reading the terminal too). The watchlist, alerts and
  compared markets keep their global five seconds: the terminal has no push API, so every
  update is a read. Whether the terminal is connected to its broker is asked at most every five
  seconds while it was found connected (`ONLINE_HOLDS`), every time once it was found cut off: the
  question costs more than the bars.
- Timeframes the terminal has are read as they are; other lengths fold from them on the broker's
  clock.
- The terminal downloads history when it is first asked, before it answers, and answers nothing
  else meanwhile. Decades of weekly bars took a minute and a half on a demo account, so a request is
  waited for up to three minutes. No answer by then, or a pipe that stays busy, is `Error::Busy`;
  that and an empty answer are `ErrorKind::Downloading`, retried like any failed request.
- Asking for a symbol puts it in Market Watch. A preview (sparkline, picker detail) therefore reads
  only symbols already watched this run: candles through `KeptCandles`, the price through
  `QuoteSource::glances`. The picker says to add the market to see its price.
- The symbol list is kept in the cache store, so saved charts know their markets with the terminal
  closed. It is read again on every new connection.
- Requests run on their own worker lane: the terminal answers one question at a time. A search and a
  change of settings never wait for it: the search answers from the list known, and a connection in
  use is dropped by the next question. The settings page asks for the terminal's state one question at
  a time, so none queue up behind a download.

## Server clock

MetaTrader stamps bars in the broker's server time. `ServerClock::from_weeks` reads it from about
9,000 hourly bars of a currency pair: the forex week opens and closes at fixed times in New York, and
the weeks of March and November, when Europe and the US change their clocks on different dates, tell
which rule the broker follows. Where history does not say, a tick whose time advances gives the
offset; failing both, the New York close convention is used and Settings says the times may be off.
A clock found is believed for a week, or until the terminal reports another broker server, so a
connection does not read the history again. A clock chosen in Settings is left alone.

A changed clock makes every bar read on the old one wrong: the source's cached candles are dropped
and `custom::changes::version_of` moves, so open charts, scripts and alerts read again.

Scripts read the clock too: `syminfo.timezone` is its name (`MetaTrader/eu`), which the Pine
calendar functions take back (`timezone::resolve`, `metatrader::clock_named`). No zone database has
it, and a fixed offset would be wrong for half the year.

## What the terminal does not tell

- **Market hours.** A countdown shows only while the quote says the market trades; a tick older than
  ten minutes marks it closed. A watchlist row takes its chart's price only then too
  (`Chart::observation`), as for biquote.
- **Traded volume** for currencies. Volume is tick volume unless the setting is on and the symbol has
  reported traded volume.
- **Formulas** cannot name a symbol whose name holds an operator (`EURUSD+`).

## Measured (MetaQuotes demo, 2026-12-21)

13,087 symbols, listed in 0.4 s. Selecting a symbol took 1.4 ms. A symbol never opened answered on
the first request (the call waits): 5 to 10 s for daily bars at first, 0.5 to 1.8 s for 5,000
15-minute bars. A request before the first bar returns that bar alone, which ends the history. Weekly
bars open Sunday 00:00 server time, monthly bars on the 1st.

## The bridge

The push source for the [mt5-bridge](https://github.com/degenview/mt5-bridge) Expert Advisor
([Push API](push-api.md)) is unchanged and existing sources keep working. On Windows, where the app
reads the terminal over its pipe, Custom Sources no longer offers to add one.

## Opening a chart sooner

- **Show recent candles first** (Advanced, on by default): a chart holding no candles asks for 500,
  draws them, then asks for its 5,000 (`Bridge::chart_candles`). A small request is answered far
  sooner than a large one on a symbol the terminal has not loaded (measured: a daily chart 1.6 s
  against over a minute). Charts only: alerts, scripts on other markets and formulas read the whole.
- **Keep candles on this computer** (Advanced, off by default): `shelf.rs` keeps a chart's candles
  in the cache's `candles/` folder (capped, cleared with Settings ▸ Storage), per broker server,
  timeframe and volume kind, with the clock they were read with. They are shown before the terminal
  is asked and are not current: no alert reads them and no countdown runs on them.
- No page of older candles is fetched before the user scrolls there (`DataSource::reads_ahead`).
- The broker clock is read from history again only for another broker's server or after a week.
- A chart still waiting after a question has been out for 3 s says the terminal is downloading.
