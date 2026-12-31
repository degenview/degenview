# Workspace toolbar

The flat bar is shared by every tab kind. `src/ui/kit/bar/` is the engine: `Button`, `Item`, the
measuring, `arrange`, painting and `show`, generic over a click action `A` and a popup key `M` (a
button with `with_menu(key)` gets that key handed to the caller's `popup` callback once it is
drawn, only while enabled). `kit::bar::HEIGHT` (44) is the height of every tab's bar, on
`theme::chrome()`; the chart's toolbar, the Portfolio's (`ui/portfolio/tab/bar.rs`, see
[Portfolio page](portfolio-page.md)) and the Pine Studio's (`pine_studio/bar.rs`) differ only in
their items, so switching tabs never changes the window's chrome. `show_column` lays the same items
out down a narrow rail instead (below). Button ids are scoped by the
panel's `ui.id()`. Do not draw a tab's top controls with anything else.

**Pine Studio bar.** Left: market button (name,
then the last price and change as quiet text; opens the app's [symbol picker](symbol-picker.md)) |
timeframe dropdown and favorite timeframes (the same
[picker](#timeframe-picker) and buttons as the chart toolbar's; the warning line looks at the
preview chart's source) | script button (a document glyph, the open script's name or
"Scripts", a chevron; `keep_label`, so the name stays when the bar narrows). The script button
opens the script picker (⌃⌘S / Ctrl+B), the only way to list, open, rename or
delete scripts: the sidebar that held them is gone. It is the chart tab's
[indicator picker](indicator-picker.md#in-pine-studio) with Pine Studio's host
(`library::picker`). The market and timeframe act on the preview chart and are disabled with no open
script or a hidden chart; the script button is always enabled. The right run is empty. The market and timeframe used to sit in a
52 pt strip over the preview chart; that strip is gone.

**Pine Studio editor rail** (`pine_studio/rail.rs`). A 41 pt column (`rail::WIDTH`, a right
`egui::Panel` on `theme::chrome()`, its egui separator the only edge) down the right of the code
editor, drawn with `kit::bar::show_column`: the same `Button`s and `paint_button` as the bar, icon
only, centred, with a short horizontal hairline for `Item::Separator`. Top to bottom: assistant,
profiler (tinted when it needs attention) and debugger | preview-chart position menu (the icon
follows the position; opens to the left of the rail) and the preview toggle. It spans the whole
editor column (code, assistant and debugger panels) and never reaches over the preview chart, so
with the chart left of the code it is the window's right edge, and above or below it sits beside the
code only. It is shown whenever a script is open.

**Pine Studio menu strip** (`pine_studio/menu_bar/`). A 28 pt strip on `theme::chrome()` (its egui
separator the only edge) under the bar, at the top of the editor column: left of the rail, over the
code and the assistant and debugger panels, never over the preview chart. Three flat text titles,
File, Edit, View and Theme, with the bar's hover and lit tints, and at its right end the editor's problems
chip (`editor::status::ProblemsChip`; the status strip under the code keeps only the changed-line
counts and notices, and has no Save button). The titles open fitted pull-downs
(`kit::fitted_menu_rows`, shortcut column included) and, while one is up, pointing at another title
opens that one. Theme lists the editor's themes (Automatic, the built-ins, your own; the worn one
checked, the list scrolling when long) and ends in "Configure Themes…", which opens Settings on the
Pine Studio page. It is how every right-click menu of the studio is reached without a right-click: see
[Pine and Pine Studio](agent-guides/pine.md#editor).

**View menu (macOS).** Between Edit and Window: Pine Studio and Portfolio
(`NativeCommand::OpenPineStudio` / `OpenPortfolio`), each opening its one tab or showing the open
one, like the chart toolbar's two buttons, which stay. Windows and Linux have no menu bar; the
buttons are their entry.

`src/ui/workspace/toolbar.rs` draws the bar above a tab's charts; `src/workspace/toolbar.rs` builds its
input and applies what it asks for. It is flat like TradingView's and LuxAlgo's: no capsules, a
faint tint on hover, hairline separators between groups, small corner radius.

## Layout

Empty space in the bar is part of the window's title bar (`window::chrome::title_bar`, shared
with the tab strip): a drag moves the window, a double-click maximizes or restores it. On macOS
the drag is started from the press itself (`native_bridge::drag_window`), not by
`ViewportCommand::StartDrag`, whose winit side passes the latest event and could make the window
jump sideways. Elsewhere every drag goes through
`chrome::start_window_drag`, which also tells egui the button was released: Wayland and X11 keep
that release, and egui would ignore the next drag. That holds
for every tab kind's bar, since they all go through `kit::bar::show`.

Left to right: symbol (the focused chart's market, opens the [symbol picker](symbol-picker.md)) and a
⊕ beside it that compares another market (the same picker in Compare mode as the chart settings'
Compare page, `open_compare_picker`; disabled where a chart cannot take one) |
timeframe controls (as TradingView lays them out: with no favorites one button, the current timeframe and a chevron that
turns up while the picker is open; with favorites one button per favorite, the current timeframe lit, and a bare chevron after them) | Indicators | chart type | Replay, Alert | Undo, Redo. Right end, from the edge inwards: watchlist toggle, News toggle (the [news panel](news.md)), Doji toggle (⌘J; shows the [assistant](doji.md)'s window, lit while it is open) | Pine Studio, Portfolio |
snapshot menu, chart settings, chart grid, layout menu.

- Every button is a `Button` (id, glyph, label, tooltip, enabled, lit, action). `measure` lays the
  labels out, `arrange` places the two runs, `paint_button` draws one. Tests use `arrange`, so the
  geometry they check is the one drawn.
- Width: when both runs with labels do not fit, the Indicators label drops and the
  icons stay (Replay and Alert are icon only at every width, their tooltips name them); a button without an icon (the timeframe, the layout name) keeps its text. If the runs still
  collide, the left run's `optional` buttons (the favorite timeframes) are left out, the last first,
  so a favorite never costs another button. If they still collide, the right run drops buttons from
  its left end, the layout menu first. Never overlap. The narrowest window is 960 wide and keeps
  everything but possibly the layout menu: the chart grid button stands behind it because it is the
  only way to the link switches, and both that and every other button are tested there.
- The colours are neutral (`kit::primary` tints, `text_primary` / `text_secondary` /
  `text_tertiary`); the only colour is Replay's orange while a replay is open (state, not a control).
- `replay/bar.rs` (the strip under the toolbar while a replay is open) uses the same flat style: its
  `flat_tint` is the toolbar's hover/pressed tint at the same radius. Its one solid control, the
  start row's main action, is still inked like the label colour.

## Side rail

`ui/workspace/side_rail.rs` (input and actions applied in `workspace/side_rail.rs`): a
`kit::bar::COLUMN_WIDTH` column down the chart tab's right edge, outermost, so the watchlist,
calendar, news, market flow, order and tree panels all open to its left. It is the bar's own
`show_column`, like Pine Studio's editor rail. Top to bottom: View Price Alerts (opens the Alerts
window; a red count bubble, `Button::badge`, for alerts that fired since it was last looked at),
Object tree (Alt+O; disabled with nothing to list) and Market Flow. Toggles are lit while their
panel shows. Creating an alert stays on the toolbar.

## Timeframe picker

`ui/kit/timeframe_picker/`, shared by this bar and Pine Studio's. `bar_buttons` (`buttons.rs`) makes
the controls both bars show. With no favorites: the picker button, named for the current timeframe.
With favorites: a compact button per favorite (a click charts it), the current timeframe lit, and the
picker as a bare chevron after them. A current timeframe that is no favorite still gets a lit button
among them, in order, and is never left out; only the favorites are `optional`. The picker button
keeps its id whatever is starred; the popover is anchored to where the button was when it opened
(`State.anchor`), so it stays put while stars add and remove buttons before the chevron. The button opens a popover under it
(`kit::menu_frame`; as wide as the fullest section, at least five chips and at most eight, or what the footer's keys need; chip width comes from the widest
label, never a literal) and reports a `TimeframePick`; the caller applies it. The timeframe stays
one per tab: `Chart` is `ToolbarAction::SetTimeframe` (`reload_for_timeframe`, then Tab Linking's
`announce_timeframe` when it changed). Changes to the lists are one `TimeframeEdit`
(`store::timeframe_picker`) through `Store::edit_timeframes`.

- **Header** (`header.rs`): title, a line saying a star puts a timeframe on the toolbar, and the
  Customize / Done button that opens and closes the sidebar. The sidebar starts closed every time the
  picker opens (`State::customize`, not saved).
- **Field** (`kit::search_box` with the clock icon): read live by `Timeframe::parse`, so `22m`, `3h`,
  `2D`, `1W`, `3M`, `1Y`, `30s` (seconds go to 59; only Binance and OKX serve any, Gate.io 10s and 30s), and a bare `22` (minutes);
  any refusal shows its message in one caption line and Return does nothing. A valid timeframe no chip
  shows gets a row above the sections, "Chart 22m" with its description and a star: the star lists it
  and favorites it in one click. An empty field points at the current timeframe.
- **Favorites**: every chip has a star (`kit::star_button` / `kit::paint_star`), a target of its
  own: it stars or unstars without charting or closing the picker, and keyboard focus and screen
  readers reach it on its own. It is drawn on a favorite, and on a chip under the pointer or the
  keyboard. Starring a timeframe that is
  not listed (a custom one, a removed preset) lists it. Favorites are the `timeframePicker.favorites`
  setting; a favorite that arrives without being listed (the lists sync apart) still gets a chip.
- **Typing on the chart** (`ui/workspace/chart_typing.rs` reads it, `workspace/input.rs` opens;
  the box is `ui/workspace/interval_jump.rs`), TradingView's "Change interval": a digit typed while nothing takes the keyboard (no text field, popup, sheet, chart menu,
  drawing properties or picker, `covered_for_keys`; no selected table cell, which edits with what is
  typed; and a chart a pick would reach) opens a box in the middle of the window with the digit in the
  field. A comma opens it empty; `0` is searched for instead. Under the field is one row for every unit the
  number can be: minutes, seconds, hours, days, weeks, months, each only within its ceiling (`60`
  reads as 1 hour and 60 days). A unit letter narrows the list (`2h`, `1D`); `m` and `M` offer both
  minutes and months, the typed one first. Return charts the highlighted row (`pick_timeframe`, so Tab
  Linking hears of it), Up and Down move the highlight, ⇧Return also keeps it among the chips. Text no
  unit takes shows why (`labels::timeframe_error`), and Return then keeps the box up, as it does on an
  empty field. A line warns when a chart the pick reaches cannot draw the highlighted one
  (`timeframe_picker::warning`). Esc closes it before the charts are drawn
  (`reserve_escape_for_interval_jump`), so the same press does not also put the armed tool down or
  deselect a drawing; a click away closes it and still does what it was made for. The box lives as long
  as its field has the keyboard: the symbol search, a sheet or a switch to another tab end it, while
  Tab, the arrows and a press on the box itself leave it there. Only bare digits (and the comma) open
  it: any other character opens the [symbol search](symbol-picker.md), and a chord (Cmd, Ctrl, Alt) is
  left to the rest of the app. Shift does not count as a chord, as the digits are the shifted keys of
  an AZERTY keyboard.
  Unlike TradingView: Esc leaves an armed tool armed, nothing opens over the right-click menu, and
  seconds stop at 59.
- **Chips** by section (`Timeframe::section`), one row each: SECONDS `1s 5s 10s 15s 30s 45s`, MINUTES
  `1m 2m 3m 5m 10m 15m 30m`, HOURS `1h 2h 3h 4h 6h 8h 12h`, DAYS AND UP `1D 2D 3D 1W 1M 3M 1Y`
  (`Timeframe::PRESETS`; a chip a chart's source cannot serve only warns). Custom timeframes join
  their section, sorted by duration; a ninth chip wraps. A section with no chips is not drawn. The
  current one is lit and semibold.
- **Customize** (`sidebar.rs`, `chips.rs`): every chip, presets too, gets a cross at its left end that
  removes it (and its star); a removed preset stays in the grid, dimmed with a plus, until it is
  brought back. The sidebar lists the custom timeframes (star, bin; a click charts one, a hover says what it is), and a form:
  a number, a unit (`s m h D W M`, a control as wide as the field above it), "Add to favorites" and Add timeframe. Typing a unit letter in the number
  field (`22m`) picks that unit; Return there adds. A custom timeframe has no name. "Restore removed defaults" brings every removed preset
  back. A right-click on a chip offers its star and Remove (`chip_menu.rs`).
- **Keys**: Return charts the highlighted timeframe, ⇧Return charts it and adds it (a preset or an
  already listed one is not added again), ↑↓ move between rows keeping the column, ←→ walk the chips
  while the field is empty (with text they move the caret), Esc closes. Typing takes the highlight back
  from the arrows. The keys are taken before the field sees them (`keys.rs`), but not while the
  sidebar's number field has the keyboard.
- **Chip menu**: egui keeps one memory popup open, and `fitted_context_menu` would replace the
  picker; the chip menu keeps its own open state (`chip_menu.rs`), and while it is open the picker
  ignores outside clicks, so the first click away only dismisses it.
- **Warning line**: when the highlighted timeframe is one a chart's source cannot draw
  (`DataSource::serves`), "CoinGecko can't chart 1m" (two sources named, more counted). The sources are
  the tab's market charts (overlays are not looked at) or the preview chart's. It warns; it does not
  stop the pick, and the chart then shows why it cannot load.
- **Where the lists are stored**: the `timeframePicker.pinned` (custom timeframes),
  `timeframePicker.hidden` (removed presets) and `timeframePicker.favorites` settings, each a JSON
  list of labels (`store::timeframe_picker`), read through the `*_timeframes_cached` calls
  (`frame_cache`, so no parse per frame), one list for every tab and Pine Studio. Portable, last
  writer wins (`sync::record::policy`). A label that does not parse is dropped on read; removing a
  custom timeframe forgets it.
- The footer is `kit::hints::hint_row`, also the symbol picker's, as wide as the chips' column so it stays put while the sidebar is open; the field is `kit::search_box`.
  `Icon::Shift` draws ⇧ because its glyph is missing from some Linux fonts.
- `gallery_of_the_timeframe_picker` (in the toolbar tests; ignored, set `DEGENVIEW_GALLERY_DIR`) writes
  the picker in both themes: closed, open, starred, typed, error, pinned, warning, customize.

## What acts on what

- **Symbol** shows the focused market chart's name as its exchange writes it and never drops its label
  (`keep_label`) when the bar narrows; it is enabled with no chart (a pick then adds one). ⌘K / Ctrl+K
  does the same.
- **Chart type, Indicators, chart settings** act on the focused market chart
  (`ChartWorkspace::focused_market_chart`). They are disabled with none (empty tab, a portfolio card
  focused), the chart type for a line-only source, settings for a CoinMarketCap gauge, Indicators for a
  prediction market or a gauge (`DataSource::takes_indicators`). A card header has
  no chart-type button and no "+" any more; a card's title still opens its settings.
- **Replay** moved here from the tool rail (`ChartWorkspace::toggle_replay`); enabled with a market
  chart (CoinMarketCap excepted) or while a replay is open.
- **Undo / Redo** are the workspace's undo stacks (`undo.rs`), the same as the keyboard shortcut;
  disabled when the stack is empty. They also take back a replaced chart market.
- **Alert** starts a price alert on the focused chart's market (`create_alert_for_focused_chart`); it
  opens the alert editor, never saves one, and is disabled for a market with no price feed.
- **Chart grid** offers one shape for each count from 1 to 6 (`degenview_chart_core::grid::PRESETS`),
  TradingView's own; 3 and 5 give the first column 65% of the width. The focused chart takes the first
  place, the others follow down each column. Places left over are filled with copies of the focused
  market chart. Portfolio cards and CoinMarketCap gauges are never copied (`Chart::can_copy`), so a tab
  of those alone cannot grow, and a copy's drawing groups get ids of their own; charts left over are named and removed
  only once confirmed, since removing a chart has no Undo. The preset the grid is in is checked and
  picking it again changes nothing.
  With two or more market charts the menu has a second column, **Link charts**
  (`ui/workspace/link_charts.rs`, [what is linked](chart-sync.md)): a preset ends the menu, a switch
  leaves it open.
- **Snapshot** (camera, right of chart settings) opens the snapshot menu for the focused chart
  (`snapshot_menu::menu`). Both were buttons in each card's header, which now has neither. Its
  rows: Download image, Copy image, Select portion (a mode of the workspace, see
  [Snapshots](snapshots.md#select-portion); a selection opens the [Studio](snapshots.md#the-studio-window)), the hosted rows, then Configure Snapshots….
- The chart-type pick goes through `set_chart_type_for_mcp`, so the toolbar, the MCP tool and the
  menu share one rule.

## Verified and not

Unit tests cover layout at several widths (the timeframe button is the same width at all of them), that every new button asks for its action and that a
disabled one never does, and the workspace methods. `gallery_of_the_toolbar` (ignored, set
`DEGENVIEW_GALLERY_DIR`) writes pictures of the bar in each state. Not checked in a real window on
Linux or Windows.
