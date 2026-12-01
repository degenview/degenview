# Interactive Pine inputs

`input.*(…, confirm = true)` and "Reset points…": a script's inputs set by clicking its chart, as
TradingView does it. Read this before changing the setup flow, the picking mode or the markers.

## TradingView, as measured (2026-11-28)

Probed live on TradingView; "manual" marks what comes from the Pine manual alone.

- **Points** are `input.time` and `input.price`. A time and a price with the same `inline` and
  `group`, and no other time or price there, are one click, in either order (manual).
- **Adding** asks only the points marked `confirm`, in declaration order. The script shows as
  loading and does not run. A separate-pane script gets an empty pane at once.
- The **prompt** is a pill at the bottom of the whole chart, under any panes: `Set the "<inline>" time and price for
  "<script>"`, or `Set the "<title>" time for …` / `price for …`. Its X hides only the pill.
- The **crosshair** on the area a click answers shows what the click sets: both lines, only the
  vertical one (time) or only the horizontal one (price). Points already clicked stay drawn.
  Everywhere else it stays ordinary: during a price pick the vertical line still runs through the
  other pane, and over that pane through the price chart too, with no time tag.
- The **pointer** is a hand over the chart and its panes while a point is asked.
- A drag pans; the magnet snaps to open/high/low/close; bars past the newest can be picked (the
  future bar's open time); the price is not rounded to the tick (TradingView keeps two places past
  it, which `PriceFormat::picked` does too).
- A separate-pane script that has not run reads its prices from the **price chart**; its empty pane
  takes no clicks.
- `active = false` inputs are still asked.
- After the clicks, when an input that is not one of those points is marked `confirm`, a **Confirm
  Inputs** sheet lists every `confirm` input (clicked values editable). With only points there is
  no sheet.
- **Esc** while picking, or Cancel in the sheet, removes the script.
- **Reset points…** asks every point, `confirm` or not, shows no sheet, and applies after the last
  click. Esc keeps the old values.
- Changing the symbol does not ask again.
- **Afterwards** every time and price input, `confirm` or not, has a draggable marker, shown only
  while the indicator is selected (a click on its legend name) or its settings are open: a line and
  square handle for a time or a price, a round handle and no lines for a pair, with their values on
  the axes. A separate-pane script's are in its own pane. A double click on the name opens the
  settings; a click on empty chart lets go.

## Decided, not measured

- The empty pane of a script being added says "Click the price chart above": its own addition,
  TradingView shows nothing there. Only the pane of the script being asked says it, and only where
  it fits above the prompt.

- A pair is `confirm` when either half is.
- Reset points on a separate-pane script that has run reads its own pane.
- A chart switched to another market while a script is being added starts its clicks over (what was typed in the Confirm Inputs sheet for other inputs stays); a reset
  is dropped.
- A second script added meanwhile waits its turn. Reset points is asked at once: a script waiting to be
  added waits behind it.
- Right-click is unchanged while picking.
- A click that shuts a menu or popover picks nothing, and lets go of no selected script.
- Esc gives up the setup only when nothing lies on top of the chart (picker, popover, sheet,
  drawing properties, text field, open menu) and no tool is in hand, one thing per press. In the
  Confirm Inputs sheet it likewise closes the sheet's own menu or ends typing first.
- Reset points shows a hidden script (an undo step of its own) and opens its folded pane first. A
  click is read only on the scale the point is asked on: hide that pane meanwhile, or shrink it
  to its title strip (folded, or beside a maximized one), and clicks do nothing until it is back.
  Nor is a price read off a pane whose run has drawn no value yet; a time, which needs no scale,
  is.
- Taking up a drawing tool suspends picking until it is put down.
- Markers and tags are neutral, not TradingView's blue.
- A drag changes the input on release (one undo step), not while it moves: each change starts the
  script's run again. How TradingView recalculates during a drag is not measured.
- Esc during a drag lets the point go back. So does the input changing while the button is down
  (an undo, or MCP): the release writes nothing.
- Only a drag moves a point: a click on a marker changes nothing and keeps the script selected.
  The other buttons are the chart's, so a right-click there opens the chart menu.
- Opening a script's settings selects it (letting go of any selected drawing), so its markers
  outlive the popover: a press on one
  shuts the popover.

## How it is built

- `pine::inputs::points` pairs inputs into `PointInput`s; `model::pine::setup::InputSetup` is the
  state machine (pick, sheet, done). It holds only what was clicked or edited.
- `workspace/pine/setup` queues the setups. **A script being added is not on the chart**: the
  session owns the `PineInstance` (its id reserved with `ChartCard::reserve_instance_id`), and the
  card only gets a `SetupView` (chip, empty pane, point asked). Saving, sync, MCP, alerts and runs
  read `pine_instances()`, so none of them can see it. Finishing is one undo step; giving up leaves
  none.
- `ChartWorkspace::add_script` is the way a person adds a script (indicator picker, chart menus,
  Pine Studio, chart settings). `insert_script` adds without asking: MCP, which reports
  `confirm_inputs_at_default` instead.
- The card (`ui/chart/card/points`) draws the prompt and points and reports
  `SetupEvent::Picked { time_ms, price }`. Only a click answers; a drag still pans.
- A time past the data comes from `bucket::Calendar` through `TimeIndex`, so a stock's next bar is
  the next session's.

## Selecting an indicator

Every legend chip and list row works the same: a click selects, a double click opens the settings
where there are any (scripts, EMA), the eye and the x are as before, and the right-click menu holds
the rest (EMA period included). The selection is one per workspace
(`workspace/pine/selection.rs`), exclusive with the drawing selection; Esc and a click on an empty
plot let go. A selected Volume, Bollinger or trend-flip chip is only highlighted. Markers are drawn
live only (never in a snapshot) and claim the chart's own primary press, as drawing and zoom
gestures do, so dragging one never pans.

## Not done

- A click on a script's plotted line does not select it (TradingView does); only its chip does.
- `inline` inputs are not laid out on one row in the settings or the sheet.
- Time inputs are a text field, not a date picker.
- The Pine Studio preview does not ask; it uses its Inputs tab.
- Symbol change mid-pick, a second add mid-pick, a half-`confirm` pair and a reset on a running
  separate-pane script have not been checked on TradingView.
