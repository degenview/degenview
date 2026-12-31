# Chart guidance

Details: [chart types](../chart-types.md), [chart canvas](../chart-canvas.md),
[drawing tools](../drawing-tools.md), [portfolio cards](../portfolio-cards.md).

## Rendering and prices

- `ui::chart::card::ChartCard` owns the painter loop, `ui::chart::series` draws every main series,
  `model::chart::look` decides bar appearance. No type-specific drawing in `chart/card/`.
- State: `workspace::Chart`. Order: grid, main series, overlays/indicators, labels.
- `ui::chart::card::PriceScale` is the only price<->y map (linear, or log while the frame can draw
  one), carrying `PriceScaleMode` and reference. Percent and Indexed to 100 change only what axis,
  tags and crosshair say, never a stored price. Read [price scale modes](../price-scale.md) before
  touching axis labels, ticks, tags or the corner button. Axis-column tags: `PriceScale::tag_label`,
  not bare `PriceFormat`.
- Every chart price (axes, tags, crosshair/OHLC, ruler/Fibonacci, high/low markers):
  `ChartAppearance::price_format()` and `PriceFormat`. Everywhere else a market's price is written
  with `PriceFormat::quoted(source, symbol)` (the places it is quoted in, `DataSource::quoted_decimals`,
  and units for a sum of trillions): watchlist rows and detail, the tab title, the Pine preview's
  price line (its card's), portfolio cards, and the symbol picker's rows, banner and detail through
  `watchlist::quote::market_price_text` / `market_change_text`. There is no other price formatter:
  `format::price` is gone, so a market reads the same on every screen.
- A market written in units (`DataSource::quoted_in_units`: the dollar market caps `TOTAL`, `TOTAL2`,
  `TOTAL3`; never the percent dominances, never a rule on how large a number is) sets
  `PriceFormat::in_units`: from 1,000 up, automatic precision writes `1.736T`, `773.0B`, `59.54B` (four
  significant digits, in the interface language's units from `i18n::number` that volumes use:
  `1.736万亿`, `7,730亿` in Chinese), an axis takes the
  places its tick spacing needs in that unit (`1.75T`, `1.80T`), `difference` is in its own unit.
  `plain` (clipboard, editors) and pinned places keep the whole number; `tick_size` and `picked` follow
  the digits printed. `ChartCard::price_format()` sets it from the market it last drew; a script pane keeps
  its declared format. A new consumer that prints a market's price takes `PriceFormat::quoted`, not
  `quoted_decimals` alone.
- Automatic precision deliberately differs from Swift: no decimals from 1,000, two from 1, four
  significant digits below 1 (`0.5864`, `0.05864`, `0.003142`), leading-zero count below `0.001`
  (`0.0₅278`). The places come from the price's own decade, never from its rounded label
  (`0.9999` is in the tenths). Axis ticks add places their spacing needs, and below 1 take the
  same places across the whole axis (`0.1100`, `0.0900`; a step of 0.1 reads `0.80`, `0.90`,
  `1.00`). The spacing is `tick_step`, kept to nine digits so float error in a difference of
  ticks never changes a label. Grid ticks: `format_tick` (the ticks themselves come from
  `degenview_chart_core`, [Chart canvas](../chart-canvas.md#grid-lines)); bold labels are
  set in Inter SemiBold (`price_text::label_font`, `theme::semibold`); measure and paint one with the
  same font. Never fake bold by drawing text twice: it smears at 1x. `ui::chart::price_text`
  paints the subscript count.
- A bar's time on a chart is written by one function, `ui::chart::time_tag`: the time-axis tag
  (crosshair, locked time line, point pick, drawings' time lines), the values tooltip, the bar
  readouts, the Logs range and the scroll-to-bar marker. By default it reads as TradingView's:
  `Fri 04 Dec '26   21:56`, with seconds below a minute, the date alone from a day up.
- How it writes them is one `MomentFormat` for the whole app, not per chart, as in TradingView
  (which keeps `date_format`, `date_format_with_weekday` and `time_hours_format` with the account).
  Chart Settings ▸ Appearance ▸ Time axis edits it; `model::chart::moment_format::active` reads it;
  the store keeps it in `chart.dateTime` (local to this computer, like the time zone).
  - `DateFormat`: the 18 presets of TradingView's date menu, in its order. Every language writes a
    preset the same way and translates only the names. A user who picked none gets the language's
    default (`04 Dec '26`; Chinese `2026-12-04`).
  - The short weekday before the date is its own switch.
  - `TimeFormat`: 24-hour (`21:56`) or 12-hour (`9:56 PM`). The clock marks along the axis use it
    too; the date marks stay short.
- Other screens (the table view, tabs outside the chart) keep `format::timestamp` and a 24-hour
  clock.
- `axis_decimals` (0–12) and `axis_small_prices` stay chart-local across template application.

## A chart with no candles

`ChartCard::paint_placeholder` draws what stands there instead, in this order: the provider's error,
the replay's gap, "Loading market data…", nothing (the market answered with no candles). The card
is told how long the first answer has been awaited (`body`'s `waited`: `Chart::awaited_for`, and the
same for Pine Studio's preview, which goes through the same card), never a bare "loading" flag:
`Chart::loading` is also up for every refresh, and an empty market would flash the indicator at
each. A refresh is `None`. The wait runs from the request, so a change of timeframe starts afresh,
and the message shows after 400 ms (`kit::loading::SHOWN_AFTER`, the wait of a script's busy state
too), so a quick change shows none. `forget_candles` is the one place that drops candles together
with what is known of their arrival.

## The header over the plot

- Plot reaches the card's top edge; the header (logo, symbol, timeframe, change) is drawn over it
  after the body in `workspace/grid/mod.rs`, via `ChartCard::set_top_inset`. It is one row
  (`ChartCard::header_height`), two where the change wraps under the title or a CoinMarketCap index
  series writes its value there. A "Latest" gauge card (`card::body::draws_gauge`) writes its
  reading itself, in the plot below the header (`ChartCard::paint_gauge`), so its header does not.
  The header shows no price: the axis tag and the values line do.
  `PriceScale.top`/`height` start below it (`view`'s `top_inset`): bars clear it by default, may be
  panned under. Plot, grid, clip and pointer areas are the whole card.
- Top-anchored items (values line, indicator legend, compare readouts, replay pick tag and badge, logs-range tag,
  paper-trading pills) use `ChartCard::below_header(plot)` or `top_inset`, never `plot.top()`.
  Vertical pan converts pixels via `scale.height`, not `plot.height()`.
- Snapshot: no header, zero inset, `snapshot_size()` drops the strip; geometry is the plot below the
  header.
- The title reads like TradingView's legend: the market's name, then the timeframe, then the
  exchange where the provider names one (`Apple Inc. · 1D · NASDAQ`; `ChartCard::header_name` and
  `header_context`). A stock's company and exchange (`StockListing`, Alpaca's asset list) reach the
  card through the workspace's `StockListings` book (`workspace/chart/listing.rs`), fetched on a
  worker and held for the session; until it answers the header shows the ticker and timeframe. As the card narrows the
  exchange goes first, then the timeframe, and only then is the name cut (`header_contexts`, longest
  first); a prediction market or index has neither. Other providers list no exchange, so only Alpaca's stocks show one.
- After the title comes one bar's change (`card/legend_change.rs`), as TradingView's legend reads
  it (measured 2026-12-03): close against the previous bar's close, `+7.60 (+2.94%)`, for the bar
  under the crosshair and else the last one; a bar that did not move has no sign. Where the title
  row cannot hold all of it, it wraps under the title. Prediction markets and
  indices show the percent alone, and a chart of several outcomes shows the leading one's.
- Where the plot draws bars, its colour is the one that bar is drawn in, not the change's sign:
  `SeriesFrame::tint` shares the painters' own rules (`barcolor()`, the type's colours). On a line
  or area (and a line chart) it is green or red by the close against the previous one:
  TradingView tints it with the line colour, which is blue here and says nothing of the direction.
  The live frame (`body`) sets it; the shared painter takes `&self`, so a snapshot cannot change
  it.
- No interaction on the header's empty space: no widget there, a drag pans. Portfolio cards keep
  header-above-body.
- The card's own buttons are one pill at the header's right end, the same on a portfolio card: the
  star, the grip a card is dragged by and the cross (`card/header_buttons.rs`). The pill shows while the
  pointer is on the card, and while one of its buttons has the keyboard or its menu is open; on a
  touch screen it stays (`chart::buttons::reveal`, which the price scale's button uses too). Its room
  is kept whether it shows or not, so nothing moves when it comes up. A press counts once it can be
  seen. The keyboard and a screen reader reach the buttons always.

## Navigation

- `model::chart::viewport::ChartViewport` is the only view state (bars, fractional offset from
  newest bar, manual price range), edited by gestures in `ui/chart/card/navigation/`. Never keep
  another offset or range in a painter, the drawing layer or Pine rendering. The one exception is a
  wheel zoom's transition (`ChartCard::wheel_zoom`): it eases what is drawn toward the viewport's
  destination as `Framing::eased`, into `view_with` and nowhere else
  ([chart navigation](../chart-navigation.md#wheel-transition)).
- Continuous window, edge bars may be cut: clip to the plot, place bars with `Window::lead`, never
  an integer count of blank slots.
- A pan never rewrites drawings, emits `DrawingCommand`s, reruns scripts (only
  `chart.*_visible_bar_time` readers depend on range) or writes the Canvas. Viewport is
  chart/layout state, not template.
- Gestures, history paging, unverified items: [chart navigation](../chart-navigation.md).
- Zoom In is a workspace mode, not a `Tool`: transient `ChartCard` rectangle, maths in
  `model::chart::viewport::zoom`, edits the same `ChartViewport` in-frame so linked charts follow.
  No second viewport; never store the rectangle as a drawing
  ([chart navigation](../chart-navigation.md#zoom-in)).
- The cursor (Cross, Dot, Arrow, …) is workspace state pushed to every card each frame
  (`ChartCard::set_cursor_mode`), never part of a chart, template, layout or drawing. What a mode
  shows is one row of `CursorMode::caps` (`model::cursor`); `draw_crosshair` stays the only crosshair
  and reads it. The pointer shape is set only in `ChartCard::set_cursor`
  ([Chart cursors](../chart-cursors.md)). The values tooltip on long press lists values the
  frame already computed (`CrosshairBars`) and never recomputes an indicator or a script.
- Linked charts ([design](../chart-sync.md)) map viewport to time range and back; never copy an
  offset, bar index, or anything vertical. Followers are edited via `ChartCard::follow_sync` before
  drawing; publish only the user's own navigation, never a follower's change or a live bar.
  `SyncHub` belongs to one `ChartWorkspace`, never global. Price-based chart types excluded from
  position and zoom, not from the crosshair. The
  shared crosshair is by time, not plot fraction: only the owner reads `x_fraction`. A shared
  price level (`HoverLevel::Price`) is read on every chart's own scale; a pane value is the
  owner's alone.

## Compared markets (overlays)

Read [chart overlays](../chart-overlays.md) first.

- Give the card `Chart::overlays` config and the workspace's `OverlayHub` data via
  `ChartCard::set_overlays`. The card never fetches. Scripts, alerts, drawings, orders and MCP
  use only the main market's `Chart::symbol`/ `source`/ `candles`.
- Align visible bars by span midpoint with `model::overlay::align::align` and leave missing
  values `None`. Rebase and fit in `model::overlay::scale`. Paint lines in `paint_frame` for
  snapshots too.
- Use `apply_overlay_command` for one undo step when changed. Put controls in the overlay
  card without header chips. Share `overlay_settings::body` between Compare and popover.
  Bound requests, refresh and visible-bar work while allowing any overlay count.

## Types, canvas, and templates

- The countdown to a bar's close (`model::chart::countdown`) is a function of the clock, resolved by the workspace once a frame (`Chart::bar_countdown`) and pushed into the card (`ChartCard::set_countdown`); the card and the snapshot path never read the clock. It lives on the last-price tag (`draw_last_price`), never as a widget or overlay, and the axis is measured with its widest text whatever it shows ([chart canvas](../chart-canvas.md#countdown-to-bar-close)).

- Never modify canonical candles. `degenview_bars::synthetic` builds price-based types; cached
  `constructed_series` feeds scale, indicators, Pine, alerts, drawings, replay. Standard types keep
  real OHLC for scripts.
- Type and settings persist only via `ChartAppearance::style`; new fields need `#[serde(default)]`.
  Cosmetic restyling must not change `synthetic::Construction`.
- Builders are pure and prefix-preserving (replay depends on it). Changed construction rules need a
  fixture; document anything unverified against TradingView.
- Pine's `plotcandle`, `plotbar`, `barcolor` stay independent layers ordered by
  `PineInstance::visual_order`.
- `ChartAppearance::canvas` is presentation-only: never alters candles, rebuilds constructed bars,
  or reruns indicators/Pine (but a script that reads `chart.bg_color` or `chart.fg_color` runs again
  on another background). New colors: `Option<Rgba>` (`None` follows theme).
- Resolve canvas/theme once per frame with `CanvasStyle::resolve`; painters never read canvas colors
  from `theme::*`. Grid and axis labels share `degenview_chart_core::axis::{price,time}` (via `PriceScale::axis_ticks` and `ChartCard::time_labels`). Price range,
  visible-window, pane-split geometry stay pure in `model/chart/canvas/mod.rs`.
- Pane order lives in the `PineInstance` list, collapse and dragged height in `PineInstance::pane`
  (`PaneLayout`); maximize is card view state. Buttons report clicks, `ChartCard` applies them.
- Templates snapshot `ChartAppearance`. Apply with `ChartCard::apply_template`; plan all
  apply-to-all changes before applying any, so type changes go through `set_chart_type`.
  `ChartTemplateStore` re-reads before writes, refuses to overwrite undecodable rows.

## Drawings

- Pinned to time+price. **Per market:** a chart's `drawings` (`ChartDrawings`) read as the set of the
  market it shows; the other markets' sets wait inside it and are saved with it (`MarketDrawings`, each drawing
  names its `market`). Never write code that reads or sets a chart's saved drawings as one list: go
  through `Chart::stored_drawings` / `set_stored_drawings` (docs/drawing-tools.md). Brush and ruler have own variants; every other tool (trend line, Fibonacci
  included) is `Drawing::Shape { geometry: Geometry, style, text, locked, hidden, visibility }`. New
  fields need `#[serde(default)]`. Never store a pixel or derived corner. No older stored form has
  shipped: no compatibility readers.
- The measurement made with Shift from the cursor is not a drawing but `DrawingLayer` view state
  (`layer/measure.rs`, [Measuring with Shift](../drawing-tools.md#measuring-with-shift)). It goes
  where the Ruler's goes (`Chart::drop_rulers`); code that wants it asks the card
  (`measure_drawing`), as the snapshot does.
- Style fields only some tools use are omitted at default (`skip_serializing_if`): `DrawingStyle` is
  written whole, else every drawing and synced record carries a pitchfork's levels.
- A tool = one row of `Tool::spec()` (`Placement`, `Caps`) and `Tool::default_style()`, a `Geometry`
  variant, a projection (`shape::shape`; `line_shapes::project` for lines/channels/pitchforks;
  `pattern_shapes::project` for patterns/Elliott waves/cycles) and an icon. Controller, toolbar,
  dialog and tests (`every_tool_…` loops over `Tool::GROUPED`) pick it up. No `match tool` in
  pointer handling. Flyouts: `ToolGroup::MENU`, `LINE_MENU`, `NOTE_MENU`, `PATTERN_MENU`,
  `FORECAST_MENU`, `FIB_MENU`. Over four anchors needs the fixtures' seven: every-tool loops slice a
  seven-point array by `Placement::Points(n)`.
- Fibonacci/Gann (`fib_shapes`, `gann_shapes`; maths `model::{fib, gann, fib_style}`,
  `ui::drawing::geometry::fib`): levels in `DrawingStyle.fib: Option<FibStyle>` (`None` = tool defaults, so
  projections read `fib_style(tool, style)`), fixed-size lists for the one level editor. Levels from
  stored prices and bar indexes. Curves sampled only where they cross the plot, hard budget
  (`fib_geometry::sample`); fills are convex pieces cut to the plot (`Screen.backdrop`: seen, never
  picked). Gann angle = price/time ratio from the second anchor, never a fixed screen angle.
  Unhonoured controls are absent from `Features`, so not offered.
  [Fibonacci and Gann tools](../fibonacci-gann-tools.md).
- Names and ratios are `Screen.labels` (`PivotLabel`), laid out by `draw::draw_labels` at paint, not
  projection text. Ratios from stored prices (`model::pattern`), never pixels, so scale-independent.
  Cycles counted in bars (`model::pattern::cycle`, `TimeIndex::index_of`); curves sampled only over
  the plot (`ui::drawing::geometry::pattern`). [Chart patterns, Elliott waves and cycles](../pattern-tools.md).
- Forecast/volume/measure (`forecast_shapes`, `volume_shapes`; maths
  `model::{position, volume_profile, ghost, bars_pattern, measure}`) add `Screen.boxes`, `candles`,
  `shade_meshes`. Read only the chart's drawn bars; never fetch or reach an order, alert or script.
  Positions are hypothetical (a test pins that trading and alert engines don't mention drawings).
  `ProjectionKey` includes newest bar's volume.
  [Forecasting, volume and measurement tools](../forecast-tools.md).
- Anchor meaning only part of itself (a level's time, a regression's price): declare in
  `Geometry::reads`, restore what edits may not change in `Geometry::constrain`.
- Geometry: pure `Pos2` functions with own tests in `ui/drawing/geometry/mod.rs`, `ui/drawing/geometry/line/mod.rs`.
  Polygons fill even-odd; translucent freehand strokes paint from a coverage map
  (`rasterize_stroke`), never overlapping triangles. Endless lines cut to the plot with
  `line_in_rect`; never draw from an enormous coordinate.
- Text belongs to the drawing: `Drawing::set_text`, inline editor `drawing_layer/text_edit.rs`,
  placement `TextPlace`. Axis tags painted by `paint_frame`'s label pass, never the drawing painter
  (clipped to plot).
- Layer never mutates drawings: returns `DrawingCommand`s in the `DrawingFrame`, applied by
  `drawings::apply_commands`. One batch = one undo step; restyles use `Style` (merged in bursts),
  never one command per pointer move. Previews and cancelled drafts aren't commands.
- `PersistedChart.drawings` decodes leniently: unreadable rows stay `Drawing::Unreadable`, written
  back untouched. Skip them when drawing, picking, editing (Object tree lists them, deletable only,
  by `Drawing::stored_id`).
- **Older builds meet your changes through iCloud.** New tool (new `Geometry` variant): nothing
  more. New field on an existing tool that an older build would silently drop on re-save: add
  `"since": N` in the drawing body and raise `DRAWING_FORMAT` to N (`model/drawings/mod.rs`), or the
  older build strips it and syncs the stripped copy over yours. Table:
  [iCloud Sync](../icloud-sync.md#newer-versions).
- Candle-reading tools (`Tool::reads_candles`) are price-plot only; every other tool also works on
  indicator panes ([Drawing tools](../drawing-tools.md#drawing-on-indicator-panes)): never read a
  pane drawing's price as a price, and give a new layer path the pane through `Projection::pane`,
  not a main-plot assumption. Use the chart's drawn bars (constructed, replay-cut), never index
  candles directly.
  Exception: what says whether the price reached a level (position, forecast) reads
  `Projection::market`, the market's candles; select them by time, as their indexes are not the
  drawn bars'.
- Text/note/content tools ([Annotation tools](../annotation-tools.md)) add: size boxes with
  `Projection.measure` (painting context), never guess. Nothing painted at the click spot → needs
  `Screen.hit`. Screen-fixed tools (pinned table) have no anchors, move via `edit::translate`.
  Content is named, never carried: a picture's hash or a link; new pictures go through
  `service::annotation::ingest` on a worker, never the UI thread. Only a Post card's Preview button
  contacts a service, after a one-time allow.
- `Drawing::sample`, `sample_content` (tests) build any tool; every-tool loops must cover content
  tools, not skip them.

## Context menus

- A right-click on the plot with a drawing tool or Zoom In armed only puts it down (axes open their menu) (`ChartCard::context_request`
  is the one arbiter; `DrawingTools::put_down` is the one way to let go, shared with Esc). Never add
  a second place that decides what a right-click does.
- One menu per right-click: drawing's (`ui::drawing::layer::menu`), else chart's
  (`model::chart::context` builds, `ui::chart::context_menu` draws, `workspace/chart/context/mod.rs` runs).
  New entry: a `Command`, a row in the model's `menu`, an arm in `run_context_command`. Menus never
  mutate.
- Click captured once as `ChartContext` (chart, market, time, price, target) via the card's
  `Projection` and `PriceScale`. Never recompute a menu price from the live pointer or add another
  price-to-pixel formula; always `chart_context::check` the snapshot before acting.
- Menus, order entry and Add alert never place orders or save alerts: they open the paper ticket or
  alert editor for review.
- Chart-moving and drawing drags/clicks are primary-button only.
- Alert tags drag to a new level: the card only reports `AlertMove`, the workspace makes
  `WorkspaceAction::MoveAlert` (`workspace/chart/context/mod.rs`); the card never edits a `PriceAlert`.
  Percentage alerts and replays never drag.
- Cursor time lock, Table view feed, alert lines: card state, never saved, never in a template or
  linked navigation. Table and Object Tree read what the chart already draws; the tree is a view
  over drawings, indicators, scripts, not a store.
- Pine logs pane: also a view, reads `ChartCard::pine_logs` (run's messages, never saved or
  templated), dropped with its chart. Only level and search options persist (local
  `pineLogs.prefs`).
- Saved scripts reach a chart two ways, both via `ui::pine::script_catalog` (saved indicators/strategies
  by name, re-read at most every 2 s, only while a menu or the Scripts page is open; never call
  `ScriptStore::all_scripts` per frame):
  - Toolbar Indicators picker (card header has no "+") reports `Action::AddScript`; workspace
    applies it with `add_script`, one undo step.
  - Chart settings Scripts page: a switch per saved script. First switch-on adds an instance; after
    that the switch is only `PineInstance::visible`, so inputs, style, order survive switching off.
    Removal is the row's separate x. The page reports `ChartSettingsAction::AddScript` / `Script`.
- Session statistics (`model::session_stats`, `ui::chart::session_stats_view`): read the market's own held
  candles cut at the replay position, never a constructed type's bars; answer once per change of
  bars or question (cached, never per frame). Panel state is card state, unsaved, in no template.
  Every answer carries sample size and a 95% interval and is a historical frequency, never a
  forecast. [Session statistics](../session-stats.md).
- Scripts are added and changed only through `ChartWorkspace::{add_script, insert_script,
  edit_script}`, one undo step per real change. `add_script` is a person's add and may first ask
  for inputs on the chart ([Interactive inputs](../interactive-inputs.md)); `insert_script` asks
  nothing (MCP). A view, the card's pane buttons
  included, reports a `model::pine::command::ScriptCommand`; it never writes the card's list.
  Restoring a saved chart (`set_pine_instances`) is not a change.
- Undo: one typed stack (`Snapshot`) of drawings, or indicators and scripts. Bulk changes = one
  `apply_drawing_commands` batch or one `remember_indicators` entry. It keeps `STEP_LIMIT` steps:
  push only through `UndoHistory`. A script step copies the chart's instances, so heavy data in
  them is shared, as `PineInstance::source` (`Arc<str>`) is.
  [Chart context menus](../chart-context-menu.md).

## Snapshots

- Share `frame_layout` and `paint_frame` between `ChartCard::paint_snapshot` and `body_inner`.
  Put pointer-only additions in `Overlays`. `snapshot_tests.rs` checks frame parity.
- Keep `paint_snapshot` read-only, with cloneable or `Arc` state. Use `SnapshotInput.frame`
  for overrides (bars, frozen outputs, indicators or canvas). `view()` and `frame_layout()`
  use `Framing` for viewport and script extent. Capturing never moves the live viewport.
- `ui/snapshot_studio/compose/` adds backdrop, shadow, title, mark and layout around
  `paint_snapshot`. Preview and export share `compose::paint` at different scales. Persist the
  look in `snapshot.prefs.studio` and keep area, framing and selection in the capture.

- Frame frozen on the UI thread in one pass; saving, rasterizing, PNG, upload run on
  `work_queue::SNAPSHOTS`, handing clipboard/browser work back as an `Outcome`. Never report a copy,
  save or open before it happened.
- Trading overlays off by default (`snapshot.prefs`). Uploads need a snapshot provider on and set
  up, plus user consent per destination. [Chart snapshots](../snapshots.md).

## Portfolio cards

- A `workspace::Chart` with `card: Some(...)`; symbol is a key, source an unread placeholder.
  `portfolio_card::CardKind` ≠ Pine's `ChartKind`. Every market-data loop skips non-market cards
  via `Chart::is_market()`: fetching, live feeds, paper, scripts/alerts, replay, MCP, apply-to-all,
  layout previews. `Chart::fetch` is a no-op for cards.
- Only `PortfolioCardEnv::view` reads ledgers, quotes, history. Painters take `CardData`, never
  access hosts/network. Each `CardRuntime` owns and drops a sibling quote feed demand.
- Favorites: `WatchlistInstrument.card`, `PortfolioCard::instrument_id()`. The card field, not
  provider, controls display/open/export. Opening focuses or adds the card, never replaces the
  focused chart's market.
- `portfolio_id` and its derived key are translated to shared ids on layout/watchlist sync
  (`sync::record::ids::map_card`); any new place storing a portfolio id must join that translation.
- Top Performers ranks each market's candles without FX, scales today's value by return, assuming
  unchanged quantity.
