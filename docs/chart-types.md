# Chart types

How a chart draws its price data, how the price-based types construct their own bars, and what
Pine scripts, indicators, alerts, strategies, replay and drawings see on each. This is the
reference for `degenview_bars::kind`, `degenview_bars::synthetic`, `model::chart::look`, `ui::chart::series` and
the chart-type parts of the Pine engine.

## Real data, chart bars, script visuals

```text
Provider candles (canonical, never modified)
        │
        ├── standard types ───────────────────────────────▶ drawn as they are
        │                                                    (scripts read the real OHLC)
        └── price-based types ── degenview_bars::synthetic ──▶ chart bars ──▶ renderer
                                                            │
                                                            └──▶ indicators, Pine scripts,
                                                                 script alerts, request.security

Pine visuals (plotcandle, plotbar, barcolor, plots …) are layers of their own on top of either.
```

* **Canonical candles** are what the provider returned, merged with live updates. Nothing writes
  constructed values back to them or to the caches; switching type never touches the fetch.
* **Chart bars** are the candles for every standard type, and the constructed bars for a
  price-based one. `ChartCard::body` computes them once per change (`constructed_series`) and
  everything on the chart — the price scale, built-in indicators, Pine scripts, the crosshair,
  drawings' time index — reads them. The market's own last price is still the solid tag on the
  price axis; a price-based chart's own last close is a dashed line with an outlined tag.
* The chart type is stored in `ChartAppearance::style` (`ChartStyle`), so it is saved with the
  chart, with saved layouts and in the layout fingerprint, with no second persistence path. Every
  type keeps its own settings. Rows without it read as plain candles.

## Colours

