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
3. Open the broker's symbol from the MetaTrader 5 source. In the active chart's trading strip,
   open the lot menu next to **Sell** and **Buy**. Pick a preset such as **0.01** or **0.05**, or
   enter a custom volume and select **Apply**. The selection is kept for that chart, symbol and
   terminal account during the session.
4. Select **Buy** or **Sell**. DegenView checks the broker's minimum, maximum and lot increment
   before showing the order for confirmation.
   Check the account, symbol, side, volume and
   reference price. Select **Place Order** to submit the market order to MetaTrader.

**Confirm position actions** in **Settings ▸ MetaTrader 5** is on by default. Turn it off to
skip the final review for market and pending orders, full position closes, and adding, moving or
removing SL or TP on open positions. With confirmations off, **Buy** and **Sell** use the lot
volume shown in the strip and submit the order after validation. Account checks and
unresolved-order safeguards still apply.

The terminal checks the order and reports the result. A Buy or Sell may reduce or reverse a position
on a netting account. Replay and charts with synthetic prices cannot send orders. A review expires
after 30 seconds, on reconnect, or when the
selected terminal or trading setting changes. The adapter checks the signed-in account again before
sending. The reference price comes from the terminal and the execution price can differ.

The app records each send locally before calling the terminal and never retries it automatically.
If the terminal response is lost, check the account's orders and history in MetaTrader. The next
ticket shows the unresolved order and asks you to acknowledge that you checked it before placing
another order. This record stays on this computer across restarts.

### Account report

Click **Bal.** in the trading strip to see the account's balance, equity, floating P&L and a
summary of open positions. In **History**, choose 7, 14, 21 or 30 days and **All symbols** or one
symbol. Both filters apply to the statistics, chart and tables. The cumulative
P&L line and drawdown use the net amounts on the terminal's trade executions, including execution
costs. Win rate and profit factor use closing executions. Deposits, withdrawals and past
unrealized P&L are outside this history.

**Positions** groups executions by the broker's position ID, including partial closes. Net P&L
uses only the selected period and includes the costs the broker reported on those executions.
**First entry** shows the first fill of the original opening order when it is in the shared
30-day cache. **Last exit** shows the latest closing execution in the selected period. The
entry or exit is blank when the corresponding execution is unavailable. **Export CSV…** saves
the selected **Executions** or **Positions** table with the active period and symbol filters.
The CSV includes UTC timestamps and the account currency. The filters apply to the report
history, so **Close All** continues to act on open positions across the account.

The report and chart markers share the same in-memory archive. Opening the report can start the
normal history refresh when chart marks are off. Both views share the worker, refresh interval
and incremental overlap. The report uses the existing account snapshot for balances and positions
and closes if the terminal switches accounts.

**Close All** reviews the open positions across the signed-in account. Confirm the account and
position count to send a market close for each reviewed ticket. The action always asks for
confirmation. It stops if the account or a reviewed position changes, a request fails or its
result is unknown, or a position only closes partially. The result shows the number of positions
confirmed closed. Pending entry orders stay working.

### Edit Stop Loss and Take Profit on the chart

The chart shows **Entry**, **SL** and **TP** for open positions with the same symbol, including
positions opened in MetaTrader. The label identifies the position by its ticket and shows its volume.

- Drag **+SL** or **+TP** beside the entry label to add a level. Drag an existing **SL** or **TP**
  label to move it. The drop uses the symbol's price step and opens a review with the old and new
  prices at the same precision as the chart label. While dragging, the chart shows the proposed
  price and its distance from that ticket's entry in MT5 points, when the symbol reports a point
  size. The preview also shows the price-based risk-to-reward ratio when the stop is on the loss
  side of entry and the target is on the profit side. The drag guide and shading disappear on release. The proposed level stays at the dropped
  price in gray through review and submission, until the chart receives fresh broker data.
  Cancelling or failing the change restores the last reported level, if any. **Esc**, releasing outside the plot or a change to the selected ticket cancels
  the drag.
- Click **Apply** in the review to request the change. DegenView checks the position and account again
  and sends one protection request that carries the other level forward. The chart shows the actual
  level after the terminal reports it and keeps the other positions visible during the refresh.
  If the response is lost, check the indicated ticket in
  MetaTrader before acknowledging the unresolved request.
- Select **×** on **Entry** to review a market close for the full position volume. Select **×** on
  **SL** or **TP** to review removing just that level. A partial close keeps the remaining lot
  volume on the chart after the terminal reports the fill. The close notification shows the
  realized result in the account currency when MT5 has reported the closing deals. It includes
  the charges and swap on those deals.
- The entry label shows side, lots and floating P&L from the terminal. Hover it for the entry price
  and ticket. **SL** and **TP** show an estimate, marked **≈**,
  for a fill at that price in the account currency. Estimates exclude fees, swap and slippage.
  Click an **SL** or **TP** label to inspect its entry price, level price, distance in points and
  price-based risk-to-reward ratio when available. This detail is read-only.

Right-click the plot at a price to open Buy Limit, Sell Limit, Buy Stop or Sell Stop with that
price and 0.01 lots. Set any initial SL or TP and review the order before sending. The ticket shows
GTC or Day according to the symbol's allowed expiration modes. Drag a working order to change its
entry price. The proposed price stays visible in gray until MT5 reports the updated order. When
**Confirm trade actions** is on, the change opens a review before it is sent. Select **×** to cancel.

For a working **Buy Limit** or **Sell Limit**, click the order label to type a new entry price.
Drag **+SL** or **+TP** beside the label to set a level, or drag its dashed **Limit SL** or
**Limit TP** line label to move it. Select **×** on a level to review removing that level.
The preview measures from the limit order's entry price. Click a **Limit SL** or **Limit TP** label
for the same read-only entry price, level price, points and risk-to-reward details.
Review the old and new values before applying the edit to the same ticket. The rest of the order's
terms, including its expiration, carry forward.

Turn on **Show trade history** in **Settings ▸ MetaTrader 5** to plot buy and sell executions
reported by the signed-in account over the last 30 days. Dashed lines link entries to their
matched exits on charts for the same symbol. This setting starts off and reads history even
when chart trading is disabled.

While a MetaTrader chart is visible, DegenView polls the desktop terminal for positions and
pending orders every second. It publishes the book before calculating SL/TP estimates and retries
a busy connection after 250 ms. Trades from another device appear after the desktop terminal
receives them. Old data is dimmed and its actions are paused. Replay, synthetic charts and
accounts without trading permission cannot edit live orders. Shared snapshots exclude live levels.

Above the active MetaTrader chart, **Balance** shows the account balance and **Floating P&L**
shows the terminal's current result for the entire account, in the account currency. A stale mark
identifies the last reported figures when the connection is interrupted.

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
