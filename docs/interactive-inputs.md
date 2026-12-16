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

## Inline rows, as measured (2026-12-15)

Probed live on TradingView's Inputs tab with three scripts (`pine_studio::inputs::sections` follows
them and its tests carry them):

- Inputs with the same non-empty `inline` key **and the same declared `group`** share one row, in
  declaration order, **whether or not they are adjacent**: a later one moves up to the row of the
  first, past any inputs between. The row sits where its first input is.
- Group titles and keys match exactly: `G1` and `g1` are two sections, `X`, `x` and `x ` three
  keys. `group = ""` is no group.
- The same key in another group, or with no group, is another row. `inline = ""` is no key: each
  such input has a row of its own.
- A row reads `Title [field]  Title [field]`, left to right; an input alone on its row has its field
  at the right edge. TradingView warns (`CW10026`) when more than one input of a row has a title,
  as the fields then do not line up: title the first and leave the rest empty.
- An input with no `group` declared after a grouped one is shown under the group most recently
  *started* (a group met again does not count), after that group's own inputs, in declaration
  order: `a(G1) u(none) g(G2) b(G1) v(none)` reads G1: a, b, u; G2: g, v. Only the ungrouped ones
  before any group stay at the top, with no heading. Their `inline` keys still join across that
  split (two ungrouped inputs with one key share a row, wherever each would sit).

### Wrapping (probed 2026-12-16)

A row of eight inputs (bool, int, colour, string, float, source, timeframe, int) in the 550 px
settings dialog (510 px of content):

- An item is its title and its field together, and never splits. Items fill a line left to right
  and the first one that does not fit moves whole to the next line: `Enable, Length, Colour, Text`
  on line one (77 + 161 + 93 + 143 px, 12 px apart, exactly the 510 px), `Mult, Source, TF` on the
  second, `Another` alone on the third. Declaration order is kept; nothing is balanced.
- Fields keep one fixed width (100 px; a string longer than that is clipped, not squeezed), so no
  control ever overflows or shrinks to make room.
- A wrapped line starts 12 px in from the first line (the gap before each item is kept), so it has
  12 px less room. Lines are 8 px apart between their fields. We copy the indent
  (`INLINE_HANG`); we do not copy the 100 px text field, which also serves single inputs.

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
  card only gets a `SetupView` (legend row, empty pane, point asked). Saving, sync, MCP, alerts and runs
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

A click on a [legend row](indicator-legend.md) selects, a double click opens the settings where
there are any (scripts, EMA). The selection is one per workspace (`workspace/pine/selection.rs`),
exclusive with the drawing selection; Esc and a click on an empty plot let go. A selected Volume,
Bollinger or trend-flip row only keeps its buttons showing. Rows answer no pointer while a point is
being asked for. Markers are drawn
live only (never in a snapshot) and claim the chart's own primary press, as drawing and zoom
gestures do, so dragging one never pans.

## Not done

- A click on a script's plotted line does not select it (TradingView does); only its legend row does.
- Time inputs are a text field, not a date picker.
- The Pine Studio preview does not ask; it uses its Inputs tab.
- Symbol change mid-pick, a second add mid-pick, a half-`confirm` pair and a reset on a running
  separate-pane script have not been checked on TradingView.
