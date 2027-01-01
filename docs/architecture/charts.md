# Charts, drawings, and replay

See [chart types](../chart-types.md), [chart canvas](../chart-canvas.md), and
[portfolio cards](../portfolio-cards.md) for feature rules.

## Scripts on a chart

`ChartCard` keeps the chart's `PineInstance`s and draws what they produced; it runs nothing. Each
frame it hands `host::pine::chart::ChartRuns` the bars it draws (the constructed ones for a
price-based type), and gets the styled outputs back in draw order; status, failures, logs and the
busy state are read from the same host. A snapshot reads the last outputs without starting a run.
Script alerts run over `subscription::ChartRun::feed`, given the card's `construction`.

## Canvas and templates

```text
Canvas controls → ChartAppearance.canvas → CanvasStyle::resolve → painters
                                      └→ model::chart::canvas geometry/ticks
Templates → ChartTemplateStore → ChartCard::apply_template
Apply to all → plan_apply_to_all → each chart's ChartCard
```

Canvas state is saved with charts/layouts and included in layout fingerprints. It is presentation
only: it cannot change candles, constructed bars, indicators, or Pine execution. Shared pure
geometry owns ticks, price range, visible window, and pane splits.

A template contains appearance only—type/settings, colors, and canvas. It excludes markets,
indicators, scripts, drawings, and alerts. `ChartCard::apply_template` preserves data and routes type
changes through `set_chart_type`.

## Drawings and undo

`Drawing` holds the brush and the ruler plus one `Shape` variant that
carries a typed `Geometry` for every newer tool, all with time+price anchors. The interactive layer
(`ui::drawing::layer`) is one controller driven by each tool's `Placement`; it reports
`DrawingCommand`s and never mutates drawings.

Inside the layer (`ui/drawing/layer/`) a frame is read in one order, in `DrawingLayer::update_pane`:
stale gestures are dropped, then the middle click, the Eraser, an inert cursor, the keys, the hover,
and the primary button's press, drag and click, the right-click and the pointer's move. What each
state of the pointer does is beside its state:

| Module | Holds |
|---|---|
| `draft.rs` | a drawing being placed (`Draft`), and turning it into a command |
| `drag.rs` | drags: `Edit` moves or reshapes, `marquee.rs` is the selection box |
| `select.rs` | a press and a click with the cursor in hand, the middle click |
| `erase.rs`, `measure.rs`, `nudge.rs`, `keys.rs` | the Eraser, Shift's measurement, the arrow keys, the other keys |
| `edit.rs` | what moving, reshaping, duplicating and vertex edits do to a drawing's anchors |
| `content.rs`, `text_edit.rs` | placing and replacing pictures and link cards; typing in place |
| `aim.rs` | where a point lands: bar, magnet, the shape Shift holds |
| `pick.rs` | the hit tests, in their order, and the cursor each part shows |
| `menu.rs`, `toolbar.rs`, `style_controls.rs` | the right-click menu as sections of rows, the floating toolbar; both pick an `Action`, which `actions.rs` carries out |
| `projection.rs`, `snap.rs`, `text.rs` | `Projection` between anchors and pixels, the magnet, measuring text |
| `shape.rs` | `Screen`, a drawing projected to the plot by `build`, which hands every `Geometry` to its family |
| `paint.rs`, `draw.rs` | the passes over a pane; the steps one drawing is painted in |

A `Screen` holds what any tool may have (lines, outlines, fills, labels, handles). What one family
alone has is in `Screen::own`: a table's cells, a note's popup, a line's angle and end prices, a
stroke's ink. Each family's geometry is in one module: `freehand_shapes.rs`, `figure_shapes.rs`
(rectangles, circles, paths, curves), `arrow_shapes.rs`, `note_shapes.rs`, `table_shapes.rs` and
those below.

Lines, channels and pitchforks are projected by
`drawing/layer/line_shapes.rs` from the pure `ui::drawing::geometry::line` and `model::drawings::regression`, and a
line's text is edited in place by `drawing/layer/text_edit.rs`. The chart patterns, Elliott waves
and cycles are projected by `drawing/layer/pattern_shapes.rs` from `model::{pattern, elliott,
cycle}` (pivots, ratios, degrees, repeats) and the pure `ui::drawing::geometry::pattern` (apex, arcs, sine);
see [chart patterns, Elliott waves and cycles](../pattern-tools.md). Positions, forecasts, the
bars pattern, ghost feed, sector, anchored VWAP, volume profiles and measurers are projected by
`forecast_shapes.rs` and `volume_shapes.rs` from `model::{position, volume_profile, ghost,
bars_pattern, measure}`; see [forecasting, volume and measurement tools](../forecast-tools.md). The
Fibonacci and Gann tools are projected by `fib_shapes.rs` and `gann_shapes.rs` from `model::{fib, gann,
fib_style}` and the pure `ui::drawing::geometry::fib` (sampled curves, annuli, fans); see [Fibonacci and Gann
tools](../fibonacci-gann-tools.md). See
[drawing tools](../drawing-tools.md). Rulers and crosshairs are transient.

`ChartWorkspace` keeps session-only per-workspace undo/redo entries containing one chart id and a
`Snapshot`: its complete pre-command drawing list, or its built-in indicators and scripts before a
removal. Undo restores only that chart. A batch that changes nothing is no step, and restyles in
quick succession merge into one. ⌘Z/⇧⌘Z are egui key events handled in
`ChartWorkspace::handle_keyboard` (there is no native Edit menu) and are skipped while a text field
has the keyboard.

## Context menus

A right-click on a chart is answered by the drawing's own menu or by the chart menu
(`model::chart::context` builds it from a click snapshot and the chart's facts,
`ui::chart::context_menu` draws it, `workspace/chart/context/mod.rs` owns the open menu and runs the chosen
command). The same module hosts Table view (`model::chart::table`, fed by the card from the bars it
draws), the Object Tree (`model::chart::object_tree`), the drawing clipboard (`model::chart::clipboard`),
the cursor time lock, and the alert lines (`model::alert::line`). See
[chart context menus](../chart-context-menu.md).

## Replay

`ReplayEngine` owns the workspace timestamp, playback step, and status. Charts retain immutable
canonical history and expose a binary-searched prefix through `displayed_candles`; persistence never
stores timeline position. The replay bar controls selection, transport, seek, speed, and interval.
Esc/Return to live cancel selection. Until granular replay fetching exists, each interval replays its
own bars.
