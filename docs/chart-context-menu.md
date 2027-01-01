# Chart context menus

What the right-click menus on a chart do, how they are built, and what is verified. The
specification this implements is `context-menu.md`; this file records what was built, what was
checked against TradingView, and what differs.

## What opens, and where

A right-click is answered by exactly one menu, chosen by what is under the pointer:

| Under the pointer | Menu |
| --- | --- |
| A drawing (Cursor tool, no gesture in progress) | The drawing menu (`ui::drawing::layer::menu`): Settings, Copy, Duplicate, style copy/paste, lock, hide, stacking order, vertices, Delete. |
| A paper order or position tag | Cancel order / Close position, Show in Paper panel. |
| A price alert's arrow or pill | Edit, Pause or Resume, Delete (the pause and play icons mark the toggle). |
| A script's pane | Settings, Hide or Show, Visual order, Pine logs, Strategy report (a strategy only), Open Pine Studio, Remove from chart. |
| The price axis | Auto (fits data to screen), Scale price chart only and Invert scale (checks; [what the range fits](price-scale.md#what-the-automatic-range-fits)), then the four [price scale modes](price-scale.md) (Regular, Percent, Indexed to 100, Logarithmic; the active one checked), then the *Labels* submenu (Last price label, High and low price labels, Countdown to bar close) and the *Lines* submenu (Last price line, High and low price lines), all checks; the countdown is greyed out where the chart's type or market has no bars that close on a clock, see [chart canvas](chart-canvas.md#countdown-to-bar-close)). |
| The time axis | Reset chart view (⌥R / Alt+R). |
| Empty plot | The background menu (below). |

`ChartCard::context_request` is the one place that decides, so exactly one thing answers a click. A
right-click never pans or draws: drags and clicks that move the chart or draw are primary-button only.

**A tool in hand takes the first right-click on the plot.** With a drawing tool or Zoom In armed, a
right-click on the plot or a script pane puts the tool down, back to the resting cursor, and opens
nothing; the next right-click opens the menu. Keep drawing changes nothing about it. The put-down is
the same act as Esc (`DrawingTools::put_down`), requested through `DrawingFrame::put_down`. In the same
click a polyline or path with two or more vertices is finished and a half-placed drawing is
abandoned, on the plot and on a script pane alike: `ChartCard::context_request` is the one place
that decides, and calls `DrawingLayer::release` before it asks to put the tool down.
The axes open their menu at once and leave the tool armed. Under any cursor (Cross, Dot, Arrow,
Demonstration, Eraser) the first right-click opens the menu. Observed on TradingView (Measure and
Zoom In armed, Stay in drawing mode on and off, mid-measure): plot puts the tool down, the next click
opens the menu; both axes open theirs with the tool still armed. Inferred, not seen: script panes
(treated as the plot), alert and paper tags (they keep their own menu), polylines.

**A menu's own click never closes it.** A quick click or a trackpad's tap brings the press and the
release in one frame, so a menu or panel drawn by hand in that frame reads the click that opened it.
It must not count that press as one outside itself: the drawing menu skips the check in its first
frame, `kit::popover` asks it only of a panel that was on screen the frame before, and the chart menu
spends its first frame measuring. egui's own `Popup` (`kit::context_popup`, `fitted_context_menu`)
already closes only on a press that began while it was open.

### The plus button

While the pointer is on the price plot or a script pane, a plus button sits on the crosshair's level
line, against the price axis (`ui::chart::card::plus_button`). A click opens its menu under it,
right edges level; a second click, Esc or a click elsewhere shuts it. The level stays marked while
the menu is open. The button is not offered with a drawing tool or Zoom In armed, during a replay or
script-point pick, during Select portion, under a cursor without axis tags, or in Pine Studio's
preview, and a snapshot never has it.

| Where | Entries |
| --- | --- |
| Price plot | Add alert (⌥A), the order entries of the background menu (limit ⌥⇧B or ⌥⇧S), Add order (⇧T), Draw horizontal line at *p* (⌥H). |
| Script pane | Draw horizontal line at *v*, on the pane's own scale. |

With the button on screen those keys act at its level (`ChartWorkspace::handle_plus_keys`): each
runs the menu's own row, so it does nothing where the row is missing or greyed out, and live broker
orders have no key. Elsewhere ⌥H arms the Horizontal line tool, as before. Verified on
TradingView (December 2026): where the button shows, hides over the price axis and with a tool
armed, the menu's rows on the plot and on an RSI pane, the second click closing it, and Alt+H placing
the line at once. TradingView also offers Add alert on an indicator pane; this app's price alerts
are on the market's price only, so a pane has none.

### The background menu

| Entry | Does | Backend it reuses |
| --- | --- | --- |
| Reset chart view ⌥R / Alt+R | Newest bars at the default spacing, autoscale on; linked charts follow. First row, as on TradingView, whose indicator-pane menu has no such row either. | `ChartCard::reset_view_for_user` |
| Copy price *p* | Copies `p` as a bare number to the system clipboard. | `PriceFormat::plain` |
| Paste ⌘V / Ctrl+V | Pastes copied drawings on the clicked chart (see Clipboard). | `model::chart::clipboard`, `apply_drawing_commands` |
| Add alert on *SYMBOL* at *p*… | Opens the price-alert editor with the level and direction filled in. | `PriceAlertEditorState`, `SavePriceAlert` |
| Sell limit / Buy stop / Buy limit / Sell stop @ *p* | Opens the order ticket on that side and type. | `PaperPanel::open_pending_ticket`, `TicketDraft::pending` |
| Add order on *SYMBOL* at *p*… | Opens the full ticket with the price and the type the price suggests. | `PaperPanel::open_ticket` |
| Lock / Unlock vertical cursor line by time | Pins a vertical line to the clicked time. | `ChartCard::time_lock` |
| Duplicate chart | Adds a copy of the chart with its drawings, indicators, scripts and view. Alerts stay with the original. | `duplicate_chart`, `Chart::persisted` / `Chart::restored` |
| Remove chart | Asks, then removes the chart. Only with another chart in the tab, whose header then has a ✕ for the same. | `confirm_chart_removal` |
| Table view | Docks the bars and indicator values as a table under the charts. | `model::chart::table`, `ui::chart::table_view` |
| Object tree | Docks the symbol, compared symbols, indicators, scripts, drawings and their groups as a list on the right (also the toolbar's layers button and Alt+O). | `model::chart::object_tree`, `ui::chart::object_tree` |
| Session statistics | Docks a panel on the right that counts how often something happened on the chart's days, with N and a 95% interval. See [Session statistics](session-stats.md). | `model::session_stats`, `ui::chart::session_stats_view` |
| Chart template ▸ | Applies a preset or saved appearance template, saves the current look, manages templates, resets. | `ChartTemplateStore`, `ChartCard::apply_template`, the settings sheet's dialogs |
| Remove *N* drawings | Asks, then removes the chart's drawings as one undo step. | `confirm_drawings_removal`, `apply_drawing_commands` |
| Remove *N* indicators | Asks, then removes built-in indicators, scripts and the compared markets (counted in *N*) as one undoable step. | `remove_all_indicators`, `Snapshot::Indicators` + `Snapshot::Overlays` in a `Snapshot::All` |
| Settings… | Opens the settings sheet of the clicked chart on Appearance. | `chart_settings` |

Groups are separated as in the reference screenshot; a group with nothing in it is left out, and
an entry that cannot be used is greyed with a reason on hover rather than hidden, except where the
chart cannot support it at all (no alert entry for a source without alerts, no order entries for a
chart with nothing to trade).

## The snapshot

Opening a menu captures a `ChartContext` once: the chart, its symbol and source, the time and the
price under the click and the target. The price is read through the chart's own `Projection` and
`PriceScale` (log scale included), so it is a real price whatever the scale mode reads on the axis
(never a percentage or an index), never a second formula, and it is not recomputed from where the pointer is later. Choosing an entry first
`check`s the snapshot against the live workspace: the chart must still exist and still show the
same market, and a pane, alert, order or position the menu was opened on must still be there.
Otherwise nothing is done and a message says why.

## Order types

For a clicked price *p* and the chart's last price *l* (replay-cut, as the header pills use):

| *p* vs *l* | Entries |
| --- | --- |
| above | Sell limit, Buy stop |
| below | Buy limit, Sell stop |
| within half a tick | both greyed ("Price is at the market"); Add order still opens |

Quantity is whatever the ticket would default to (blank, or 1 for whole-share instruments); the
label shows it only when there is one. Choosing an entry opens the ticket, opening the paper panel
if it is closed and creating the default paper account if none exists yet (the entries work
before the panel has ever been opened); **nothing is submitted by the menu**.

## Clipboard

Copying drawings (menu, Cmd/Ctrl+C) writes `degenview-clipboard/v1` and a JSON body to the
system clipboard and keeps the copy for the menu's Paste. Pasting (menu or Cmd/Ctrl+V) accepts
only that format: at most 4 MiB, 500 drawings and twice a brush's points, every drawing decoded
and checked the way a saved chart's rows are, no rulers, no unreadable rows. Copy checks the same
limits first (`DrawingClip::encode`) and puts nothing on either clipboard when they are passed. Anything else on the clipboard is ignored
silently; a damaged DegenView payload is reported. A paste gets fresh ids and keeps what was
locked or hidden so, and is one undo step. The pointer does not move it: Cmd/Ctrl+V goes to the
chart the pointer was last over, the menu's Paste to the clicked chart, and there the drawings are
placed as TradingView places them (`place_clip`, `ChartCard::plot_map`):

| Pasted on | Anchors |
| --- | --- |
| Another chart of the same market | Times and prices as copied |
| The chart they were copied from | The same place across the plot; prices 40 points higher on screen |
| A chart of another market | The same place on screen, 40 points higher |

The payload says where it was copied from (`from`: market, tab, chart) and where each anchor lay on
that plot (`screen`, fractions of its size). Without them (an older build's copy), or on a chart
not drawn yet, anchors stay as copied.

## Cursor time lock

A transient, per-chart vertical line at a time. It is not a drawing and is not saved, in layouts,
or templates, and linked charts do not carry it (it is separate from the shared crosshair). It is
placed with the chart's projection, so it holds its time through pans, zooms and resizes, and is
clipped to the plot and the panes. It survives a timeframe change and is released by choosing
Unlock.

## Table view

One row per bar the chart draws, newest first (the time header flips it): Time, Open, High, Low,
Close, Volume where the source has them, then a column per visible built-in indicator and per
visible script plot. It reads the same bars the painter does, so a price-based chart type shows its
constructed bars and replay shows only revealed ones, and it writes numbers with the chart's own
price format, the compact volume, and the chart's times in its time zone (a day and longer: the trading date). Only the rows on screen are laid out.

## Object tree

The symbol, the markets compared on the chart (in the legend's order), the built-in indicators and
scripts, and the drawings (topmost first). It opens from the right-click menu, from the toolbar's
layers button or with Alt+O, and follows the focused chart. A compared market has an eye and a
trash and no lock. Everything goes through the paths the chart's own controls use, so drawing
changes are undoable.

A row's buttons, from the right: delete, lock (drawings and groups), eye and settings. A lock that
is on and a struck-out eye stay visible; the rest show under the pointer. Indicators, compared
markets and drawings have settings, groups and the symbol do not; a locked drawing's are greyed.
The button, a double-click (a group's renames it) and the menu's Settings… open the same thing: a
drawing's dialog, and for an indicator or a compared market what its legend row opens (a script's
popover, the market's popover, the Indicators page for a built-in indicator). The legend row has a
gear for EMA only among the built-ins; the tree offers the page for all of them.

A drawing's row is led by its tool's icon and says what is its own, never the tool's name: the name
given to it, else its words, else its prices (a vertical line its date and time, as on its
axis tag, in the chart's time zone), with a second quieter value after. The filter still finds a drawing by its tool's name, and a screen reader is told it.
A drawing this version cannot read (from a newer build) is a row too, "From a newer version", with
only Delete: it is not drawn or selectable, and nothing else changes it.

**Selecting.** Click selects a drawing (the workspace's one selection, so it highlights on the
chart too), Ctrl/⌘-click adds or removes one, Shift-click takes the range from the last row
clicked, and a group selects all it holds. A right-click on a row outside the selection selects it
first. The row menu then acts on the whole selection: Create a group of drawings, Duplicate, Copy,
Lock, Hide, Delete (locked drawings stay). Delete and Backspace work on the selection too.

**Groups and drawings are picked apart.** A group is one only when it was picked itself: its row
clicked, or a Shift range that takes the whole of it. The tree remembers that (`TreeState::picked`,
`object_tree::targets`) while it is still the selection. Selecting every drawing of a group one by
one, in the tree or on the chart, selects drawings: the header is not lit, and a drag, Create a
group and Copy take the drawings out of the group. What is lit is what moves; the drop line and the
move use the same list. Bring forward and Send backward still move a group selected whole as one
block, since they change no membership.

### Groups

Behaviour follows TradingView's Object Tree (checked live and in its own code, December 2026):

- Select drawings or groups, then the header's folder button or "Create a group of drawings". The
  new group takes the place of the topmost of them, in its group, and is called "Group N" (the
  first number free).
- Groups nest, up to 50 deep; a move or a new group that would go deeper is refused whole: no drop
  line is drawn for it, and Create a group says why. A group left with nothing in it is gone.
- A group's eye is struck out and its lock closed only when everything in it is. Its eye hides all
  unless all is hidden already; its lock locks all unless all is locked already.
- Double-click or Rename renames a group; a drawing is renamed from its menu (an empty name takes
  the name off).
- Drag onto a group's header to put something at the top of it, between rows to put it there.
- Groups are listed folded until their chevron opens them, as TradingView lists them after a load;
  a group just made is open. Nothing about folding is saved.
- Removing a group or several drawings with locked ones among them asks, "Confirm to remove locked
  drawings": **Yes, remove them** takes everything, **No, keep them** the unlocked ones, closing
  takes nothing, and "Don't show again" remembers the answer (`drawing.prefs`, `remove_locked`;
  nothing in the app asks again). `ChartWorkspace::remove_drawings` is the one path, for the tree,
  the Delete key and the chart's menu. One locked drawing on its own still stays. TradingView
  (measured) asks for a locked selection and for a group that is wholly locked, but removes a partly
  locked group from its tree without asking; DegenView asks there too.
- A group is one block of the stacking order. Bring forward and Send backward move a drawing among
  its neighbours in its group and step over a whole group; a group selected whole moves as one
  block (`groups::restack`). A drawing that arrives apart from its group (another computer's, by
  iCloud) joins it where the group's lowest drawing is; the lists are normalized on load and merge.
- A copy of a picked group pastes as a new group; drawings picked one by one paste loose.
  Duplicate stays in the group.

A group is not stored by itself: each drawing carries the groups it is in
(`model/drawings/filing.rs`), and `model/drawings/groups/mod.rs` reads and rewrites the tree. The
tree is changed only through `DrawingCommand::{Group, Move, RenameGroup, RenameDrawing}`.

**Drawings that disagree.** Merged drawings can say different things of one group. Its parent and
name are one claim, and each carries `rev`, which an edit that changes the claim sets above every
one it saw (`groups::supersede`, called by `apply_commands` and by undo and redo). The highest
`rev` wins; a tie goes to the smallest (parent, name). Stacking order and drawing ids, which differ
between computers, are not asked. Merging never raises `rev`: a merged list is written back and
uploaded, so a rule that counted drawings could undo an edit that had arrived in part. Groups put
inside each other keep both, the smallest id on top; parents that add up past 50 are cut at the
inner end. A rename on one computer and a move of the same group on another keep only one of them. So undo,
per-market sets, layouts and iCloud need nothing of their own. Only a drawing that has a name or a
group is written as drawing format 3.

**Dragging.** Press a row and move: the row dims, a line shows where it would land and the list
scrolls at its top and bottom edges. Letting go is one undo step. Drawings and groups move anywhere
in their tree (`landing`, then `TreeAction::Move`): between rows, at the depth the line is indented
to, or into the group whose header is outlined; carrying one of a selection carries all of it, and
nothing goes into itself. Compared markets and scripts move among their own kind
(`TreeAction::Drop`: the row takes the place of the one it landed on; `Move::To`,
`move_pine_instance`, later is on top). Built-in indicators have a fixed order and the symbol and
headings are not rows to move, a drawing from a newer version stays where it is, and nothing drags
in a filtered list. Letting go outside the list (over the filter field, beside it, or well below a
short list) cancels. On a touch screen a swipe over any row scrolls the list; a finger that rests on
a movable row for 0.4 s picks it up instead (and the row's menu does not open while it is carried).
Every position on screen comes from one geometry, `RowsArea`: the list is shown with no item
spacing, so row `n` is at `n * ROW_HEIGHT` for `show_rows`, the drop and its line alike. The row
menu's Bring forward and Send backward remain the way to reorder without a pointer, for drawings
only.

## Pine logs

A docked panel on the right (beside the Object tree, `workspace/pine/logs/mod.rs`, `ui/pine/logs_view`),
opened from a script's legend row menu or pane menu, "Pine logs". It reads the messages the chart card
keeps for each script's run and owns none of them. Hovering a row offers Source code and Scroll to
bar. See [Pine Logs](pine-logs.md).

## Strategy report

A docked panel under the charts (`workspace/pine/report/mod.rs`, `ui/pine/strategy_report_view`),
full width between the side panels and above Table view when both are open, opened from a
strategy's legend row menu or pane menu, "Strategy report". It is offered for an instance whose
script declares `strategy()` (`ScriptDeclaration::strategy`, the cached declaration the legend
already reads), so a hidden strategy, which does not run, still offers it. The body is the Pine
Studio drawer's Report tab (`pine_studio::drawer::report`) unchanged, under a slim header: the
chart's market and timeframe, a picker of the chart's strategies (a hidden one marked so) when there
is another to go to, a gear that opens the strategy's settings on their Properties page (capital,
order size, commission, slippage, pyramiding, bar magnifier; see the
[Pine guide](agent-guides/pine.md)), and close. Hovering a trade in its List of trades shows a target beside its
entry and its exit price; each takes the chart to that bar
([scrolling to a bar](chart-navigation.md#scrolling-to-a-bar)). It reads the run of the instance as it is applied now
(`ChartCard::current_pine_status`, `None` until a run of exactly that has answered), so a run of
another market, timeframe, inputs or properties is never shown:
while the new run is on its way the report it replaces stays up, faded and untouchable, and after
400 ms (when the chart itself shows the script as busy) gives way to a loader saying the strategy is
running. Without a report the body says why: the run failed (its error, scrolling when long), the
strategy is hidden (with a Show button), the script no longer declares a strategy, the chart has no
candles, or it was taken off the chart (Undo brings it and its report back). Closing
the chart closes the panel. Which chart and strategy it shows is not saved; egui remembers its
height, which is capped so the charts above keep 120 pt while there is room for that beside the
panel's own 160 pt, and the panel never takes more than 70 % of the tab.

## Undo

The workspace's history is one chronological stack of typed entries: a chart's drawings before a
batch, or its built-in indicators and scripts before a removal. Paste, Remove drawings and every
Object Tree drawing change are one `apply_drawing_commands` step. Hiding, showing or removing a compared market (from the tree or anywhere else) is one `Snapshot::Overlays` step. Removing indicators (bulk, from a
pane or from the tree) restores the indicators and the script instances on Undo. Template changes
and cursor locks are not in history. Removing a script from a chart never touches its saved source
or its alert subscriptions; a subscription whose instance is gone is marked changed by the
existing reconcile, and Undo brings the instance (same id) back.

## Price alerts on the chart: the arrow, the pill and dragging

`ui::alert::lines` draws each alert as a dashed line ending in a small tab with a triangle, against
the right edge of the plot. That tab is all a line shows by default: a chart with several alerts
stays readable. It is modelled on TradingView's small white arrow, from a screenshot of it; what
TradingView does on hover, with many alerts close together, or after a restart is not known, and
the choices below are inferred.

- Clicking the arrow opens a pill beside it, and the arrow turns to point at the axis; clicking it
  again shuts the pill. The pill is a bell (a bell with a slash when the alert is paused, and then
  the line, bell and price are grey), one of four arrows (slanted up or down for a price that is
  crossed above or below, straight up or down for a rise or fall by a percentage;
  `AlertLine::percent`), the
  level at the chart's price format, a divider and a bin. There is no word "alert" and no "paused"
  text: the tooltips and the screen-reader labels carry them. The line and bell are the app's
  yellow on dark and a deeper amber on light (`alert_color`), where yellow is too pale for a thin
  dashed line. The bin deletes the alert at once (`WorkspaceAction::DeleteAlert`, as the
  menu's Delete does), and turns red under the pointer.
- Which pills are open is `ChartCard::alert_open`: card state, never saved, never in a template.
  Every alert starts shut, also after a restart. It is read by the snapshot painter too, so a
  snapshot shows the chart as it is. The view only reports `Shown::toggled` and `Shown::deleted`;
  the card flips its set, and the workspace turns deletes into actions.
- The arrow and the pill both take the right-click menu and both drag. The cursor is a hand over the
  arrow and the bin, the vertical resize arrow over the pill and for the whole drag. A click on an
  arrow that is not a click (the pointer moved) is a drag.

A price alert's tag can be dragged up or down to move its level, as a paper order's can.

- While dragged, the tab and pill, with the dashed line, follow the pointer, clamped to the plot,
  and the pill shows the level it would land on (on the market's tick). Esc ends the drag, puts the tag back and saves nothing (egui reports that stop like a
  release, so the view checks for the key).
- The drop is a `WorkspaceAction::MoveAlert`: the alert as it is, with a new `CrossesAbove` or
  `CrossesBelow` level in its own currency (the USD drop times the app's FX rate; no rate, no
  save, and a message). The side follows the level against the market's last price, as for Add
  alert at a price, and a drop level with the market keeps the side it had. The save carries the
  last price as its baseline so the alert is armed for the side it now watches. State, frequency,
  note and webhooks are untouched: a paused alert stays paused. The app only queues the save
  (`AppAction::MoveAlert`); it does not ask for notification permission again.
- A drop lands on the market's tick and on the chart's price places (`PriceFormat::plain`), so
  the level saved is the one the caption showed, not the pointer's eight decimals.
- The tag stays at the dropped level until the alert list reports a different level (the app
  drains saves about once a second; a background agent that owns the alerts takes longer), so it
  does not jump back while the save travels the command queue. If the save never lands it returns
  to the alert's level after ten seconds.
- A percentage alert (rises or falls by) is not draggable: its level follows from its percent and
  reference. Nothing is draggable during replay.
- A tag dropped where it started saves nothing.

## TradingView: verified and not

Verified in TradingView's help centre: Table view opens from the chart's right-click menu, has a
row per point in time newest first, matches the chart, refreshes by itself and leaves hidden
indicators out; Cmd/Ctrl+C and V copy and paste drawings.

Not verifiable from the documentation, so built from the specification and marked as such:

- Which order types a clicked price offers (implemented as the table above).
- Whether Remove indicators includes scripts (it does here: a script is an indicator on this chart).
- What "lock vertical cursor line by time" persists, and whether it can be moved by clicking
  elsewhere (here: transient, and locking again replaces it).
- The exact clipboard text of Copy price (here a bare number with the chart's places, never fewer
  than two from 1 up).
- A keyboard shortcut for Add alert: the sources conflict, so none is bound or printed.

## Differences and gaps

- Copy price's label uses the chart's price format (`118,151` above 1,000), while the clipboard
  keeps the cents.
- The main series and a script's overlay plots are not separate targets; they answer with the
  background menu. A built-in indicator has a [legend row menu](indicator-legend.md), not a plot target.
- Alerts and paper orders are disabled during replay. The paper engine itself still fills against
  the live price during a replay; that is unchanged.
- An alert's line is drawn at its level converted to USD with the app's FX rates; an alert in a
  currency with no rate is left off the chart.
- Templates keep no undo; Apply to all charts remains in the settings sheet.

## Manual check list

1. Right-click empty plot: menu opens under the pointer; near the right and bottom edges it flips;
   Esc closes it and leaves the armed tool alone. With a drawing tool or Zoom In armed (Keep drawing
   on and off) the first right-click only puts it down and the second opens the menu; a half-placed
   trend line does the same and a polyline mid-draw is committed (also with the click in a script
   pane), while a price or time axis opens its menu at once.
2. Copy price, then paste into a text field: a plain number.
3. Add alert: the editor opens with the level and direction; closing it creates nothing.
4. Sell limit / Buy stop above price, Buy limit / Sell stop below: the ticket opens, no order exists.
5. Lock vertical cursor line: pan, zoom and resize; the line holds its time.
6. Table view and Object tree: open, scroll, flip order, select and hide a drawing, undo; with a compared symbol, hide it from the tree, remove it, undo.
7. Remove drawings and Remove indicators: the count is right, one Undo restores all.
8. Two charts: every entry acts on the chart that was clicked.
9. Light and dark themes; a detached window.
10. Alert tag: the cursor is the vertical arrow; drag it, release, and it stays; the Alerts window
    shows the new level. Drag across the last price and the arrow in the caption turns. Esc
    mid-drag restores it. A paused alert stays paused. A percentage alert has no drag cursor.
11. Alert tag menu: Pause has the pause icon, Resume the play icon, and the menu is no wider than
    its longest label needs.
