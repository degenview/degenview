# Indicator legend

Every indicator on a chart has a row naming it, on the price chart or at the top of its pane, as on
TradingView. Rows replaced the header's indicator chips
([issue 1054](https://github.com/degenview/degenview/issues/1054)).

## Where things are

| What | Where |
| --- | --- |
| What a row says (title, inputs, values, formats) | `model/chart/legend/` |
| Gathering both indicator systems into rows | `ui/chart/card/legend.rs` |
| Layout, painting, pointer and keyboard | `ui/chart/legend/` |
| The values line above the rows | `ui/chart/card/values_line.rs` |
| The `…` menu's entries | `model/chart/context` (`Target::Indicator`) |
| What controls ask the workspace | `ui/chart/indicator_action.rs`, `apply_indicator_action` |

## TradingView, as measured (web app, 2026-12-04)

- Rows 24px, 13px text, 4px in from the pane's edge, half-transparent background.
- Name and inputs in the scale's colour, each value in its plot's. The bar under the crosshair,
  else the last; no value reads `∅`.
- Under the pointer the values give way to a bordered pill: eye, gear, `{}`, bin, `…`, 28x22 each.
- A hidden indicator keeps its pane, a dimmed name and its crossed eye.
- The toggle under the price chart's rows folds the rows of every pane (seen with RSI in a pane,
  2026-12-20). Folded it shows how many rows the price chart has, only when more than one; with no
  price row there is no toggle and nothing stays folded. TradingView also gives another pane a
  toggle for two or more rows, which this app, one script to a pane, never has. Read from
  TradingView's `visibleDataSourceCount`, `showCollapserWithOneIndicator` and `onlyOneSourceShown`
  (2026-12-04).
- **This app differs on purpose:** the toggle folds the price chart's rows only, and every pane
  keeps its row. TradingView's folded pane is still named by the tags on its scale ("RSI",
  "RSI-based MA"). This app has no such tags, so its pane would draw plots with nothing to say what
  they are ([issue 1475](https://github.com/degenview/degenview/issues/1475)).

## What a row does

- Click selects (a script then shows its [points](interactive-inputs.md)), as a click on one of the
  indicator's lines does, and a selected indicator is drawn over the candles
  ([draw order](chart-canvas.md#the-price-charts-sources)); double click opens the
  settings (scripts, EMA). Tab reaches rows and buttons.
- Buttons: Hide/Show, Settings (scripts, EMA), Source code (saved scripts only), Remove, More.
  Where the row has no room, source, bin and gear go in that order (the menu offers them all), then
  the name is cut: nothing reaches past the plot.
- A right-click: Chart values, Bar change values, Indicator titles, Indicator inputs, Indicator
  values, Settings… (the chart settings' Status line page). The switches are the chart's own
  (`ChartCanvas::ohlc_readout` and `status_line`), so templates and layouts carry them.
  Inputs are nested under titles (`StatusItem::parent`): while titles are off, the inputs switch
  is greyed out in the menu and on the settings page, keeping its choice.
- `…`: Visual order (overlay scripts), EMA period, Source code, Reset points…, Pine
  logs, Hide/Show, Remove, Object tree, Settings….
- Rows take the pointer from the plot (no pan, no drawing, the crosshair stays where it was); the
  wheel still zooms. They answer nothing while a point or a bar is being picked, during Select
  portion, during a drag begun on the plot, or while a drawing or a measurement waits for its next
  point: that point can be placed on a row. A press belongs to what it was made on until it is let go
  (`PressClaim`).
- An open row keeps its buttons while the pointer is anywhere on its text or its pill. Each window
  remembers its own open rows: chart ids repeat across windows, which draw with one egui context.
- The price chart's rows that do not fit are left out. A pane always has its one row, with its
  values, however low it is: folded to its title strip it is compact, as TradingView's is, and it
  stays while the legend is folded.

## Values

Built-ins: volume, EMA, Bollinger basis/upper/lower; trend flips have none. Scripts: `plot()`,
`plotarrow()`, `plotcandle()` and `plotbar()` whose `display` includes the status line; a plot
switched off in Style is left out. `indicator(format, precision)` set the format (`ValueFormat`, in
`model/chart/value_format`); otherwise the price chart's format on the price chart and automatic
places in a pane. A pane's scale ticks and crosshair tag follow the same format: percent with a `%`
(two places unless `precision` says), volume compact (`precision` ignored), `precision` alone as
fixed places. As on TradingView (2026-12-04, built-in Volume and Volume Oscillator); there, percent
without `precision` takes the chart's precision, which here is always two. The format does not touch
the price chart's own scale. The title is `shorttitle`, else the
`indicator()` title. Inputs follow `input(display=…)`; bools and colours are listed only when asked.

The values line above the rows leaves out what a row says: the volume while the Volume row shows
its value, and scripts' own candles.

## State

`PersistedChart.legend_collapsed` (left out while rows show). Hiding a script keeps its pane from the
script's declaration, with no run: alerts and MCP are as before. A snapshot has the rows at rest,
without the toggle or the run's marks; frozen outputs freeze the scripts with them, so what is
hidden or changed afterwards does not reach the picture.

## Not done

- No click on a plotted line, no name or value tags on the price scale.
- No move-to-pane, merged panes or pin-to-scale.
- The menu has no add-alert, indicator-on-indicator, favorite, "About", visibility on intervals or
  copy entries.
- TradingView's per-indicator "Values/Inputs in status line" switches, the legend background opacity and
  the "Symbol title" and "Last day change values" switches are not there.
- Not probed on TradingView: script tables against the legend, whether `plotshape`/`plotchar` list
  values (they do not here), pane precision for low-priced markets, long rows on a narrow chart.