Each type has its own up/down colours (candles: up/down body, border and wick; bars, columns,
Kagi, P&F: up/down; Baseline: its two lines; HLC Area: its high and low lines). The chart's saved bullish/bearish
palette is no longer edited anywhere for these charts: it is only what an unset colour follows, so
charts saved with custom colours look the same and the wells show them. What the chart draws beside
its bars (volume bars, the last-price tag, trend-flip markers) follows the up/down colours of the
type being painted (`ChartStyle::up_down`), falling back to the saved palette. That type is the
frame's, passed to `ChartCard::bar_colors`, never one kept from a frame on screen: a snapshot may be
of a chart that was never shown. What is drawn in a bar's colour alone
(the last-price line and tag, volume bars, trend-flip markers, a market drawn as a line, the values
line and tooltip, the legend, the header's change) has to be seen where it is drawn, and bodies may
be the colour of the backdrop, outlined. So `bar_colors` takes what the mark stands on: a colour
under `MIN_TEXT_CONTRAST` against it gives way to the bar's border, then its wick, then the text's
colour. A translucent backdrop is judged by what it makes of the chart surface. A script's
`barcolor()` is kept as the script says. The last-price tag and
the crosshair readout pick the side the way the candle itself does (`BarColors::of`: the
close against the previous close or the open, per `ChartStyle::colors_by_previous_close`); volume
bars stay green when the close is at or above the open, TradingView's volume default. A market drawn as a line
(prediction markets, CoinMarketCap) has no chart types and keeps its two "Line up / Line down" wells.
The preview under the Style picker draws the selected type with the chart's own painter code over
sample prices (a price-based type's box/reversal/range size is replaced by one that suits them).

## The types

| Type | Group | Data class | Scripts see | Settings |
|---|---|---|---|---|
| Candles | Standard | standard OHLC | real OHLC | body/border/wick on-off and colours, colour by previous close |
| Hollow Candles | Standard | standard OHLC | real OHLC | colours, body/border/wick |
| Bars | Standard | standard OHLC | real OHLC | thin, tick on/off, colours, colour by previous close |
| High-Low Bars | Standard | standard OHLC | real OHLC | colours, labels |
| Volume Candles | Standard | standard OHLC | real OHLC | candle settings; slot width follows volume ([below](#volume-candles-widths)) |
| Line / Line with Markers / Step Line | Lines & Areas | standard line | real OHLC | source, colour, width, dash, marker size |
| Area | Lines & Areas | standard line | real OHLC | source, line, fill at the line and at the foot |
| HLC Area | Lines & Areas | standard line | real OHLC | high, low, close line colours, fill above and below the close line |
| Baseline | Lines & Areas | standard line | real OHLC | source, base level (% of height), line and fill colours |
| Columns | Lines & Areas | standard line | real OHLC | source, up/down colours, colour by previous value |
| Heikin Ashi | Price-based | constructed | HA OHLC | candle settings |
| Renko | Price-based | constructed | brick OHLC | box size (traditional / ATR / %), source, wicks, candle settings |
| Line Break | Price-based | constructed | line OHLC | number of lines, candle settings |
| Kagi | Price-based | constructed | segment OHLC | reversal (traditional / ATR / %), source, colours, width |
| Point & Figure | Price-based | constructed | column OHLC | box size, reversal boxes, source, colours, outlines |
| Range | Price-based | constructed | range-bar OHLC | range (traditional / ATR / %), candles or bars |

HLC Area draws the high line (the up colour), the low line (the down colour) and a grey close line
between them. The band between high and close is filled with the up colour and the band between close
and low with the down colour, each at 18 % opacity unless a fill colour is set. This follows
TradingView's look as seen on a screenshot; its exact colours and opacity are not documented, so they
are this app's choice.

Switching Candles ⇄ Line ⇄ Bars never changes what scripts and indicators receive. Switching to or
from a price-based type rebuilds them against the other series. A source that draws a line
(prediction markets, CoinMarketCap indices) keeps its line and the toolbar's chart-type button is disabled; Volume Candles
is unavailable on a source that reports no volume, with the reason in the menu. A saved type the
source cannot show falls back to candles on screen and is kept for when it can.

## Bar widths

Measured on TradingView's canvas (BTCUSDT, 1h and 1D, 2x display). A bar's width depends only on
its slot, never on the timeframe, and has no upper limit.

* **Candles** (`series::candle_half_width`): the body takes `1 - 0.2 * atan(slot - 4) / (pi / 2)`
  of the slot (slot in points, 4 at least), so nearly all of a narrow slot and about four fifths of
  a wide one, rounded down to whole pixels.
* **Columns** (`series::snap_column`): volume bars, the Columns chart type and a script's
  `plot.style_columns` fill the slot, one point apart.
* Bricks keep their own share of the slot (0.92 at most), also without a limit.
  They, OHLC and HLC bars and `plot.style_histogram` were not compared with TradingView; neither was
  a 1x display.

## Volume Candles widths

Volume Candles stretch the time axis, as TradingView's do: slots touch, a busy bar takes a wide one
and a quiet bar a narrow one. Measured on TradingView's own chart (BINANCE:BTCUSDT 15m, 1h and 1D),
the slot of a bar is

    ordinary slot × log2(max(1.8, 2 × volume / M))

where `M` is the mean volume of the newest 300 bars (loading older history leaves it alone) and the
ordinary slot is what every bar takes on other chart types. Space before the first bar and past the
newest keeps the ordinary width. The candle in a slot follows the Candles rule above, and everything
else on the chart (volume bars, indicators, scripts, drawings, crosshair, time axis) stands on the
same slots. Bars without volume fall back to even slots.

`viewport::BarWidths` holds the widths and `viewport::zoom::Slots` is the one mapping between bars
and pixels; nothing else works out a bar's x. The viewport holds two measures: `visible` counts
ordinary slot widths ("units") across the plot and `right_offset` counts bars, so a plot shows more
or fewer bars than `visible`. `viewport::BarAxis` is the one place they are turned into each other;
pan and zoom limits, Scroll to bar, the Screenshot Studio's framing and linked charts' time ranges
all go through it. Never add or subtract `visible` and a bar count directly. The chart card builds
the width table once per series and shares it (`card/width_cache.rs`).

Not verified, or not done:

* the time labels are spaced for the narrowest slot, so they can be sparser than TradingView's;
* older history is asked for by the bar count the plot would hold in even slots.

## Candle geometry

The width rule above serves the chart's candles, a script's `plotcandle()`
and the drawing tools' ghost and bars-pattern candles. `series::snap_candle` (columns) and
`series::snap_rows` (rows) lay every one of them on whole physical pixels, so all three painters agree:

* **Rows.** Body top and bottom and the wick ends round to a pixel; a body is at least one pixel
  tall (a doji stays visible) and the wick ends on the body's own rows, so no seam shows where they
  meet and edges do not shimmer while autoscale moves.
* **Columns.** The wick sits on a whole pixel and the body has the wick's parity, centred on it.
  A body is at most one pixel less than its slot (never narrower than the wick), so neighbours keep
  a gap even though each centre is snapped on its own.
* **Dense charts.** Bars whose wicks snap to the same pixel column (a slot under one pixel, as when
  the whole history is in view) are painted once: highest high, lowest low, and the open, close and
  look of the last bar. Candles, Hollow, Volume, Heikin Ashi, Range and bricks all go through this;
  a frame never paints more than a few shapes per pixel column of the plot.

## Construction rules

Builders live in `crates/bars/src/synthetic/` and are pure and deterministic. They read the candles oldest
first and return bars with their own indexing; one candle can make several bars or none. Each bar
records the source candles it came from (`first_source`..`last_source`), the time it is dated by
(see *Bar times*) and the close time of the last, whether it is confirmed, and its shape (`Ohlc`,
`Kagi`, `Column`).
The prefix property holds for every builder and is tested: a prefix of the candles gives a prefix
of the bars, which is what makes replay safe and realtime updates well-defined.

Candles do not record the order prices traded in, so "high/low" sources read a rising candle as
open → low → high → close and a falling one as open → high → low → close. **No tick-level parity
is claimed for any type.**

* **Heikin Ashi.** `close = (o+h+l+c)/4`, `open = (prev open + prev close)/2`, first bar
  `(o+c)/2` (the Pine documentation's own `ticker.heikinashi` example), `high/low` widened to the
  body. Computed over every loaded candle, never from the visible edge.
* **Renko.** A brick forms when price travels a full box past the last brick's close (same
  direction) or past its open (reversal, i.e. two boxes from the close). A candle can run several
  bricks. Size: traditional amount, ATR(n) of the whole series as of the newest candle, or a
  percentage of the newest close (every percentage size, never finer than a ten-thousandth of the
  series' whole range: a spread can stand near zero today and far from it yesterday). Source: close, or the candle's path. Wicks reach the extremes of
  the candles since the previous brick. The first brick is measured from the first price read.
* **Line Break.** Continue when a close passes the last line's end; reverse when it passes the
  whole run of the last *n* lines (three by default), opening the reversal line at the last line's
  open. At most one line per candle.
* **Kagi.** One vertical segment per swing; it reverses when price retraces the reversal amount
  from the segment's end. Thick while breaking the previous peak, thin while breaking the previous
  trough, switching mid-segment at that level.
* **Point & Figure.** Boxes `floor(price/size)`; an X column extends into higher boxes, an O column
  into lower ones; a column reverses after `reversal` boxes against it and the new column starts one
  box in. Each column holds as many candles as it took.
* **Range.** A bar closes when its high-to-low span reaches the range, at `low + range` (up) or
  `high - range` (down); the next bar opens there. The bar short of the range is the live bar.

Confirmed vs live: a bar made while its candle is still forming is unconfirmed, and so is anything
that can still grow (the last Kagi segment, the last P&F column, a Range bar short of its range).
The renderer fades unconfirmed bars; scripts see the last one as the realtime bar (its close time
is `UNCONFIRMED_CLOSE_TIME`). Unconfirmed bars are never persisted; they are rebuilt from candles.

Bar times follow TradingView (checked on AAPL daily bars, 2026-12-19). A Renko brick or Line Break
line exists only once complete and is dated by the candle that completes it. A bar that is shown
while it grows (Kagi segment, Point & Figure column) is dated by the candle that starts it; Range
bars follow the same rule, which was not verified against TradingView. A script needs strictly
increasing times, but several bricks can come from one candle, so a bar whose time would not
increase is nudged one millisecond. That stays inside the candle's own interval and is only an
ordering key; the true source candles are in the bar's source range. A Renko script's `time` is its
candle's open (a stock's day opens with its session, not at the midnight it is stamped with) plus
that place, and its `time_close` a millisecond before the next brick's `time`, `na` for the forming
brick (measured on AAPL daily bricks, 2026-12-24). That a newest brick whose candle has closed reads
`na` too, until another follows, is this app's choice. The other price-based types were not measured:
their `time` is the stamp and `time_close` the end of the candle that dates the bar. A script's
`timeframe.in_seconds()` is the market candles' length (`ExecutionController::with_bar_seconds`),
not read off the bricks' times.

### Where TradingView's rules are undocumented

These are the textbook rules or this app's own choice, not verified against TradingView; none
claims identity:

* the grid alignment of the first Renko brick and the first Kagi / P&F column;
* the ATR box size: this app fixes it from the newest candle, so a new candle can re-size the whole
  series (it is rebuilt, it never mixes sizes);
* where a Line Break reversal line opens;
* Step Line: the value holds until the next bar, then jumps;
* Hollow Candles: equal to the open counts as "above" (hollow), equal to the previous close as
  "above" (green);
* range sizes are in price units, since candles carry no tick size;
* Renko projection bricks, Range phantom bars and tick/trade-based reconstruction are not
  implemented (providers here serve candles, not trades).

## Pine

* `chart.is_standard` is true for every standard type (the script sees real OHLC however it is
  drawn); `chart.is_heikinashi/renko/kagi/linebreak/pnf/range` are true for their type only.
* `open/high/low/close`, history (`close[1]`), `bar_index`, `ta.*` and user-defined series all run
  over the chart bars: `ta.sma(close, 20)` on Renko averages 20 bricks. Changing only a type's
  looks (colours, widths, markers, base level) never reruns a script; changing the type or what
  the bars are built from does.
* `ticker.heikinashi/renko/kagi/linebreak/pointfigure` return the symbol with the construction
  attached (`BINANCE:BTCUSDT@renko(atr,14,false,close)`); the security provider splits it, fetches
  the real candles and builds the bars with the same builders. On a price-based chart, a plain
  `syminfo.tickerid` in `request.security` goes to the provider too, so it returns the real market
  data. Builders given arguments they cannot use return `na`. `ticker.range` does not exist in Pine.
* `plotcandle()` and `plotbar()` are the script's own layers, drawn as candles / OHLC bars on every
  chart type. Values are not changed; contradictory highs and lows are widened to include the open
  and close at draw time (TradingView's exact normalisation is undocumented). `na` in any of the
  four skips the bar. `color`/`wickcolor`/`bordercolor` may vary per bar; `show_last`,
  `editable = false` and `force_overlay` are honoured. A candle output has Body, Wick and Border
  rows in the Style tab, a bar one colour row.
* `barcolor()` colours the main series of the chart from any script (a pane script too), never
  changes values, and `na` leaves the bar alone. Within one script the last call that sets a bar's
  colour wins; between scripts the first in the chart's list wins (the order scripts are applied
  and listed in Scripts). `offset` and `show_last` are applied. The script's colour wins over the
  chart type's own colours for a candle's body and wick (a hollow candle's outline too, and bars)
  and never overwrites the saved palette. A filled candle keeps its usual border colour: this is
  inferred from a TradingView chart where a script dims the bodies and the outlines stay, not from
  documentation.
* Layering: an overlay script's plots and drawings sit behind the candles unless it declares
  `behind_chart = false` (Pine's default, v5 and v6). "Visual order" in the script's context menu
  overrides either way and is saved per applied script. Tables and strategy trade markers always
  stay in front. Hover and selection lift a source: see
  [Chart canvas](chart-canvas.md#the-price-charts-sources).
* `force_overlay` on `plot`, `plotshape`, `plotchar`, `plotarrow`, `plotcandle`, `plotbar`,
  `line.new`, `label.new`, `box.new`, `table.new` and `polyline.new` sends that visual to the main
  chart from a script with its own pane; the main chart's scale includes it. A forced drawing leaves
  the pane (it no longer counts in the pane's scale or hover), and `*.copy` keeps the flag. A
  `fill()` between two forced plots goes with them; a `fill()` between a forced plot and a pane
  plot stays in the pane, where the forced plot is not drawn. A `linefill.new` (no parameter of its
  own) goes with its lines when both are forced; with one forced line it stays in the pane, where it
  is not drawn because that line left.
* Style overrides are scoped to one applied script's outputs; two instances of a script never
  share them.

## Strategies, alerts, paper trading, replay, drawings

* **Strategies** on a price-based chart fill at that chart's constructed prices, which no market
  traded at. The report says so (`StrategyReport::chart`, `pine_report::synthetic_fill_notice`).
  TradingView's "standard OHLC fills" option is not implemented. Paper trading never reads the chart
  bars: its reference prices and fills use the market's.
* **Script alerts** run over the same bars as the chart (`ChartRun::feed` of `ChartCard::construction`), and a change of
  chart type or construction starts them over silently (like a change of source or inputs).
  **Price alerts** are untouched: they watch the market's quotes.
* **Replay** builds from the candles up to the replay position only; rewinding rebuilds from the
  shorter prefix. No future threshold is computed and then hidden.
* **Pagination / warm-up:** constructions run over everything loaded (Heikin Ashi recursion, ATR
  box size, Kagi/Line Break/P&F state). Older history changes the earliest bars slightly, as on
  TradingView; the chart never starts a construction at the visible left edge.
* **Position and forecast drawings** judge whether the price reached a level on the market's
  candles, never the constructed bars ([Forecasting, volume and measurement tools](forecast-tools.md)).
* **Drawings** keep their time/price anchors and are never rewritten by a type change. On a
  price-based chart they sit where the constructed bars around that time are (anchors outside the
  bars extrapolate at the bars' average spacing); price-only levels are unaffected. Switching back
  restores the exact original placement.
* **Crosshair:** standard types read O/H/L/C(/Vol); constructed bars name themselves (Brick,
  Heikin Ashi, Kagi segment from/to and thickness, P&F column from/to and box count), the source
  candles, whether the bar is live, and the market's last price apart; script candles/bars add
  their own OHLC rows.

## Performance

Rebuilding every price-based series from 5 000 hourly candles in a release build
(`cargo test --release -- --ignored --nocapture construction_cost`): Heikin Ashi ≈ 53 µs, Renko ≈ 67 µs,
Line Break ≈ 62 µs, Kagi ≈ 55 µs, Point & Figure ≈ 51 µs, Range ≈ 190 µs. A rebuild happens when
the candles or the construction change (once per realtime tick at worst), never per paint and
never for a restyle. Rendering is limited to the visible bars.

## Testing and visual checks

Builders, look rules, geometry, the Pine semantics (`pine/tests/chart_type.rs`), alerts, replay
prefixes, persistence and the headless painters are unit-tested. Every type was drawn by eye in a
release build, in light and dark, over live Binance candles with a throwaway data folder, including
indicators, a `barcolor()` pane script and a `plotcandle()` overlay on Renko and Heikin Ashi. The
chart-type menu and the Appearance settings page are covered headlessly (they open and lay out for
every type and source) but were **not looked at**: driving the window with synthetic clicks was not
reliable here. **No side-by-side comparison with TradingView was possible**, so geometry, spacing
and the undocumented rules above are unverified against it; fixtures for them need TradingView
reference data.
