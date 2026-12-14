# Pine Screener

The **Screener** tab runs one Pine indicator over every market of a watchlist and lists the values
it left on each market's last bar, one row per market, with TradingView's Pine Screener filters.
It is a singleton tab like the Portfolio (`TabContent::Screener`, persisted as the special kind
`screener`; an older build keeps the row as an unknown tab).

Scope of v1: **watchlists only** (no index or exchange source: `degenview-market` has no
constituents), no classic fundamentals screener, no quote columns (TradingView's Pine Screener has
none). Portfolio cards in a list are skipped: they are not markets.

## Where things live

| Layer | Path | What |
| --- | --- | --- |
| Pine | `pine/compiler/output_sites.rs` | A static pass over the program: every `plot*` / `alertcondition` call site, its literal `title` and `display`. The site numbers are the ones `PlotOutput.id` / `AlertEvent.site` carry at run time (a test compares them). The columns and the alert filters are known from this alone, before anything runs. |
| Pine | `pine/runtime/execution.rs` | `compile_runnable` + `ExecutionController::from_program`: a scan compiles the script once and builds a controller per market from the same `CompiledProgram`. |
| Model | `model/screener/` | `ScreenSpec` (what is kept), `Columns`, `Filter`, `Condition`, `Target`, `Row`, `visible` (filter then sort), `export` (CSV). Pure. |
| Host | `host/screener/` | `ScreenerHost` (state, persistence, save-as-watchlist, CSV), `script` (load and refuse a script), `scan` (the runner), `extract` (a row from a `VisualOutput`). |
| UI | `ui/screener/` | The tab: `bar`, `strip` (filter pills), `filters` (the editor popover), `table` (on `ui/kit/grid.rs`, shared with the Portfolio), `picker` (the indicator picker with `PickerPlace::Screener`), `states`. |

## The scan

- The engine is a chart's: `ExecutionController` over the market's newest `SCAN_BARS` (500, TradingView's)
  candles of the screen's timeframe (`model::screener::TIMEFRAMES`: 1, 5, 15, 30, 60, 120, 240 min, 1D, 1W, 1M),
  regular session, standard candles. `input.symbol`, `input.timeframe` and `input.time` stay at
  their defaults and are hidden in the inputs menu.
- **Never queue the whole list.** `scan::Scan` keeps at most `Lane::share()` fetches in flight per
  provider lane (`work_queue::lane_of_market`): 2 on the general workers (shared with every chart's
  candles), 1 on a single-worker lane. A fetch ends, the lane is released and the next market starts
  while the script of the first runs on `work_queue::SCRIPTS`. One `SeriesHold` lives for the whole
  scan, so markets that read the same `request.security` series fetch it once.
- Candles are read with `service::fetch_klines_unkept` (`cache::Keep::No`): a scan reads hundreds of
  series and would otherwise flush the 64-entry chart cache.
- A row is `Ready`, `Failed(RowError)` or `Waiting`. A run that failed, or whose `bar_count` is not
  the candle count, is an error row, never a partial one. Stopping drops everything still in
  flight; its answers are thrown away.
- Dropping a `Scan` cancels it (the controller's cancellation flag).

## Reading a row

Index `bar_count - 1` of each plot, only when the plot has a value for every bar (a plot whose call
skipped bars is empty: `—`). `output()` has applied the plot's `offset`, so a column shows what the
chart shows on the last bar. A row keeps the **last and the previous** value of every plot and of
open/high/low/close, which is all a filter ever reads: filters are evaluated client-side on the
stored rows, so changing one never rescans (a deliberate difference from TradingView, which rescans;
the result is the same). Markers (`plotshape`, `plotchar`) and arrows are 1/0, shown ✓ / —. An
`alertcondition` is on when an event of its site has `bar == bar_count - 1`.

Stale: the source, script, inputs, timeframe, a library (`LibraryRegistry::revision`) or the list's
markets changed since the scan. The rows stay, the strip says so, Scan is lit.

## Columns and `display`

The first 10 plots the script lets in (`display` has the `display.pine_screener` bit, `16`;
`display.all` is now `31`) are columns; a plot with `display.none` can be added by the user. Up to 10
`alertcondition`s start as filters (on). An untitled plot is "Plot N".

## Persistence

`screener.state` (a `ScreenSpec`: watchlist id, script id, timeframe, input overrides, filters,
columns, sort) is a device-local `setting`: script ids are per Mac and the scripts table does not
sync. A missing script shows "This indicator is not here" and Choose an Indicator. Results are in
memory only.

## Not verified against TradingView

The free account cannot scan, so these are inferred and kept in one place each:

- the forming bar's treatment (we run it as a realtime tick, as a chart does);
- `Above %` / `Below %` (above the target by at least that percent of it; needs a target other than Value);
- `Crosses` (`previous <= target && last > target`, up; the mirror, down; either for `Crosses`);
- a marker column's value (1/0);
- equality tolerance (1e-10);
- what a click on a row does (here: Enter or double-click opens the market in a tab; right-click menu).

## Out of scope for v1

Index and exchange sources; the classic fundamentals screener; an MCP tool to run a screen; the
≤40 `request.*` check; per-plot precision; several named screens; Add to Watchlist from a row.
