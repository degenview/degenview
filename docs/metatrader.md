# MetaTrader 5

`DataSource::MetaTrader` (slug `MT5`, MCP `metatrader`): the markets of the user's own broker, read
from the MetaTrader 5 terminal running on this computer. Windows only, off until turned on in
Settings ▸ MetaTrader 5. Reading prices and trading are separate switches. Sign in and manage the
terminal in MetaTrader. Nothing is downloaded up front.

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
| `src/ui/settings/metatrader.rs` | Settings ▸ MetaTrader 5; the Setup Assistant shares its switches |

`layout_tests.rs::metatrader_trades_only_through_reviewed_chart_tickets` keeps the crate and order
submissions behind the terminal adapter and chart ticket.

## Trade from a chart

1. Open MetaTrader 5 on Windows, sign in to a demo or live account with trading permission, and
   allow algorithmic trading in **Tools ▸ Options ▸ Expert Advisors**. Clear the option that disables
   automated trading through the external Python API.
2. In DegenView, open **Settings ▸ MetaTrader 5**. Enable **Read MetaTrader 5** and
   **Trade from MetaTrader 5 charts**. Setup Assistant offers the same switches.
3. Open the broker's symbol from the MetaTrader 5 source. Choose **Buy** or **Sell** in the header.
   Enter the volume in lots and choose **Review**. Check the account, symbol, side, volume and
   reference price. Select **Place Order** to submit the market order to MetaTrader.

The terminal checks the order and reports the result. A Buy or Sell may reduce or reverse a position
on a netting account. Use MetaTrader to manage open positions and stops. Replay and charts with
synthetic prices cannot send orders. A review expires after 30 seconds, on reconnect, or when the
selected terminal or trading setting changes. The adapter checks the signed-in account again before
sending. The reference price comes from the terminal and the execution price can differ.

The app records each send locally before calling the terminal and never retries it automatically.
If the terminal response is lost, check the account's orders and history in MetaTrader. The next
ticket shows the unresolved order and asks you to acknowledge that you checked it before placing
another order. This record stays on this computer across restarts.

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
([Push API](push-api.md)) is unchanged and existing sources keep working. Where the app reads the
terminal itself (Windows), Custom Sources no longer offers to add one.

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
