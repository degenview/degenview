# Chart canvas and chart templates

Reference for Chart Settings ▸ **Canvas**, the chart appearance templates, and how they are
built. Companion to [chart-types.md](chart-types.md) (Appearance ▸ chart types).

The model is `src/model/chart/canvas/mod.rs` (`ChartCanvas`, kept in `ChartAppearance::canvas`), the
painting is `src/ui/chart/canvas.rs` and `ChartCard::body`, the page is
`src/ui/chart/settings/canvas.rs`, and templates are `src/model/chart/template/mod.rs`,
`src/store/chart/template/mod.rs` and `src/ui/chart/settings/templates/mod.rs`.

## What is verified against TradingView, and what is not

Checked against TradingView's own pages (Supercharts configuration guide, the Charting Library
chart-overrides and watermark pages, and the "apply the same settings to all charts" article):

| Behaviour | Source |
| --- | --- |
| Canvas has Chart basic styles, Scales, Buttons and Margins sections | Supercharts guide |
| Background is solid or gradient | Supercharts guide; overrides `backgroundType` |
| Vertical and horizontal grid lines each have a colour and opacity | Supercharts guide |
| The pane separator is only shown once an indicator pane exists | Supercharts guide |
| Crosshair has colour, opacity, thickness and style | Supercharts guide; overrides `crosshair.*` |
| The watermark shows the symbol and the interval; it has colour and opacity | Supercharts guide; watermark page (symbol, description, interval) |
| Scales have text size, text colour and line colour | Supercharts guide; overrides `scalesProperties` |
| Navigation buttons: zoom in/out, scroll left/right, reset view | Supercharts guide |
| Pane buttons: move up/down, collapse, maximize, remove | Supercharts guide |
| Dragging the line above a pane resizes it; the pane above (or the main chart) gives up what it gains | TradingView behaviour; the exact grab width and minimum heights are ours |
| Top and bottom margins are percentages | overrides `topMargin`/`bottomMargin` |
| Settings are per chart, and "Apply to all" copies one chart's to the rest of the layout | apply-to-all article |

Not stated by TradingView's documentation, so **inferred**, not claimed as TradingView-exact:

- The defaults: top margin 10 %, bottom 8 %, right margin 10 bars, crosshair dashed, buttons
  "visible on mouse over". They match what the TradingView UI ships with as far as is known;
  there is no authoritative source.
- The default colours: candles up `#089981`, down `#F23645`; background `#1A1A1A` on dark and white
  on light (`theme::chart_surface`, only what a canvas leaves unset; the app's own `surface` is
  unchanged). Candles sampled from a screenshot of TradingView's dark chart (logged out, 2026-12-02), within anti-aliasing. That chart was pure black; `#1A1A1A` is the default chosen for dark by the user, greyer than it. The light theme is recalled, not measured.
  A saved chart or template keeps the colours it stored. Only the grid and scale lines of Default
  Dark and Default Light follow the preset when it changes (`template::with_current_lines`): a chart
  holds them because applying a preset copies it, not because anyone picked them. A chart with one of
  the three coloured by hand keeps them all.
- The option names "Always visible / Visible on mouse over / Never visible" and their meaning.
- The scale text sizes (10, 11, 12, 13, 14, 16, 18 pt) and the margin limits (a margin is at most
  45 %, both together at most 80 %; right margin at most 200 bars).
- A "Replay mode" watermark. TradingView's pages only describe symbol, description and interval
  visibility; DegenView adds "Replay mode" (shown only while a replay runs, hidden otherwise).
- Which of the three line styles each setting offers.

## Settings

Every colour is optional: unset follows the app theme (the swatch shows what it follows), picked
stays put through a theme change until **Reset** hands it back. The picker's alpha is the
opacity. Every row writes straight into the chart, which repaints at once.

Candle colours work the same way (`ChartAppearance::bullish`/`bearish`, `None` = the theme's).
Builds before themes wrote both on every chart, so a stored factory colour (`#089981`,
`#F23645`) reads as "the theme's" unless the row says `keep_factory`, which a preset that fixes
those colours writes.

- **Background.** Solid, or a vertical gradient (top and bottom). Both fill the plot, its scales
  and every script pane in one rectangle, so there is no seam between them. A gradient is one
  four-vertex mesh the GPU interpolates: no texture to rebuild, exact at any size or display
  scale. The solid colour and the two stops are each remembered while the other mode is on. The
  default gradient bottom is the chart surface leaning towards the accent. Pine's
  `chart.bg_color` reads this backdrop (the chart's own, else the theme's; the middle of a
  gradient, as TradingView returns it) and `chart.fg_color` the text colour that reads best on it.
- **Vertical / horizontal grid lines.** On/off, colour (with opacity) and solid/dashed/dotted.
  The horizontal lines stand on the price axis' labels and the vertical lines on the time axis'
  labels: one tick list each, from `degenview_chart_core::axis::{price, time}` (below). The
  grid is drawn from the scale and never feeds back into it. Each script pane has its own price grid
  on its own scale and shares the vertical one. The built-in themes keep it faint, the horizontal
  lines at 1.16:1 to 1.34:1 against the chart's background and the vertical ones at 65 % of that
  strength: the bars are what a chart shows.
- **Axis labels, as TradingView's** (measured on its live chart, 2026-12-02; the crate
  `degenview-chart-core` is pure arithmetic and runs anywhere, a browser included):
  - *Time axis.* The axis runs on past the newest bar: panned into the empty space, the slots
    there carry the times of the bars to come, by the series' own `Calendar` (a stock skips nights,
    weekends and the NYSE's holidays, a Tiingo currency pair the weekend, a Yahoo future or grain
    the hours it is shut, as their `Grid` says, so corn's slot after 14:00 New York is 20:00
    and gold has none at 17:00), and are weighed,
    labelled, given grid lines and named by the crosshair like any bar. A series with no `Calendar`
    (a price-based chart, a line chart, Oanda with its weekend closure) has an axis that ends at
    its newest bar. Checked against live
    TradingView (2026-12-03: BTCUSDT 1m to 1W, AAPL 5m to 1M, OANDA:EURUSD 15m to 1M): the same
    future bar times, and the same labels at TradingView's default view. Which labels fit depends
    on how many future bars are weighed: TradingView adds them as it is scrolled, we weigh a step
    of 256 at least, so far into the empty space a label can differ (seen on AAPL 5m and EURUSD
    15m, one each). Two differences are of stocks: TradingView's own holiday list ends with 2027,
    and it stamps a future week or month at its first trading day where we keep the Monday or the
    1st, as our providers' bars do.
    Every bar is weighed by the biggest calendar unit that changed since the bar
    before it, in the chart's time zone: year 70, month 60, ISO week 50, day 40, then the roundest
    hour boundary it crossed (30, 31 for a multiple of 3, 32 for a multiple of 6) or minute boundary
    (20, 21 for a multiple of 5, 22 for :30). A label says `HH:MM` (with seconds under a minute), a
    day of the month, a month name (`ui::chart::card::time_axis` takes it from `i18n::datetime`) or
    a year; **never a weekday**, and a daily, weekly or monthly chart has no `HH:MM`. The app's date
    format does not change these marks; its time format changes the clock marks. Labels are
    picked from the heaviest level down: a lighter mark is kept only if it touches no mark already
    kept (padding 5/14 of the font, at least 50/14 wide), and a level that loses more than its share
    of marks is dropped with everything lighter (so zoomed out you read months, then years, never an
    overlap). Days spaced under 230 pt apart need no hours between them. The labels of the
    heaviest weight on screen are **bold**, the others regular. The app's font has no bold face, so
    a bold label is drawn twice, one device pixel apart (`price_text::faux_bold_offset`), and measured that much wider. The bars are weighed once per set
    of bars (`TimeAxisCache`) and the labels picked once per zoom.
  - *Price axis.* Labels are at least 2.5 font sizes apart (`CanvasStyle::price_label_gap`). The
    step is the smallest of three ladders (10, 5, 4, 2.5, 2, 1 × 10ⁿ above 1; 0.5, 0.2, 0.1, 0.05…
    below, never 0.25) that is not under what that distance is worth in prices; a logarithmic
    scale works it out again after every label, so labels crowd toward the low prices. The **round
    labels are bold**: those on a coarser grid (350 and 300 at a step of 10, every fifth at a step
    of 1), none when there are seven labels or fewer. Percent and Indexed read to two decimals.
    A label is drawn whole or not at all: one that would hang over the plot's top or foot waits for
    the scale to move.
  - Verified against TradingView: the label selection on 1h and daily bars at six and five zoom
    levels (`crates/chart-core/tests/tradingview_time_axis.rs`), the bar weights on every timeframe
    from 1 minute to 1 month (0 differences), and ten price ranges (`price_axis/tests.rs`).
    Not verified: seconds charts' weights, pre- and post-market bars, a 12-hour clock, and
    TradingView's fade when labels change.
- **Pane separators.** The line above each script pane: on/off, colour, thickness, style. Shown
  only when the chart has a pane; with none, the row says so. The line is also the handle that
  resizes the pane below it (see Panes). With no colour picked it is `CanvasStyle::hairline`, the
  same step off the backdrop whether that is the theme's or the chart's own.
- **Crosshair.** Colour, opacity, thickness (1–4 pt) and style. The vertical line runs through the
  price chart and on through every pane; the horizontal line and price tag are drawn on every chart
  of a grid at the shared price on its own scale (a value in a script pane belongs to the chart
  under the pointer). It is drawn above the series, the scripts and the drawings. Restyling does
  not move it. (The crosshair's vertical line stands in the middle of the bar slot under the pointer; only its horizontal line follows the pointer freely.)
- **Status line.** The switches live on their own page: Chart values, Bar change values, and the
  legend's titles, inputs and values (see [Indicator legend](indicator-legend.md)).
- **Chart values.** On/off for the values line under the header (`card/values_line.rs`): one row, as
  TradingView's status line, with open, high, low, close and volume, `Mkt`, constructed-bar and
  script-candle values where they apply. It names the bar under the crosshair (a linked chart's too),
  or else the last bar, also while that is panned out of view. Under a cursor with no readout
  (Demonstration, Eraser) it stays on the last bar. It never wraps: what does not fit is left out
  from the end, a constructed bar's source candles first. On by default (`ohlc_readout`); the
  crosshair itself does not depend on it. A pane maximized over the price chart hides it. Snapshots
  contain it, naming the last bar. TradingView measures: 24px row, 13px text, a half-transparent
  patch of the chart's background (probed 2026-12-04). **Different here:** TradingView writes the
  values in the bar's colour; ours are gray, and only the change in the header is green or red.
- **Scale price chart only.** What the automatic price range fits: off, everything drawn on the price
  scale including overlay scripts; on, the candles and compared markets alone, scripts far from the
  price being drawn off the scale (`scale_chart_only`; [what the range fits](price-scale.md#what-the-automatic-range-fits)).
  Per chart, in the Scales section of this page and in the price axis' right-click menu. Off by
  default; written only when set.
- **Last price label / Last price line.** On/off for the last price's tag on the price axis and for
  its dotted line across the plot (`last_price_label`, `last_price_line`), apart from each other, as
  TradingView's *Symbol last price label* and line. A price-based chart's own last close, the dashed
  line and outlined tag, goes with them. The countdown stays without the label, alone in the tag, and
  the "D" of a late market stays beside whatever the tag holds. Hiding the label does not change the
  axis's width, and an extended-hours price keeps its own tag and line. Per chart, in the Scales
  section of this page and in the price axis' right-click menu, under *Labels* and *Lines* as in
  TradingView. On by default; written only when off.
- **High and low.** The highest and lowest prices of the bars in view, as TradingView's *High and
  low price labels* and *High and low price lines*: a tag on the price axis for each, with *High* or
  *Low* beside it, and a dotted line across the plot (`high_low_label`, `high_low_line`). The tags
  are placed with the other axis tags, clear of the last price's. In the price axis' right-click
  menu under *Labels* and *Lines*, and in the Scales section of this page. Off by default.
  They are the bars' wick prices on every chart type, as measured on TradingView's Line chart, and
  the automatic scale takes them in while either switch is on (`ChartCard::high_low`). A chart of
  several outcomes marks the highest and lowest across its lines.
- **Color and thickness of a price mark.** The last price and the high and low each have one colour,
  for line and tag alike as on TradingView, and a line thickness of 1–4 pt (`last_price_style`,
  `high_low_style`). Unpicked, the last price follows the price change (its swatch is split between
  the rising and falling colours) and the high and low are gray; TradingView's default for those is
  blue, which the app does not use. The styles are saved apart from the switches, which stay plain
  booleans that older builds read; written only when changed.
- **Countdown to bar close.** On/off for the time the forming bar has left, a second row inside the
  main series' last-price tag (the only row where the label is off) on the price axis ([the countdown](#countdown-to-bar-close) below).
  Per chart, in the Scales section of this page and in the price axis' right-click menu. On by
  default (TradingView's Supercharts default could not be established: its charting library's is
  off, the chart the page was checked on had it on). Persisted in the canvas, so templates and
  layouts carry it; a row with the setting on is written without the key, so a build that predates
  it reads and writes the row unchanged.
- **Watermark.** Hidden, Symbol (market and timeframe, with the source) or Replay mode. Centred in
  the plot, sized to the plot (at most 72 pt, never above 70 % of its width or 24 % of its height
  for the title) and left out when it would be under 16 pt. It is painted behind everything the
  chart draws and takes no input.
- **Scales.** Text size, text colour, and the lines beside the axes. The built-in themes have no
  such lines, as on TradingView: their `ChartScaleLine` is see-through. The Lines switch draws them as
  a hairline or hides them, and the swatch beside it sets their colour. It saves nothing of its own:
  a see-through `line_color` is no lines. The axes are set in the app's font (Inter),
  12 pt by default: smaller, its glyphs crowd on a display of one pixel per point, and a canvas saved
  before the default moved keeps the size it stored. The size drives both axes (the time axis is
  one point smaller), the price axis' width, the time axis' height, the price tag height and the
  label spacing, so the geometry follows the font. It does not touch menus or Pine tables.
  The price axis is as wide as the widest label that stays on it (grid ticks, the last price's and
  compared lines' tags and every script pane's ticks, measured by `ChartCard::body` before the plot is laid out), plus a
  margin, rounded up to 4 pt (`canvas::axis_width`) and never under 44 pt scaled by the text size. Every label, and the text
  of every tag, starts 11 pt into the axis (`price_text::label_left`), so the numbers stand in one
  column whatever their length. Inter's digits differ in width, so every width and tick
  spacing is measured with each digit written as the widest (`price_text::widest_digits`): it depends
  on a label's shape, not its digits, and a live price does not move the plot. The countdown is not
  measured at all (see [the countdown](#countdown-to-bar-close)), and neither is what the crosshair
  could read: a tag longer than the axis holds reaches left over the plot (`price_text::axis_tag`,
  shared by every tag on the axis).
  Only the visible range counts, so an old high out of view does not widen it. The width changes
  by a step when the range crosses a digit boundary. The 44 pt floor and the 4 pt step are
  inferred, not taken from TradingView.
- **Buttons.** Navigation (the middle of the foot of the lowest pane, as on TradingView: zoom in,
  zoom out, scroll left, scroll right, reset view; the scroll-to-latest button is at its right end)
  and Pane (top-right of each script pane: move up/down, collapse/expand, maximize/restore,
  remove). Each is Always, On hover or Never. Pine tables pin to corners at the same inset, so a
  group gives way: navigation moves along the foot to the nearest place 6 pt clear of every table
  and of the [DegenView mark](#degenview-mark) (`Written::brand_mark`), a pane's group left along
  its top (never over the pane's title). With no clear place it stays home: a script never takes
  the controls away, and navigation is then painted over the table. Tables keep TradingView's
  place; what TradingView's own buttons do over a table is not checked. TradingView's group
  stands about 20 px right of the plot's middle (measured 2026-12-17); ours is on the middle.
  The group fades; it counts as hovered while the pointer is over it, so it does not vanish under
  the pointer. The fade state is kept per window, since chart ids repeat across windows. A collapsed or
  maximized pane keeps its buttons, they are its way back. Hiding them never disables the wheel,
  trackpad, drag or keyboard: the buttons drive the same viewport. The card's own buttons (its
  corner's star, grip and cross, and the price scale's) are not part of this setting: they come up
  with the pointer ([Charts](agent-guides/charts.md#the-header-over-the-plot)).
- **Margins.** Top and bottom are a percentage of the plot's height kept free above the highest
  and below the lowest price, applied in log space on a log scale. Right is a number of bars.
  Fields keep what you type until you leave them or press Return, then clamp to their range (the
  vertical pair may not leave less than a fifth of the height; the other field's room is the
  bound). Unit steppers apply at once.

### The right margin

The plot always has `visible + reserved` equal slots (`model::chart::canvas::visible_window`), where
`reserved` is the larger of the right margin and what an overlay script reserves. At rest the
newest bar is `reserved` slots from the right edge. Scrolling back by `n` bars fills those slots
with the bars that follow, so the bar spacing never changes as you scroll or at the moment the
last bar leaves the margin. Changing it fetches nothing and does not touch Pine's bar indexing
(the run's visible range is margin-independent), and a price-based chart uses its own bars as
slots.

What an overlay script reserves is the farthest slot its bar-anchored drawings reach past the last
bar, capped at 20 slots (`ui::pine::geometry::MAXIMUM_FUTURE_BARS`, the fewest candles a chart
shows), so one line drawn hundreds of bars ahead never leaves the candles less than half the plot.
The cap is one number at every zoom: the zoom gestures count on the reserved slots staying put while
the number of candles changes. (A Screenshot Studio picture reserves none: see [Screenshot
snapshots](snapshots.md).) Pan right to see the rest: the pan goes on until two bars are left (see
[Chart navigation](chart-navigation.md)); what lies farther than that needs a zoom out.

### Script ranges follow the bars on screen

The price axis and every script pane fit their range to the script bars the plot shows, wherever
the chart is scrolled (`ui::pine::geometry::VisibleBars`: count, `tail` newer bars off the right
edge, and the empty slots on screen past the newest bar). Series values and drawings (boxes, lines,
labels, polylines) outside those bars add nothing. A pane is drawn across the whole plot, margin
included, so a drawing in the empty slots on screen counts for the pane as for the main chart. A
box that extends, or a horizontal line that does, runs the plot's width: it counts when it crosses
the bars shown (a line's `extend.left` runs past its first point and `extend.right` past its
second, so one written right to left swaps sides) (measured on TradingView, which widens its axis for both). A sloped line counts by
its anchors alone, extended or not: TradingView does not widen the axis for the price it reaches
far from them, at any slope, and a vertical line never extends. The live chart, the
Screenshot Studio, Select portion and the MCP snapshot all read this through
`ChartCard::extent_of`, which sizes the reserved slots first and then lays the bars out again in
the plot they make. Not counted: the quad of a linefill, which is drawn but adds no price of its
own.

### Room for script markers

The price axis and every script pane keep room past their values for the markers on bars in view,
as large as the largest on each side asks (`marker_room` in `ui::pine::geometry`, measured on
TradingView). Room that does not fit is cut on both sides in proportion, to `MARKER_ROOM_SHARE` of
what the margins leave (in a pane, its padding). A marker that still does not fit is not moved: it
stands at its distance and is cut. `location.top` and `bottom` add nothing.

A `label.new` bubble on a bar in view asks for room too, at a price or off its bar (`label_room`,
measured): its size in points (8, 10, 12, 18, 24, or the number given) and a twenty-fourth, a
quarter of the bar spacing for `size.auto`, above for `label_down` and `lower_*`, below for
`label_up` and `upper_*`, both for `left`, `right` and `center`; bare text and the shape styles ask
for none. Beside markers the larger counts on each side. A `yloc` label past the newest bar has
no candle to hang from, is not drawn and asks for nothing.

In a script pane, what hangs off a bar (`abovebar` and `belowbar` markers, `yloc` labels,
`plotarrow`) stands at the chart bar's high or low, read on the pane's own scale, and the scale
stretches to hold those prices (`pane_domain`, `bar_anchors`), as on TradingView: an RSI pane with
`belowbar` signals flattens its line. A label whose bar is not on screen is not drawn.

### Overlays on `scale.none`

An overlay declared `indicator(..., overlay = true, scale = scale.none)` leaves the price axis
alone: `overlay_extent` takes none of its values, hlines or drawings (it still asks for its
`future_bars`). What it sends to the chart with `force_overlay = true` is split off as for a pane
script (`split_forced_overlays`) and is on the price scale, which reaches it (as on TradingView). The renderer maps it on a hidden scale of its own, `own_scale` in
`ui/chart/card/scripts.rs`: `pane_value_range` over the same `VisibleBars` the panes use (so it
reaches `location.absolute` markers and the plots a `fill()` spans, hidden ones included, and no
chart price), widened by the chart's own top and bottom margins, with room for its
`location.absolute` markers and its labels at a price, and laid across the band the price scale uses (below the
header). It is linear whatever the price axis is (Percent, Log), ignores a manual price range, and
nothing on screen reads it: no axis labels, no last-value tag. Each overlay's `PineLayer` gets its
own `y_for` for the values the script wrote (plots, drawings, `yloc.price`, `location.absolute`),
and keeps `price_y`, the chart's price transform, for what hangs off a candle (`yloc.abovebar` /
`belowbar`, `location.abovebar` / `belowbar`, `plotarrow`) and for strategy trades, so a 0-100
oscillator's markers still sit at a 60,000 candle's high. The two are the same closure everywhere
but on `scale.none`. Labels, boxes, lines and their hover targets agree. The values tooltip and the Table
view list the values as they are (`ValueKind::Plain` in the table). `scale.left` and `scale.right`
are still warned about (`PINE7001`: one value axis), and so is `scale.none` on a script with its
own pane, which TradingView only allows with `overlay = true`.

Measured on TradingView: the hidden scale leaves the chart's margins and stays linear under a
logarithmic price axis, and a pane reaches `location.absolute` markers and hidden-plot fills.

Measured on TradingView: its price axis stretches to an overlay's `location.absolute` markers and
to the plots a `fill()` spans even when they are `display.none`, and even when the fill's colour
is `na` and nothing is painted; hidden plots without a fill leave it alone. The price axis here does the same, and so do panes and the hidden scale (the hidden scale
is inferred).

### Panes

Pane order is the order of the scripts on the chart (`PineInstance` list), so moving a pane
reorders that list and there is no second representation. Collapse and dragged height are the
instance's pane layout (`PineInstance::pane`, a `PaneLayout`, stored as its `pane_collapsed` and
`pane_share` fields and saved with the chart; the script still runs). Maximize is view state and is
not saved. Remove is the same removal as Scripts ▸ Remove from Chart. Layout is
`model::chart::canvas::split_panes`: an expanded pane has the height it was dragged to
(`PaneLayout::share`, a fraction of the chart's height), or else its
part of the default 30 % of the height divided by the number of expanded panes; a collapsed one is a 24 pt strip, and a
maximized pane takes everything but the strips and what the main area keeps: the header, drawn over
the card's top, and the time axis under it. The price chart then has no height, so it draws nothing
but that time axis and takes no input. A pane with room only for its strip, folded or squeezed
beside a maximized one, draws its name and nothing of its chart (`scripts::shows_values`). The main chart takes what the panes leave and keeps at least 90 pt (60 % of a
very short chart). Every expanded pane, dragged or not, keeps at least 48 pt, enough for its plot
and its buttons; a chart without room for that gives its panes less, never under 24 pt (the
buttons' height) while their strips fit, and the main chart yields last. What the panes want beyond those floors is cut
back in proportion. `pane_limits` holds these numbers for the split and for the drag alike.

Dragging the line above a pane (`card/pane_divider.rs`, 3 pt either side, resize cursor) moves
height between the two panes it separates, as in TradingView: the pane below gains what the nearest
expanded pane above it (or the main chart) loses, so the other panes and, between two panes, the
main chart keep their size. Neither goes under the floors above. The first drag saves
the heights of every expanded pane; a pane added later takes the default share and the main chart
gives it the room, one removed gives its room back to the main chart. A height follows its script
when panes are moved. Undo and redo of a script change (`workspace::undo`) restore which scripts are
on the chart but keep each script's `pane` as it is now; a script that comes back after a removal has the layout it
was removed with. Collapsed panes and a maximized pane have no line to drag. The drag is
measured from the split it began on (`model::chart::canvas::drag_divider`), so rounding never
accumulates, and every height is a difference of rounded edges, so a pane the drag does not touch
never moves. A drag ends when the chart's panes or height change under it. The line takes the
pointer whatever tool is armed (Zoom In included), as the pane buttons do, but a workspace mode that
owns the whole chart (Select portion, a replay start or Pine Logs range pick) sees no line: no resize
pointer and no drag. There is no double-click reset.

The built-in indicators (volume, EMA, Bollinger, trend flips) are drawn inside the price plot, not in
panes, so they have no pane buttons. RSI is not one of them: it is the bundled Pine indicator `rsi`,
in a pane like MACD (see [Indicator catalog](indicator-picker.md)).

The volume bars follow the candles' bullish and bearish colours until Settings ▸ Indicators gives
them their own (`IndicatorConfig::volume_up` / `volume_down`, `None` = follow, painted at
`VOLUME_FOLLOW_ALPHA` when following). "Color based on previous close" (`volume_by_previous_close`)
colours a bar by its close against the previous bar's close, not against its own open, as the
candles' switch of the same name does. TradingView's volume has the same two colours and the
same switch; it is not compared bar by bar.

## The colour picker

Every swatch (`kit::color_well`) opens `ui/kit/color_picker/mod.rs`, one picker drawn with the painter in
the app's own style, so it is identical on macOS, Windows and Linux (no egui stock picker, and no
native `NSColorPanel`: no crate wraps the three platforms' dialogs, and Windows' has no opacity).
It has a saturation/brightness square, hue and opacity sliders (opacity only where the setting
has any), a hex field (`#RRGGBB`, `#RRGGBBAA`) and an opacity percent field, the macOS system
colours and the last ten picked (kept with egui's persisted memory). Hue, saturation and
brightness are plain HSV of the sRGB bytes, so halfway across the square is halfway on screen. The
hue is remembered while the popup is open, so dragging through black or grey does not lose it.
Controls take the arrow keys (Shift for ten times the step) and carry accessibility labels.
Not offered: an eyedropper and a numeric RGB/HSB mode.

## Layering

Back to front: backdrop → grid → watermark → script backgrounds → the price chart's sources →
strategy trades → drawings → event markers → [DegenView mark, when the price chart is the lowest pane] → replay
overlay → last-price tag → time axis → price labels, which keep clear of the tags → script panes
([DegenView mark] in the lowest one) and their separators → crosshair → paper-trading markers → navigation buttons.

### The price chart's sources

`ui/chart/card/source_order.rs`. TradingView's order, back to front: volume → scripts behind the
chart (the one applied last furthest back) → built-in indicators → compared markets → candles (or
line) → scripts in front of the chart. Two things move a source over all the others, the candles
included:

* **Selected**: the indicator selected from its legend row, or by a click on one of its lines or
  marks (on the price chart or in its own pane).
* **Hovered** (over a selected one): whatever the pointer rests on. A source stays up while the
  pointer is still on it, and while a drag started on it lasts. Nothing is lifted under an armed
  drawing tool, over a drawing, over the legend, or by hovering a legend row.

What can be hit is what is painted (`indicator_hit.rs`): lines, marks, labels and plot columns,
with a few pixels of room; fills, backgrounds, band interiors and tables are not targets. The
candles get almost no room, or they would take every line running beside them.

Read from TradingView's web chart (2026-12-10): built-in studies and v5 and v6 `indicator()` and
`strategy()` overlays sit under the main series unless `behind_chart = false`; a `force_overlay`
plot of a pane script sits over it; hovering a study or the candles lifts it; hovering a legend row
does not. **Different here:** TradingView marks a selected study with dots along its lines.

Script label and table-cell tooltips are not a layer: the live chart asks egui for one over the
hovered label or cell after the tables are drawn (see the Pine guide), and a snapshot has none.
A snapshot lifts nothing.

## DegenView mark

`ui::chart::brand_mark`. The app icon in a circle, in the bottom-left
corner of the lowest pane, as TradingView puts its logo. Measured on the live TradingView chart
(2026-12-17): the logo is the last thing painted on the pane's background canvas, so it stands over
the grid, the volume, the bars and every indicator line of that pane; drawings, the crosshair, the
legend and the header are on the canvas above it. Ours floats over the drawings and the event
markers as well, so nothing hides it or moves it. A chart with panes under the price chart carries
it in the lowest one only, where the navigation buttons also stand (`FrameLayout::mark_pane`, `foot`: the last pane that shows values, not a title
strip); otherwise it is in the price chart, on the plot's foot, with the navigation group on the
same row, in the middle of the foot. Event markers never lift either: the mark and the group stay
at the foot whatever markers stand there, and are painted over them.

- **Look.** 20 pt, 8 pt from the pane's left and bottom edges (under the header's logo), 62 % of its
  colour, on a thin ring of the chart's background that parts it from the bars. The icon's texture is
  uploaded once per context (`icon_texture`). It has no name beside it: only the Styled look's title
  strip writes that.
- **Room.** Not drawn in a pane shorter than three marks (the legend row stands at the pane's top)
  or too narrow for the icon.
- **No setting.** It is not a template field and is never saved. A
  snapshot in the Chart look carries it like the live chart. The Styled look leaves it out
  (`Restyle::hide_brand_mark`): its title strip holds the mark, and the Include toggle for it must
  turn the only one off.

## Countdown to bar close

`model::chart::countdown` (pure, given the time) and `ChartCard::draw_last_price`.

- **What it counts to.** The close of the bar that holds *now* on the bucket grid every source cuts
  its candles on (`bucket::next_bucket_start_ms`), not the newest candle's open plus a length, so it
  rolls over to the next bar by itself while the next candle is still on its way and nothing is made
  up. While the newest candle is the forming bar its own `close_time` must be where the grid puts it
  (within a second), else the countdown is hidden: provider and grid disagree. It is a function of the
  clock alone (a missed frame, sleep, or a clock set back change nothing but the instant asked).
  The grid is the market's (`DataSource::market_grid`), so a Yahoo future or currency pair is cut on
  its forex trading day (17:00 New York). A bar stops trading where its market last shuts within it
  (`DataSource::bar_end_ms`, from the contract's `Hours`), which is the bucket's end only for a
  market that trades up to it: a week or month ends with its last trading day (Friday 17:00; a
  grain's, 14:20), a day with the market's last session, and a grain's hour that begins at 14:00 at
  14:20. A US or Toronto stock, ETF or index is cut on the session its chart shows
  (`Chart::shown_session`: regular, extended, 24 hours or 23 hours; a day or longer is the regular
  session's): its bars are counted from that session's open (`Grid::UsEquities`, `UsExtended`,
  `Us24h`, `Us23h`, `Toronto`, `CboeFull`), the last one of a session ends at its close (13:00 on a
  half day, 17:00 in the post market of one), a day ends at the close and a week or month at the close
  of its last trading day (Thursday's in a week with Good Friday: `Grid::session_end_ms`). Not
  measured against TradingView. An Indian share or index (`schedule::NSE`) counts to the close of its
  bar or 15:30 in Mumbai, whichever comes first (`Schedule::last_close_ms`), a week or month to the
  last weekday close in it. Its holidays are not kept, so for a bar of a day or shorter the newest
  candle must be of the current trading day (`counts_down_from_todays_candle`); Yahoo sends none on a
  holiday.
- **When it is hidden**, rather than mislead: the setting is off; the type is price-based (Renko,
  Kagi, Line Break, Point & Figure, Range: `ChartType::is_time_based`; Heikin Ashi counts down with
  its candle); the market has no clock-cut bars (`DataSource::counts_down_bars_of`: not line charts,
  CoinGecko, nor a stock whose exchange's hours are not kept (a European or Saudi listing, a
  Vietnamese or Russian share), an option, nor a formula of stocks; a Yahoo future or currency pair,
  and a share, ETF or index of the US and Toronto exchanges, are the exceptions, their hours being
  known, as are India's); the source publishes no hours and its latest quote does not say the
  market is trading (`DataSource::counts_down_only_while_said_open`: biquote;
  `workspace::chart::market_state` asks those charts' quotes, and only one that reads `Live`
  counts, so a closed or unanswered market has no countdown, from the poll after it shuts); the
  market is shut (`DataSource::trades_at`: a pair from Friday 17:00 to Sunday 17:00 New York, a
  future that and its daily hour from 17:00 to 18:00, a grain that and from 08:45 to 09:30 and from
  14:20 to 20:00; no holidays; a stock outside the session its chart shows, on a weekend and on its
  exchange's holidays, the evening before a holiday included for a session that opens the evening
  before: `Grid::is_trading`); a replay cuts the chart
  (`cut_ms`);
  nothing is loaded for the timeframe (`Chart::data_timeframe`); or data has not arrived for three
  refresh intervals of the source (arrival of a refresh or the live feed, not of a trade, so a
  quiet market is not a dead one; a failed refresh alone does not hide it). Both are recorded by
  `Chart::note_arrival`, which a refresh and an accepted live bar call alike, so a chart the socket
  keeps current counts down while its REST answer is slow or failing.
- **Text** (`countdown::format`): `MM:SS` under an hour, `HH:MM:SS` under a day, `4d 3h` from a day
  (hours rounded up), never negative.
- **Tag.** The price row stays on the price line; the countdown is a second row of the same filled
  tag, in the same size as the price, a line (1.2 × the price size) under it, or over it where the
  plot ends too soon for the row. Both rows start at the left edge the axis labels have, as
  TradingView lays them out (measured on its canvas: equal glyph heights, rows 14 CSS px
  apart, left-aligned). The text is black on the greens and light fills and white on the reds and
  dark ones (`on_color`, shared with the other axis tags), since white on the green is hard to read.
  Under a price the countdown is written at three quarters of that ink's strength.
  Comparison-overlay tags keep clear of the whole tag (`TagBand`): the room they have is the plot
  less the tag, each keeps its side, and one its side has no room for goes to the other, so the
  plot's edge never pushes a tag back over the countdown. The axis is
  sized by its prices alone: a countdown longer than they are (`HH:MM:SS`) takes the tag left over
  the plot, with the delay mark and the overlay tags drawn in the plot keeping clear of it, so the
  countdown never changes the axis's width. The tag is measured with each digit written as the
  widest, so its edge holds still as the digits change.
- **Frame.** The workspace resolves it once per frame (`Chart::bar_countdown`, one clock reading for
  all charts) and pushes it into the card (`ChartCard::set_countdown`), like the replay cutoff. The
  card never reads the clock; the Pine Studio preview has no data age and shows none. A repaint is
  asked only at the next change of the text (`Countdown::next_repaint`), by drawn charts only.
  Nothing is stored, fetched, recomputed or marked dirty by a tick.
- **Snapshots** include it, frozen at the capture (`ChartParts::countdown`, resolved once in
  `chart_parts`), so previews and exports of one capture agree.

Checked on TradingView (BTCUSDT, 2026-11-25): the toggle is *Labels ▸ Countdown to bar close* in the
price scale's right-click menu; a 5m bar read `01:57`, a 1D bar `02:36:39`, a 1W bar `4d 3h` and a
1M bar `5d 3h`; replay (1D) shows no countdown. Its support page lists the types above, delayed data
and a market that is not trading as reasons to show none. **Inferred, not verified:** seconds count
down to `00:00` (floor); where the price sits relative to the price line (here on it, the
countdown below); its place above the price near the plot's bottom; Heikin Ashi; what TradingView shows in the instant a bar has
closed and the next has not arrived (here the next bar's count); the intraday replay (paid plan).

## Templates

A template is a named, frozen copy of a chart's `ChartAppearance`: chart type and every type's
settings, colours and the canvas. It holds no symbol, source, timeframe, data, indicators, Pine
instances or inputs, alerts, drawings, paper positions, replay position, geometry or chart id
(a test checks the stored keys). The price axis' decimals are not applied: they follow the
market, not the look.

- **Menu** (chart settings, beside the Reset button of Appearance and Canvas): Save current settings as template…, the apply scope
  (*Apply appearance and canvas* / *Apply colors and canvas only*), My templates, Presets,
  Manage Templates…, Apply current settings to all charts…, Reset chart appearance to defaults….
- **Saving under a saved template's name** (ignoring case) asks whether to replace it. Replace keeps
  its id and name, so new charts that start from it follow, takes the chart's look, and takes the
  description only if one was typed. A preset's name is refused.
- **Colors and canvas only** is DegenView's own addition. It keeps the target's chart type and
  what its bars are built from (brick/reversal/range sizes and sources, line count), checked
  against `Construction::of` for every type, so its data does not move.
- **Applying** goes through `ChartCard::apply_template`; a different chart type goes through
  `set_chart_type`, which resets the scroll and rebuilds the constructed bars exactly as the
  toolbar's chart-type menu does. Nothing is replaced wholesale, so scripts, indicators, drawings and alerts
  stay.
- **Presets** (Default Dark, Default Light, Minimal, High Contrast, Presentation) are built from
  code, never stored, cannot be changed and can be duplicated into editable templates.
- **Manage**: apply, duplicate (`<name> copy`, numbered), rename (with description), update from
  this chart (asks first, never silent), delete (asks first), created/updated time.
- **New charts** start from the app's own look, which follows the app theme, or from one template
  chosen with the star on its row in Manage (a preset can be chosen; the star on that row again
  goes back to the app's look). The choice is the setting `chart.defaultTemplate`, an id (`0` or no
  setting is the app's look), so updating or renaming the template changes what new charts get, and
  deleting it forgets the choice. It applies where a chart is added (Add Chart, ⌘K, a
  watchlist row, MCP `add_chart`, a new tab), through `ChartWorkspace::new_chart`, with the same
  rule as Apply to all: a market that cannot draw the template's chart type, or is drawn as a
  line, takes its colors and canvas only (`scope_for_new_chart`). Charts that already exist, saved
  layouts and duplicated charts keep their own look, and *Reset chart appearance* still returns to
  the app's own defaults. A Mac that has the choice but not yet the template (iCloud) starts
  charts from the app's look until it arrives.
  The Pine Studio preview chart follows the same choice (`PreviewState::follow_default_look`, colours
  and canvas only: it keeps its own chart type) and restyles when the choice or the template changes.
- **Names** are trimmed, 1–48 characters, no control characters, unique ignoring case (presets
  included); descriptions are up to 200 characters.
- **Storage**: the `chart_template` document table (`id/position/payload`). The sheet reads it
  when it opens; every change re-reads the table first, validates, then writes in one
  transaction, so two open sheets cannot overwrite each other. A row this version cannot decode
  stops all writes to the table and the sheet says so; presets keep working and the row is left
  alone. Nothing is read from the database while painting.
- **Apply to all** (`ChartWorkspace::apply_appearance_to_all`) plans every chart first
  (`plan_apply_to_all`), then applies. It restyles the other charts of that workspace only (not
  other workspaces or saved layouts) and reports how many. A chart whose market cannot draw the
  look's chart type keeps its own type and takes colours and canvas (counted in the message); a
  market drawn as a line has no types and is not counted.
- **Reset**: *Reset Canvas to Defaults* (Canvas page) puts the canvas back and leaves colours and
  the chart type alone. *Reset chart appearance* (Templates menu) resets the type and its
  settings, colours and canvas; it keeps indicators, scripts, drawings and the axis decimals.

## Known differences from TradingView

- No per-pane background, grid or scale text settings; one canvas serves every pane.
- The crosshair has none of TradingView's Magnet modes: its horizontal line never snaps to a
  bar's prices.
- The watermark has no separate symbol/description/interval toggles or custom text.
- Only solid/dashed/dotted line styles (TradingView's library has more).
- Charts are per-chart settings only; there is no document-wide "apply to every window".
- The crosshair's price pill and a drawing's price tag paint over the last-price tag, countdown
  row included, as they do over the price alone.
- No countdown for the stocks of other exchanges (European, Saudi, Vietnamese, Russian), options,
  formulas of stocks and Oanda's currencies (no weekend known), and none for CoinGecko. A stock's
  count follows the clock its data has reached (`market_time_ms`), so Alpaca's extended, 24 hour
  and 23 hour charts, whose candles are taken as a quarter hour late, count 15 minutes behind
  the wall clock whatever the account's plan. Days off that an exchange calls once are not known.
  Not compared against TradingView for stocks.
- Not visually compared against TradingView side by side (no reference available offline); the
  rows above say which rules are documented and which are inferred.
