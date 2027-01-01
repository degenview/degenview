# Drawing tools

Thirty-three drawing tools beyond the Fibonacci and Gann tools and the ruler, in two flyout menus off the
strip: lines, channels and pitchforks (the trend line and sixteen more), and brushes, arrows and
shapes. They have the lifecycle TradingView users expect (place, preview, select, move, reshape,
restyle, label, edit coordinates, hide by timeframe, lock, undo, save). One interaction layer,
one style model and one geometry module serve all of them; a tool is a row in a table
(`Tool::spec`), not a code path.

The text, note and content tools (Text, Note, Price note, Pin, Table, Callout, Comment, Price label,
Signpost, Flag mark, Image, Post) are in a third flyout and are documented in
[Text, note and content tools](annotation-tools.md); they share everything below except what that page
says. The chart patterns, Elliott waves and cycles (XABCD, Cypher, Head and shoulders, ABCD, Triangle
pattern, Three drives; five Elliott waves; Cyclic lines, Time cycles, Sine line) are in a fourth, the
Patterns tile, and are documented in [Chart patterns, Elliott waves and cycles](pattern-tools.md). The forecasting,
volume and measurement tools (Long and Short position, Position forecast, Bars pattern, Ghost feed,
Sector; Anchored VWAP and two volume profiles; Price, Date and Date and price range) are in a fifth,
the Forecast tile, documented in [Forecasting, volume and measurement tools](forecast-tools.md). The
Fibonacci and Gann tools (retracement, extension, channel, time zone, speed resistance fan, trend-based
time, circles, spiral, speed resistance arcs, wedge, Pitchfan; Gann box, square fixed, square and fan) are
in a sixth, the Fibonacci and Gann tile, documented in [Fibonacci and Gann tools](fibonacci-gann-tools.md).

TradingView's own documentation and its Charting Library defaults are the reference. What they
state is marked **doc** or **lib**; what they do not state, and was chosen here, is marked
**inferred**. Nothing was compared pixel for pixel against TradingView (no access), so the visual
parity checklist at the end is a manual test matrix, not a result.

## Tool strip tiles

Every tile of the rail that opens a menu (Cursors, Lines, Fibonacci and Gann, Patterns, Forecasting,
Shapes, Text and notes) follows one rule, `tool_sidebar::flyout_tile`, so a click never means two
things. Observed on TradingView, signed in, on its Cursor, Trendline, Fib and Measure tiles:

- **The tile arms what it shows**, the last tool used from its menu, and opens nothing. Arming
  closes any menu that was open and takes the pointer from whatever was in hand.
- **A tile whose tool is already in hand opens its menu on the click**, and the next click shuts
  it; the tool stays armed. The Cursors tile is lit while nothing else is in hand, so the cursor is
  a tool in this rule: with a tool or Zoom In in hand its click picks the cursor, with the cursor
  in hand its click opens the cursor menu.
- **The arrow opens the menu and never arms**: the small triangle in the tile's bottom-right corner,
  a `FLYOUT_CORNER` square. TradingView's arrow is a strip down the tile's right edge; the corner is
  the app's choice, the behaviour is the same. It toggles the menu whatever is in hand. The Right
  arrow key does the same on a focused tile.
- **Picking a row arms it at once**, closes the menu and becomes what the tile shows.
- **Escape shuts an open menu and nothing else** (`close_menu_on_escape`, called first in
  `ChartWorkspace::ui`: egui closes a popup on Escape as the rail draws, so a call after the rail,
  in the grid, finds it already shut and the chart disarms the tool too; a frame test guards the order); the next Escape puts the tool down. Another tile's click closes the menu and arms.
- Single-tool tiles (Ruler, Zoom in) arm and stay armed: a second click does not put them down.
  The shortcuts and the favorites bar still toggle (`toggle_tool`); only the tiles never do.
- **Inferred, not seen:** TradingView arms a tool on a synthetic right-click of a tile; the app does
  nothing on a right-click (it used to open the menu), which keeps one gesture per meaning. Menu
  rows highlight no armed tool here.

## Lines, channels and pitchforks

The Lines tile (second on the strip) shows the last tool used from its menu and opens
LINES / CHANNELS / PITCHFORKS from its arrow (see [Tool strip tiles](#tool-strip-tiles)). The Fibonacci and
Gann tools have the tile below it and are in neither menu. Alt (Option on a Mac) with **T**, **H**, **V** and **C** arms
the trend line, horizontal line, vertical line and crossline (**doc**, community posts); **J** arms
the horizontal ray (TradingView's default, which no help page states: **inferred**). Hotkeys leave
a focused text field alone.

| Tool | Anchors / placement | What is drawn | Default (lib unless noted) |
|---|---|---|---|
| Trend line | 2 | segment, extend left/right (past the first / second anchor) | DegenView's own `#0A84FF` 1.5 px |
| Ray | 2 | from the first anchor through the second, on to the plot's edge | `#2962FF` 2 px, extend right on |
| Info line | 2 | trend line and a statistics box (price range, %, bars, time, distance, angle) | stats on and always shown |
| Extended line | 2 | through both anchors, no end | extend both on |
| Trend angle | 2 | trend line, a level reference, an arc and the angle in degrees | angle **inferred**: the line's rise to the right on screen, positive up |
| Horizontal line | 1 | across the plot at a price; price tag on the axis | price tag on, text above |
| Horizontal ray | 1 | from the origin to the right edge; price tag | price tag on |
| Vertical line | 1 | across the plot at a time; time tag on the axis | time tag on, text vertical |
| Crossline | 1 | both of the above through one point | both tags on |
| Parallel channel | 3: first edge (2), then a point on the second | second edge parallel at a price offset, middle line, 4 optional levels, fill | `#2962FF`, middle line dashed, fill 20 % |
| Regression trend | 2 (the bar range) | least squares of a price over the bars, bands at deviations, Pearson's R | source close, +2 / -2, base `rgba(242,54,69,.3)` dashed |
| Flat top/bottom | 3: sloped edge (2), then the level | sloped edge and a level one at the third click's price over the same times, fill | `#FF9800`, fill 20 % |
| Disjoint channel | 3: first edge (2), then the start of the second | two parallel edges with their own start and end times, fill | `#089981`, fill 20 % |
| Pitchfork | 3 | median from P1 through the middle of P2-P3; levels parallel to it | median `#F23645`; levels 0.5 and 1 on of nine, fill 20 % |
| Schiff | 3 | as above, from P1's time at the price halfway to P2 | (as Pitchfork) |
| Modified Schiff | 3 | as above, from the middle of P1-P2 in time and price | (as Pitchfork) |
| Inside | 3 | median from the middle of P1-P2 to P3; levels measured across P1-P2 | (as Pitchfork) |

What is **doc**: the anchor counts and click orders, the median constructions (TradingView's Auto
Pitchfork page), the inputs of the regression trend, the settings each tool lists. What is
**inferred**: how far an unextended pitchfork runs (`FORK_LENGTH`, two handle lengths), that the
Inside fork's levels are measured across P1-P2, that a disjoint channel's edges stay parallel, that
a flat channel's level edge spans the sloped edge's times, the population divisor of the
regression's deviation, fitting in logs on a logarithmic scale, and the angle's sign.

### Geometry

All of it is worked in screen space from the projected anchors (`ui::drawing::geometry::line`, pure, with
hand-worked fixtures). Lines are straight on every price scale, and midpoints, parallels and
ratios survive the chart's zoom and offset, so a fork or a channel keeps its shape when the chart
moves. Nothing derived is stored: a drawing holds its anchors and its style.

- **Lines with no end** are clipped to the plot exactly (Liang-Barsky on the line's parameter in
  `f64`, the range left open on an unbounded side), never drawn from a far-away coordinate; one
  that misses the plot is not built, so it cannot be picked. A zero-length line has no direction
  and draws nothing but its handles.
- **Parallel channel**: the second edge keeps the first edge's times and moves by a vertical price
  offset (a perpendicular one for a vertical first edge). Dragging an end of the first edge keeps
  the offset as drawn (where both ends stand on one bar, as worked at their exact times); the second
  edge's handle changes only the offset.
- **Flat channel**: the third anchor's time is kept at the middle of the first two, so only its
  price is its own. **Disjoint channel**: four anchors, the fourth read only for its time.
- **Pitchforks** (`line_geometry::fork`): the four constructions differ only in where the median
  starts and ends; level `r` is the median shifted by `r` half-bases on both sides, so level 1
  passes through P2 and P3 (P1 and P2 for Inside). The variant is part of the geometry, so the
  dialog switches it without redrawing and the pivots are kept.
- **Regression** (`model::drawings::regression`): ordinary least squares of the chosen source over the bars
  the two anchor times fall on, both ends included, with the bar position as x (so gaps follow
  what the chart shows). It reads the bars the chart draws, so a constructed chart type and a
  replay cut work and nothing after the replay cursor is read. The fit is cached in the cached
  screen shape; the cache key now includes the newest bar's open/high/low/close, so a live tick
  refits. Anchor prices are never read.
- **Text** along a line is turned to follow it (never upside down) by `TextShape`; its
  horizontal alignment places it along the visible stretch and its vertical alignment above, on or
  below. A vertical line's text reads up the line or across it (`TextOrientation`).
  Text set **on** the line is not struck through: a line's with vertical alignment Middle, a
  vertical line's centred across it (`TextPlace::Column`). The line is stroked around the text's
  turned box plus `CUT_MARGIN` (`Shown::room_on_line`, `geometry::line::cut_out`), every line it
  crosses (a channel's other edge is cut only where the box reaches it). Text above or below,
  hidden, being edited, or only the "Add text" invitation leaves the line whole. The box is the
  one `line_text_box` / `column_text_box` places the text by, so the gap cannot drift from the
  text. Pieces of line under 3 px left beside the text are not stroked (a stray dot). Dashes
  start afresh after the gap. **Measured on TradingView 2026-12-15** (built-in browser, canvas
  pixels): the line is cut on sloped, vertical and left-aligned text and behind a Fibonacci level's
  centred label, with about 7 px between glyphs and line each side (14 and 12 px type), hence
  `CUT_MARGIN` 6 from the laid-out box. A line sloped 32° left 6.5 px along the line each side of
  the glyphs, the same as a level one. The text and
  level labels are laid out before any line is stroked (`layout_labels`, `shown_in_place`).
  `text_gap_tests.rs` sweeps every tool and alignment; its ignored `text_gap_gallery` writes
  pictures (`DEGENVIEW_GALLERY_DIR=<dir>`).

### Text on lines, edited in place

A selected, unlocked line or channel that can carry text shows a faint "Add text" at the place the
text goes. A click on it, or on text it has, opens an editor there (an egui text field, so
selection, the clipboard and input methods are egui's). Return or leaving the field keeps the
text, Shift+Return adds a line, Escape drops the edit and is spent on it. The edit is one
`Replace` when it ends: one undo step, nothing written while typing, and the app's shortcuts
(Delete, undo, the tool hotkeys) leave the keys alone while the field has the keyboard. The
toolbar's Text button and the right-click menu open it too, and the dialog's Text tab edits the
same text.

### Storage and sync

- **Drawings belong to a market.** A chart keeps a separate set for every market it has shown
  (`Chart::drawings`, a `ChartDrawings`, reads as the set of the market on screen and holds the
  others by `InstrumentId::key()`; `workspace/chart/drawing_sets.rs`, which has every method that
  writes them). Changing the chart's symbol swaps the
  set and changing back restores it; two charts of one market keep their own. A ruler is not kept:
  it measures the market it was drawn on. Saved, a chart's drawings are still one flat array
  (`model::drawings::market::MarketDrawings`): each drawing's body names its `market` and carries
  `"since": 2` (`DRAWING_FORMAT`), so the layout's drawing records, their keys and ids are as before.
  A drawing that names no market (saved by a build before this one) is dropped when read. Ids are
  unique per chart across markets and random (`model::drawings::own`), so two Macs do not give
  their drawings one; `ChartDrawings::next_id` holds the next. When another Mac's layout is merged
  into an open tab, a drawing made here that takes the id of another (only ids counted by an older
  build do) is renumbered.
  Changing the symbol also drops what is in progress on the old market (`DrawingLayer::abandon`: a
  gesture, an inline text draft, a table cell, the open menu).
- The app has not shipped with the older forms, so nothing is kept for them: the trend line is a
  `Shape` with a `trend_line` geometry like every other line (it was a variant of its own), and a
  row saved by an earlier development build may be unreadable now.
- Every style field the new tools added is left out of a stored drawing while it holds its default
  (`skip_serializing_if`), so a rectangle does not carry nine pitchfork levels around in every
  layout and synced record.
- Drawings sync as part of saved layouts, one record each, as JSON: the new tools needed no change
  to the sync engine. Tests run all seventeen through two Macs on `MockCloud`, edit and delete
  them, and round-trip a trend line gaining and losing text. Real CloudKit and two real Macs were
  not exercised.
- A row this version cannot read (a tool from a newer build) is kept and written back untouched.
  `merge_remote_drawings` used to treat every such drawing as one drawing (their `id()` is 0); it
  now matches them by the id they were stored with.

## Trend line style

The trend line carries a `DrawingStyle` like the other lines: colour, width, pattern, extend left
and right, arrow ends, price labels, statistics and text. Its default is DegenView's own blue
1.5 px (`DrawingStyle::trend_line()`). It is projected by the same code as the other lines
(`ui/drawing/layer/line_shapes.rs`); the painter prolongs it to the plot edge and the hit test
follows the prolongation, and its ends can be grabbed without selecting it first. The properties
dialog edits it through the tool's capabilities. Drawings an MCP client makes use the same model
(see `docs/architecture/mcp.md`).

## Tools

| Tool | Anchors | Placement | Finish | Style offered | Doc / default |
|---|---|---|---|---|---|
| Brush | many | press, drag, release | release | colour, thickness | gesture inferred; orange kept (the app's own default) |
| Highlighter | many | press, drag, release | release | colour+opacity, thickness | doc gesture; lib `rgba(242,54,69,0.2)`, width 20 |
| Arrow marker | 2 | click, move, click (or drag) | 2nd anchor | colour, thickness, text | doc; lib `#1E53E5`, text 16 bold |
| Arrow | 2 | click-click or drag | 2nd anchor | colour, thickness, pattern, start and end heads, middle point, price labels, statistics, text | lib `#2962FF`, end head |
| Arrow mark up | 1 | click | the click | colour, text | doc fixed size; lib `#089981` |
| Arrow mark down | 1 | click | the click | colour, text | doc fixed size; lib `#CC2F3C` |
| Rectangle | 2 | click-click or drag, Shift = square | 2nd anchor | border, pattern, fill, middle line, extend left/right, text | doc; lib `#9c27b0`, fill 20 % |
| Rotated rectangle | 3 | edge start, edge end, width point | 3rd click | border, pattern, fill | doc; lib `#4caf50` |
| Path | any | click each | double-click, Return, Esc (≥ 2 points), right-click | colour, thickness, pattern, start and end heads | doc; lib `#2962FF`, end head |
| Circle | 2 | centre, then a radius point | 2nd click | border, pattern, fill, text | doc; lib `#FF9800` |
| Ellipse | 2 | bounding corners, Shift = circle | 2nd anchor | border, pattern, fill, text | doc Shift; corners inferred; lib `#F23645` |
| Polyline | any | click each; click the first point to close | double-click, Return, Esc, right-click (open) | border, pattern, fill (closed) | doc; lib `#00bcd4` |
| Triangle | 3 | 3 clicks | 3rd click | border, pattern, fill | doc anchors; lib `#089981` |
| Arc | 3 | start, end, curvature point | 3rd click | border, pattern, fill | inferred; lib `#e91e63` |
| Curve | 3 | start, end, control | 3rd click | line, pattern, heads, extend, fill | doc; lib `#2962FF`, no fill |
| Double curve | 4 | start, end, control 1, control 2 | 4th click | as Curve | doc; lib `#673ab7`, no fill |

Common to all: a floating toolbar and a properties dialog (Style, Text where the tool has text,
Coordinates, Visibility), a right-click menu, drag to move, handles to reshape, lock, hide,
duplicate, copy and paste style, stacking order, templates and a default style per tool.

## The model

`model/drawings/` is pure and has one place for each question:

| Where | What |
| --- | --- |
| `tool/` | One `ToolSpec` for each tool, in the file of its family (`lines`, `channels`, `notes`, `shapes`, `fibonacci`, `patterns`, `forecast`): its label, menu group, placement, capabilities, starting look, and its *outline*: what a finished drawing needs of its anchors and the geometry they make. A preview and the finished drawing come from the same outline |
| `geometry/` | The `Geometry` enum, the tool and anchors of each variant, and in `rules` which coordinates count, which follow others and when it is valid |
| `drawing.rs`, `style.rs`, `filing.rs` | One drawing: its geometry with its look, text, visibility, name and groups |
| `command.rs`, `groups/`, `patch.rs` | The edits a chart's drawings take, the Object tree's groups, and what undo takes back |
| `format/`, `market.rs`, `synced.rs` | How drawings are stored, and rows this build cannot read |

A new tool is one `ToolSpec`, one line in the `tools!` list of `tool/mod.rs` (which makes the `Tool`
enum, its menus and `Tool::spec`), and a `Geometry` variant where no existing one fits. The compiler
asks for the variant's tool and anchors, and the tool's icon. It does not ask about the places with a
default that suits most tools: `reads`, `align_followers` and `is_valid` in `geometry/rules.rs`,
`axis_values` and `summary` in `drawing.rs`, and the point names in
`ui/drawing/properties/coordinates.rs`. The tool's stored text is then added to
`format/testdata/saved_drawings.txt`, which pins what every drawing is saved as; a line already there
never changes.

## Geometry

Anchors are always market coordinates (time in milliseconds, price). Everything that is not a
coordinate is derived each frame, so a drawing follows pan, zoom, resize, a price-scale change and
a theme switch.

- **Rectangle**: opposite corners; stays axis-aligned. Extension continues to the plot edge in
  pixels computed per frame; the anchors never change.
- **Rotated rectangle**: two anchors for an edge and a third whose perpendicular distance sets the
  width. The other two corners are derived on screen, so it can never stop being a rectangle.
  Perpendicularity is in screen space, so the angle on screen follows the scales.
- **Circle**: centre and a point on the circumference. The radius is the on-screen distance, so it
  stays round when the axes are scaled (TradingView says the same of its circle).
- **Ellipse**: bounding-box corners; Shift squares the box during placement.
- **Arc**: the circular arc through three points. Collinear, coincident or enormous circles fall
  back to the straight chord.
- **Curve** and **double curve**: quadratic and cubic Béziers whose control points are anchors,
  flattened to within 0.25 px (at most 256 segments). A new curve is straight until its control
  is placed.
- **Arrow marks**: a fixed 20 × 26 px glyph whose tip sits 4 px from the anchor; never stretched
  by the price scale. Their text follows the mark's colour until it is given one of its own, as a
  wave's labels do (`DrawingStyle::recolor`). The style remembers that it has one
  (`TextStyle::own_color`), so the mark may take the same colour without taking the text along;
  picking the mark's colour for the text ties them together again.
- **Polygons**: filled with the **even-odd** rule, exactly, by horizontal bands split where edges
  cross. Concave and self-intersecting polylines fill and hit-test the same way; a pentagram has a
  hole.
- **Freehand strokes** are simplified (Ramer–Douglas–Peucker, 0.4 px) when the stroke ends, keeping
  the sampled anchors rather than a projection round trip. Display smooths them (two Chaikin
  passes).

All of it is pure functions on screen points in `ui/drawing/geometry/mod.rs`, tested without a window.

## Highlighter

A translucent stroke must have one alpha however the path crosses itself or bends tighter than its
own width, which a mesh of triangles cannot promise. Translucent freehand strokes are rasterized
into a coverage map on the physical pixel grid (a union by `max`, so overlap never adds up) and
painted as one image; edges are antialiased at any scale. Opaque strokes are a single mesh with
round caps and joins. Two separate strokes drawn over each other do darken, as on TradingView.

Strokes too big to hold as a map (over 12 M pixels or 60 M pixel visits) fall back to the mesh.

## Interaction

One controller (`ui/drawing/layer/`). A tool's `Placement` decides how anchors arrive:

- `Freehand`: drag. A click leaves a dot.
- `Single`: one click.
- `Points(n)`: a drag places the first two anchors, clicks place the rest; click-click works too.
- `Open`: a click adds a vertex; a double-click, Return, Esc (with at least two vertices),
  or a right-click on the plot or a script pane finishes; Backspace takes the last vertex back; a click near the first vertex of
  a polyline closes it. At most 5,000 vertices.

Esc, switching tool, losing window focus, or the card going unseen (another tab) abandons a draft
without a command, so a cancelled drawing is never an undo entry. A press and release within two
pixels of each other makes no shape. Only the primary button draws and pans.

A draft holds the pointer only while a press is held on the plot (`Gesture::holds_press`, which is
what `claims_drag` asks). What is drawn over the plot (the indicator legend's rows, the event markers, the
price axis's plus button) takes the pointer by a press made on it (`PressClaim`), never because a drag
crosses it, and gives way while a drawing or a measurement waits for its next point; so do the alert
lines, the paper and live order lines and the card of compared markets, which only paint then. A card
whose layer is skipped for a frame drops its gesture, so anything new over the plot must follow this.
Between two clicks the price axis, the time axis and the script panes are
dragged as ever and the draft stays. A drag begun off the plot is the chart's even when it ends on
the plot: it places no point. Measured on TradingView (web, signed in, 2026-12-05): with a trend
line half placed, both axes scale and the line stays half placed. **Different here:** there a drag
of the plot also pans while it sets the second point; here the draft's drag does not pan.

A middle click removes the drawing under the pointer, with any tool held and with the Eraser; on a
drawing that is part of the selection it removes the whole selection, by the same rule as Delete
(saved drawings come back with one undo step; a Ruler is a measurement and undo does not bring it
back; locked ones are asked about). A locked drawing is not a target; otherwise it finds drawings
as a click does ([below](#picking-and-moving)). Under Demonstration nothing is removed. Read from TradingView's code and
probed on its web chart (2026-12-09): the single, selected, locked and filled cases. **Different
here:** there a selection holding a locked drawing is left whole, without a question.

A middle click no drawing is under takes off the indicator under it, built-in or script, on the
price chart or in its own pane (one undo step). `ui/chart/card/indicator_hit.rs` runs each
indicator's own painter once more into a painter that shows nothing and tests the shapes: lines,
marks, labels and plot columns are targets; backgrounds, fills, box and band interiors and tables
are not. Where two meet the one painted on top goes
([draw order](chart-canvas.md#the-price-charts-sources)), and an indicator hidden under a candle is
out of reach. **Different here:** TradingView's middle click also removes a compared market, which this
one leaves.

## Picking and moving

Only with the cursor in hand (Cross, Dot or Arrow). With a drawing tool armed nothing lights up,
is selected or moves: a press places a point.

| | Rule |
|---|---|
| Line, outline, curve | within 3 pt plus half its width (`HIT_TOLERANCE`) |
| Handle | within 8 pt of its middle (`HANDLE_REACH`), on any unlocked drawing, selected or not |
| Inside of a rectangle, circle or ellipse | only while it is selected, filled or not |
| Other fills and shading (triangle, channel, Fibonacci, Gann, ranges) | never: a drag there pans |
| Surfaces that are the drawing (text boxes, tables, pictures, position zones) | always |
| Labels, statistics and drawing text (level names, pattern letters, readouts) | always |
| Two under the pointer | a handle before a body; then the selected before the rest, top down |

- The **press** selects, and a press on empty plot lets go of the selection, before any drag.
- A drag moves the whole selection; a handle drag reshapes that drawing and leaves it the only one
  selected.
- **Ctrl/⌘-click** adds or takes away; **Ctrl/⌘-drag** of a body moves a copy of the selection.
  Shift does not build a selection ([measuring](#measuring-with-shift)).
- **Ctrl/⌘-drag of empty chart** draws a selection box (`marquee.rs`). It selects what it
  touches, not only what lies wholly inside: whatever a click would pick a drawing by (lines,
  outlines, labels, text, surfaces that are the drawing), so not the inside of an unfilled or
  filled rectangle. It **adds** to the selection; an empty box keeps it; Escape mid-drag puts back
  what was selected. It takes the drawings of the pane it began on, hidden and other-timeframe
  ones excepted, locked ones included. A box begun on a drawing copies instead. Measured on
  TradingView's charting library demo (2026-12-31).
- With several selected, the floating toolbar sets line, fill, border and text colour, width and
  line style on every unlocked one that has it (`Look` in `menu.rs`). Drawings that differ show a
  two-colour swatch or "Mixed". One drag of a picker is one undo step, and it changes no tool's
  defaults.
- A locked drawing is selected but does not move: the drag pans.
- A drag or an arrow move is stored with `ReplaceUnchanged`: only if its drawings are still what
  it started from, so an undo, another Mac or an MCP client is not written over. The preview
  drops as soon as the change is seen.
- Undo or Redo during a move settles it first: a held arrow's move is stored, so it is the step
  taken back; a drag is dropped. Neither leaves an edit to be stored afterwards, which would
  empty Redo.
- **Arrow keys** move the selection: Left and Right by one candle, Up and Down by one tick of the
  price (`nudge.rs`), as TradingView (measured on its charting library demo, 2026-12-19). The tick
  is a future's or pair's own (`Contract::tick`), else the one a custom series declares, else its quoted places, else a share's cent (0.0001 below 1),
  else the one its candles are written in (`DataSource::price_step`). Candles alone would not do
  for shares: Yahoo's AAPL reads 0.01 on daily bars and 0.0001 on 1-minute ones.
  On a logarithmic scale the first point moves by the tick and the others by
  the same ratio. Locked drawings and ones not on screen stay. A table pinned to the screen moves
  10 px (not measured). **Different here:** a held key is one gesture, as a drag is, stored once as
  one undo step, and Escape puts the drawings back (TradingView stores every key repeat as a step
  of its own, which would fill our 200-step history); only plain arrows move drawings
  (TradingView also answers with Shift, Alt, Ctrl or ⌘, which are replay and scroll keys here).
- Pointer: the hand on a body or a locked drawing, the arrow on a point handle, resize arrows on
  box edges and corners, the grabbing hand while moving. Hovered and selected drawings show their
  handles.

Measured on TradingView (web, signed in, 2026-12-11), from its page code and by pointer events on
trend lines, rectangles, circles, ellipses and its other shapes. Only the painter can size words, so
the layer keeps where it painted them (`plates`, `text_boxes`). **Different here:** a drag starts
after egui's 6 pt rather than TradingView's 5 pt (across plus down); touch has the mouse's margins.
Handle pointers
there, mirrored: the plain arrow on most points, resize arrows on a rectangle's box, on a position's
target, stop and width ([handles](forecast-tools.md)), on a parallel channel's width and, turned
with its tilt, on a rotated rectangle's width.

A handle is filled with the chart's background and outlined in a thin neutral that stands off it,
whatever the drawing's colour or the app's theme: a ring, or a rounded square where it changes one
side alone (the middle of a box's or channel's side, a note's width). A control point's fill is see-through. There is no glow
around a hovered or selected drawing: the handles mark it, and a locked one gets a thin frame.

Each shape has the handles its geometry needs (eight on a rectangle or ellipse, a radius handle on
a circle, three on a rotated rectangle with the width handle on the far edge, vertices on paths,
hollow control points on curves).

## Points on the axes

A selected drawing names its points on both axes, as TradingView's does (measured on its live
chart, 2026-12-28: rectangle, price range, date range and trend line, only while selected):

- A tag for each price and each time, in the line's colour, and a tint over the stretch between
  the lowest and highest on each axis (`Drawing::axis_values`, `DrawingLayer::mark_axes`). A time
  tag names the bar the point is drawn on, so two points on one bar share a tag.
- Every drawing with placed points, in the plot and on a script pane. Freehand strokes have none.
  A coordinate the shape does not use is left out: a horizontal line has no time, a vertical line
  no price, a rotated rectangle's width point neither.
- Price tags close together move apart; time tags overlap.
- A drawing scrolled out of sight keeps the tags and tint of whatever is still on the axis.

Unlike TradingView, whose tags and tint are its selection blue, ours take the drawing's colour.
With several drawings selected none is marked, as none shows handles.

## Favorites

A star at the right end of every row of the six flyouts stars that tool (`Tool::GROUPED`, so a tool
added there gets one; the ruler has no row), and every row of the cursor menu stars that cursor
([Chart cursors](chart-cursors.md#favorites)). Starred tools and cursors show in a small floating
bar over the window: a grip of dots, then one button per favorite.

- **Doc** (TradingView's help on favoriting, not detailed): a star beside a tool in the dropdown adds it
  to a separate floating panel. Third-party posts say the panel can be moved and that a star toggle hides
  it. **Inferred**, not stated anywhere read: the grip, the default place (centred near the top of the
  chart area), the order (the order starred; unstarring and starring again moves a tool to the end), dragging
  a button to change it,
  and hiding through a right-click on the bar ("Hide favorites toolbar"). Nothing was compared with
  TradingView.
- **Order.** A button dragged along the bar moves its favorite to the gap marked by a line; let go
  more than half a button past the row, or on Escape, it stays. egui tracks the drag, and the bar
  asks for one move (`Reorder { item, before }`), which `Store::move_favorite` makes to the list as
  saved by then (`FavoriteTools::move_before`), so names this build does not know stay put. The
  order is the stored list's, so it syncs with it (last writer wins).
- **One tool choice.** A button goes through `ChartWorkspace::toggle_tool`, the call a rail tile uses, and the
  bar lights the tab's armed tool (`DrawingTools::active`), so the rail, the menus and the bar cannot
  disagree. Starring or unstarring never changes what is armed. Pressing the lit button puts the tool
  down, as a rail tile does.
- **Stars.** The star is a target of its own, made after the row, so a click on it never picks the tool,
  and the menu stays open (`PopupCloseBehavior::CloseOnClickOutside`; picking a row closes it itself).
  The bar changes at once: the stars are read through `Store::drawing_favorites_cached`, which rebuilds
  after any write, so another window shows them too.
- **Stored.** `drawing.favorites` is a list of tool names (the variant names `drawing.prefs` uses; a cursor is `cursor:` and its name) and syncs;
  `drawing.favoritesBar` is the place and a hidden flag and stays on the device (`store::drawing_favorites`,
  `model::drawings::favorites`). A name this build does not know is kept when the list is written and
  left out of the bar. Starring a tool shows a hidden bar again.
- **Place.** The bar starts centred near the top of the charts' area and can be dragged anywhere in the
  window below the tab strip: over the toolbar, the replay bar, the tool rail or a side panel, not only the
  charts. The place is the share of the room the bar has to move in (0 top-left, 1 bottom-right) of that
  whole area (`BarPrefs::window`), so a resized window keeps it inside; a bar bigger than that room sits at
  its corner, and a chart area too small for it hides it. A place saved before the bar could leave the
  charts (no `window` flag) is read as a share of the charts' area, so it comes back where it was left, and
  the next move saves a window place. It is saved when the grip is let go, not while it moves. The bar is
  not shown while a portion of the chart is being selected or a replay start is being picked. Over the
  toolbar it covers what is under it, as any floating bar does; drag it away to reach that.
- **Escape.** An open menu of the bar takes Escape first (`favorites_bar::close_menu_on_escape`, called first in
  `ChartWorkspace::ui`, before any panel draws): it closes the menu and spends the key, so a draft, the armed tool and the
  selection behind it stay as they were.
- **Layer.** The bar, the selected drawing's toolbar, the in-place text editor and the script point prompt
  are `kit::CHART_FLOAT_ORDER` areas: above the charts, below every popup, menu, dialog (Drawing
  properties among them) and sheet. So a flyout open while its first star makes the bar appear keeps the
  pointer. The toolbar stays above the bar (a sublayer of it); otherwise the latest shown or clicked of
  these is on top.
- **Not done.** No keyboard way to reorder, no per-chart list, no star on the ruler or Zoom In.

## Points stand on bars

The time of a placed or dragged point is the open of the bar under the pointer, empty space past
either end included: the bar the crosshair's column stands on (`Projection::bar_anchor`). The price
is the pointer's own. A drawing dragged whole (and a note's label) steps by the bars the pointer
crosses. A duplicate moves at least one bar across.

A point whose bar changes takes the open of its new bar; one whose bar stays keeps the time it had
(`TimeIndex::kept`): moving a daily drawing up on the weekly chart loses no day, moving it across
puts it on the weeks' first days. Measured on TradingView (Advanced Charts demo, AAPL, 27 December
2026) for a line moved across, moved up or down and with one end dragged, and for a brush stroke and
a path moved across; arrow keys, box corners, widths and pastes follow the same rule here
(**inferred**). So what lies inside one longer bar is flat once it is moved across there: a week's
brush stroke moved on the weekly chart has one time for all its points, on the daily one too, as on
TradingView. Undo brings the shape back.

The stored time never changes with the timeframe. It is drawn on the middle of the bar that holds
it, the latest bar to open no later, as on TradingView (`TimeIndex::index_of`): a low marked on a
daily chart is on its week's bar on the weekly one, and back in its place on the daily one. A tag
on the time axis names the bar the line stands on. What a
drawing reads from the bars (a regression, a volume profile, a position's outcome) starts and ends
on those bars. `Calendar::resolve` reads the stamps for this: a bar of a day or longer is stamped
with its date, not with its first trade, so a stock's day (midnight, in New York or UTC) is that
day's 09:30 bar on an hourly chart, a week that begins on a holiday is the Tuesday, and a future's
Sunday evening is Monday's daily bar. Where the loaded history begins within a stock's day, that
day is the first bar there is, until older bars say otherwise. The hours after a stock's close are on
its last bar. Without a
calendar, a time past the data is on the nearest bar counted at the average interval (a line
chart's points: at their usual spacing at that end, [Linked charts](chart-sync.md)). A date's stamp
is taken for the bar that opens at it where there can be one: the app writes the day of a Yahoo
future or pair at 00:00 UTC, hours after it opened, and that is the bar of that hour on an hourly
chart; so is New York midnight on a stock's 24 hour chart, and 00:00 UTC on one with extended hours.
The other way round, a time of 00:00 UTC is read as a date on a stock's daily and longer charts, so
in winter a point set on the 19:00 bar of the extended hours is on the next session's day there, and
one set on a Friday evening on Monday's and on the next week's bar.

`Projection::anchor` and its inverse `exact_point` stay exact, for what belongs to no bar
(`Geometry::stands_on_bars`): the corner of a picture or a post's card, worked out from its size,
and strokes saved before `smooth`. A pinned table let loose goes to the bar its corner is over. A
point held to a shape (Shift's square and 45 degree line, the fixed Gann square) takes its bar first
and its height follows (`Projection::on_column`), so the shape stays exact and a square's side is a
whole number of bars. A held shape with any width keeps at least one bar of it (the next bar over,
or the other side at the plot's edge), so a short drag cannot leave a square too narrow to draw.

The magnet takes the bar from that column, but the weak magnet's 20 px radius is measured from the
pointer itself.

### Brush and Highlighter

A stroke's samples stand on bars too: one where the pointer enters a bar, another each time the
price has moved 2 px from the last, none thinned away afterwards. It is drawn along TradingView's
curve (`geometry::brush_curve`): each segment cut into 5, each of those points the mean of its
neighbours at offsets -4..=3 (weights 2,1,1,1,2,1,1,1 over 10, ends repeated), the stroke's own
last point after them. Only a stroke carrying `smooth` is drawn so: new ones and those imported
from TradingView. Strokes saved before have thinned samples that the curve would pull out of shape,
and keep the Chaikin rounding. A build that does not know the field draws a new stroke the old way
and drops the field if it saves the drawing again.

### Against TradingView

Observed live (BTCUSDT 1m, magnet off, 2026-12-04): trend line points land mid-bar, a dragged end
steps bar to bar, a dragged line moves in whole bars. The brush's stored points (`getPoints`) carry
bar times, its `smooth` property is 5, and synthetic pointer moves 1 px apart left one point per bar
across and one every 2 to 3 px of price. The curve was measured from the vertices it draws on its
canvas for strokes made with `createMultipointShape`; the test
`a_brush_curve_is_the_one_tradingview_draws` holds them.

On 2026-12-05: pointer steps of 0.25 to 2.6 px never left two brush samples closer than 2 px;
flag, note, table, text and arrow mark placed at different places within one bar all took that bar's
time; and a trend line under Shift was 45 degrees to the pixel after taking its bar. **Not
measured:** pictures, and whether the 5 steps change with another `smooth` value.

## Magnet and Keep drawing

The strip's magnet cycles Off → Weak → Strong. Strong snaps an anchor to the open, high, low or
close of the nearest bar; Weak only within 20 px. Holding ⌘/Ctrl turns it on when it is off and off
when it is on (**doc**). It acts on the hover crosshair while a non-freehand tool or handle drag is
active, on placement and on handle drags, never on freehand samples or on moving a whole drawing, and
it reads the constructed bars the chart draws (Renko bricks…) cut at
the replay cursor, so it cannot reach a bar replay has not shown.

Keep drawing (off by default, as TradingView's "Stay in drawing mode" is) stays on the tool after
a drawing; off returns to the crosshair. Magnet, keep drawing and the grouped tile's tool persist.
It is stored as `keep_tool` in `drawing.prefs`: the `keep_drawing` of older builds defaulted to on
and was saved with any other option, so it is not read, and everyone started from off once.

The ruler is read after it is placed, so with Keep drawing off it stays armed and on screen until
the next click or drag on a plot, of its own card or another of the tab, which puts the tool down and
takes the measurement with it (`ends_measurement` in the layer, told of the other cards by
`DrawingFrame::ruler_on_tab`; `ChartWorkspace::put_down_tool`). The report asked for this; it was not
observed on TradingView. On, that click takes the measurement off and starts another
(`replace_measurement`), so one finished measurement is on screen at a time: seen on TradingView
(web, 2026-12-22), where the last one goes at the first point of the next. A press anywhere on another
card of the tab takes it off too, as it does one made with Shift (not checked on TradingView).

The cursor menu on the strip's first tile has an Eraser that removes drawings by clicking or
sweeping over them; see [Chart cursors](chart-cursors.md).

## Shift on lines and channels

Shift holds the second anchor of a trend line, ray, info line, extended line, trend angle, arrow,
arrow marker and the three channels on a multiple of 45 degrees around the first (`snaps_angle`),
while it is placed and while that end is dragged (`edit::shift_held`). Only the baseline is held:
a channel's width point is free (`baseline` hands `held` the first anchor only while the second is
placed). The held end goes through `keep_channel_width` like any other edit.

Shift and a drag of a drawing's body hold it to the axis the pointer has travelled further
along, taken afresh every frame (`edit::held_to_axis`). Shift may be down from the press: with a
selection a drawing's end or body drags then (`begin_drag`), while with nothing selected a
Shift-drag over a drawing [measures](#measuring-with-shift) and moves nothing.

Measured on TradingView (web, signed in, 2026-12-09, by pointer events with Shift): the trend
line, info line, ray, extended line, trend angle and the parallel, flat and disjoint channels
place their second point level under Shift and take it level when an end is dragged; a channel's
third point is the same with and without Shift; the pitchfork, Schiff and inside pitchfork place
their points the same with and without Shift; a body drag under Shift moves along the axis of the
pointer's travel from the press, and one that swings past the diagonal changes axis; with
Shift down at the press a selected drawing drags (an end level, the body along an axis), an
unselected one neither drags nor is selected, and a Shift-click leaves a selected one selected.
Run again in the desktop app with a real mouse and Shift key (2026-12-09): the level second
point, the level end drag, the body axis and the unsnapped pitchfork matched. **Not measured:** Shift on a pitchfork's handles, a regression trend's ends, and arrow and arrow marker.

## Measuring with Shift

With the cursor in hand (Cross, Dot or Arrow), **Shift and a drag**, or **Shift+click, move and
click**, on empty plot (which lets go of any selection) or over a drawing while nothing is selected, shows the Ruler's box and readout without arming the Ruler
(`ui/drawing/layer/measure.rs`). Its points land where the Ruler's would, magnet included: Shift is
the gesture here and does not turn the magnet off.

It is the layer's own view state, never a `Drawing`: no command, no undo step, nothing saved,
synced, listed by the Object tree or MCP. A picture of the chart shows it, as it shows the chart.

| Input | Measurement being placed | Finished measurement |
|---|---|---|
| Click, with or without Shift | sets the second point | removes it; the click does nothing else |
| Shift+click on empty plot | sets the second point | removes it and starts the next |
| Shift+click on a drawing | sets the second point | removes it; starts the next with nothing selected, else selects the drawing |
| Drag the plot | places the second point (no pan) | removes it and pans |
| Drag an axis | scales as usual; it stays | the same |
| Escape, right-click | removes it (no menu) | the same |
| Another tool, cursor, market or timeframe | removes it | the same |
| A press anywhere on another card of the tab (plot, axis, pane, header; any button) | removes it | the same |

A click means the modifiers recorded on its button event, not the frame's last ones. A picture of the
chart shows the measurement with **Hide all drawings** on too, as the chart does.

Losing window focus drops one being placed and keeps a finished one. With a selection, Shift on a
drawing or its handles is that drawing's (a click selects it, a drag moves it held to an axis or
angle), and with a tool armed it still constrains. Escape is spent on the measurement, not on the selection behind it.

Measured on TradingView (web, signed in, 2026-12-05): Shift+click starts it, the pointer is followed
without Shift, the next click (Shift or not) sets the end, then a click removes it, a Shift+click
starts the next, a drag pans and removes it, and Escape and a right-click remove it with no menu.
**Different here:** press-drag-release with Shift finishes the measurement in one gesture; the
TradingView article describes only the clicks. In the TradingView desktop app (2026-12-09, real
mouse) a Shift-drag over an unselected line starts the measurement. **Not verified on
TradingView:** the other cursors.

## Styles, text, templates

`DrawingStyle` (`model/drawings/style.rs`) holds stroke, fill, text style, extension, middle line,
heads, middle point, price labels and statistics, every field with a serde default and
`sanitized()` on every write. `Tool::spec().caps` lists what a tool offers; the toolbar and the
dialog read it, so a control a tool cannot honour is never shown.

The label inside a rectangle, circle or ellipse (`TextPlace::Label`) wraps at the shape's width, but
only between words: in a shape narrower than a word, as after zooming out, it is wider than the
shape instead. Kana and Chinese break between characters, but a line is never narrower than four of them. Text boxes of their own width (notes, table
cells) still break a word that does not fit.

Templates (`model/drawings/template.rs`, `store/drawing_template.rs`) save a tool's style and its
text, never its coordinates or visibility, and apply to the same tool only. Applying one replaces
the drawing's text with the template's, and an empty one clears it
(`DrawingProperties::apply_template`; measured on TradingView, 2026-12-19, signed in, on Trendline
and Text). A template that saved no text at all (`text: None`: from before templates held any, or of
a tool without text) leaves it alone. A tool's default style is kept in the `drawing.defaults`
setting. "Save as template…" under a name the tool already has (ignoring case) asks "Replace …?"
first (`TemplateBook::named`, `save_over`): Replace gives that template the drawing's style and text
and keeps its name and id; a rename onto a used name stays an error. They are separate from chart
appearance templates and share only the naming rules. Like the chart templates, the store re-reads
the table before every write and refuses to write over a row it cannot decode.

The floating toolbar of one selected, unlocked drawing starts with a **Templates** button, as on
TradingView: "Save as template…" (a small dialog, `ui/drawing/template_save.rs`, with the same
"Replace …?" question as the properties dialog), "Reset to the default style" and the tool's saved
templates. A pick is one `DrawingCommand::Style`: one undo step, and remembered as the tool's last
look like any other restyle.

"Reset to the default style", there and in the properties dialog, gives the **built-in** look
(`Tool::default_style`), never the stored default: that is the last look given to any drawing of the
tool (next paragraph), so going back to it would often change nothing. TradingView's "Apply default
drawing template" does the same, and the next new drawing takes that look (measured on its
Trading Platform demo, 2026-12-31: a trend line at 4 px went back to 2 px).

**The last look a user gave a tool is its next default** (measured on TradingView, 2026-12-02, signed
in, on the Trendline and Ray). Picking 4 px in the floating toolbar, or in the Settings dialog's Style
tab, makes the next trend line 4 px; the colour stuck the same way. It is per tool (a ray stayed at
its own 2 px until its thickness was changed, then kept the 3 px picked), leaves drawings already on
the chart as they are and survives a reload. Here `ChartWorkspace::remember_restyle` writes the
restyled drawing's whole `DrawingStyle` as the tool's default. A restyle is a
`DrawingCommand::Style`: from the toolbar, Paste style, and the dialog on OK when its user chose a
look there (`DrawingProperties::has_new_look`; moving an anchor or editing the text is none, and
after Forget default only a later change counts). A toolbar restyle of several selected drawings sets
no default (`remember: false`). `DrawingTemplateStore::remember` compares with the stored defaults, not
a tab's copy of them.

**Taking a restyle back is a restyle too** (measured on TradingView's Trading Platform demo,
2026-12-31, on a trend line). Undo gives the next line the look it puts back on the drawing, not the
default from before: with a line at 4 px and the default at 1 px, set that line to 3 px and undo, and
the next line is 4 px. Redo gives it 3 px again. So the undo step records which drawings got a
chosen look (`DrawingPatch::restyling`), and stepping through it either way remembers what it puts
on them; undoing a move, an add, a delete, a restyle of several or an edit that is no restyle (an MCP
client's) changes no default. The dialog's Cancel does the same after a look was changed in it: with a 4 px line and a
2 px default, pick 1 px and Cancel, and the next line is 4 px. Cancel without a change leaves the
default alone, and so does Cancel after "Make default" or "Forget default" there
(`DrawingProperties::cancel_restores_look`; those two have no TradingView twin and are not undone).

**Inferred, not probed:** that every other style field
(dash, extension, heads, text style) is kept the same way, which follows from TradingView saving the
drawing's properties; Reset and Forget default in the dialog's template menu still work.

The properties dialog follows the chart settings pages: every card of a page sits 8 px apart,
a page with more than one group of controls titles each group (Line, Arrowheads, Shape, Extend,
Details, Statistics; Text, Font, Alignment), and the right-hand inputs share one 24 px height and
a 130 px outer width. A heading restores the card spacing it tightens for its subtitle
(`Page::section`), a card without a hint is not given an empty one (`toggle_row`), and the page
keeps the height of the tallest tab seen so switching tabs does not resize the dialog.

A press outside the dialog closes it and keeps the edits, as OK does; Cancel and Escape discard
them (see above for what that leaves the tool's default at). As on TradingView (measured 2026-12-27, signed in, on Trendline: plain, Extend and Template
menus, colour picker, template name prompt), one press outside closes an open menu, picker,
calendar or template question together with the dialog. A press on one of those is a press on the
dialog. The calendar and the replace question were not measured there; they follow the same rule.

## Arrow statistics

Price range, percent change, bars, time and distance reuse the ruler's formatting
(`RulerReadout`, the chart's price format). **Distance** is the signed number of bars from start to
end (TradingView: "distance in periods"). **Angle** is the arrow's direction as drawn on screen;
TradingView does not document its formula, so this is inferred. Pips are not offered: no market
here has a pip convention to follow.

## Persistence and undo

Drawings are saved with their chart (every market's, see Storage and sync) in the existing session
and saved layouts; new fields default. A chart's drawings decode one by one
(`model::drawings::lenient`): a row this version cannot read, such as a tool from a newer build,
stays in the list as `Drawing::Unreadable` and is written back byte for byte, instead of costing
the whole tab or layout. Geometry with a non-finite number or too few points is treated the same.

Undo is the workspace's stack of steps. A drawing step holds what a batch did drawing by drawing
(`model::drawings::patch`): taking it back restores a drawing only while it is still as the step
left it, so a change from another tab or Mac is never undone, and merging one in keeps the steps.
The stacking order goes back only if nobody else restacked. One batch of commands is one
step; a batch that changes nothing, or only the transient ruler, is none. Restyles that arrive in
a burst (dragging a colour picker) merge into one step (800 ms, same drawing). The properties
dialog edits a copy shown live and commits once.

The drawing layer paints the queued commands' resulting state in the same frame that input
produces them, using the same command application as the workspace. A drag includes the pointer's
release position, so its final preview and committed geometry meet without an intermediate frame
of the old drawing. Persistence and undo remain the workspace's responsibility.

A change to a chart's own drawings marks the saved layout unsaved, like any other layout edit:
opening another layout asks first, and an Autosave layout writes it. Unsaved means different from
what is saved (`ChartWorkspace::is_dirty`), so undoing back to that clears it. Shared drawings are
stored as they are made and never mark a layout. The session saves drawings every 10 s.

### Shared drawings

A drawing is either the chart's own or shared: a row of its own (`model::drawings::synced`) that
every chart of its market shows, in one layout or everywhere. As on TradingView, whose three
modes these are:

| Mode | Shows on | `Reach` |
| --- | --- | --- |
| No sync | the chart it was drawn on | `None` |
| Sync in layout | every chart of the market in the layout | `Layout` |
| Sync globally | every chart of the market: other layouts and Macs too | `Global` |

The market includes the exchange, so spot and perpetual stay apart.

* **Choosing.** The tool strip's globe sets the mode new drawings take (`DrawingPrefs::sync`,
  synced between Macs; Sync in layout unless chosen otherwise). A drawing's own mode is changed
  from its menu on the chart or in the Object tree, which marks shared drawings.
* **One set of options.** The default mode, the magnet and the strip's other options are the
  app's, not a tab's: every tab takes up a change when it next draws
  (`ChartWorkspace::sync_drawing_prefs`) and writes only what it changed itself.
* **Moving between own and shared** gives the drawing a new id (`DrawingCommand::Share`): the two
  are numbered apart. Taking a drawing out of sync leaves it on the chart it was changed on.
* **A group has one mode.** Changing a member changes the group; grouping drawings of different
  modes shares them all as far as the furthest, so none leaves a chart.
* **Copies** (duplicate, paste) are shared as the original is.
* **Remove all drawings** removes shared ones from every chart; its question says how many.
  Hide all is a view setting and Lock all locks what the tab shows.

* **In memory** a shared drawing says how far in `Filing::reach`, which is not written: its row's
  scope is. So a copy, a menu or an undo need nothing else.
* **One list.** `ChartDrawings` derefs to the chart's own and the shared drawings merged, so the
  renderer, Object tree, snapshot and MCP see one list. Edits go through `apply`, which says what
  to write to the shared rows. An id from `FIRST_ID` (2^32) up is a shared drawing.
* **Stacking.** One order for both. A shared row carries a number (`z`); an own drawing carries one
  (`filing.z`) only where its place among the shared ones needs it, so a chart that shares nothing
  is written as before (`model::drawings::layers`). A shared row's number is read by every chart,
  so an edit changes as few as it can, and undo puts back those it changed. A group is where its
  lowest drawing is: the numbers of the others say only their order within it.
* **Published at once**, autosave on or off. Every tab reads the rows again when the store's
  `synced_revision` moves (`workspace::drawing::shared`), which iCloud's changes move too.
* **Undo** takes a shared drawing back like an own one: the same patch, written to its row. A
  chart remembers how far a drawing is shared (`Reach`), not which layout, so a step undone after
  a save or a layout's deletion lands in the layout the tab is on now.
* **Unsaved tab.** What is shared within a layout stays in the tab (`PersistedWorkspace::shared`)
  until the first save names one. Saving a copy of a layout copies its shared drawings under new
  ids; deleting the open layout leaves them to the tab. A tab whose layout was deleted elsewhere
  (another tab, another Mac) becomes unsaved too, and keeps copies under new ids.

## Replay, synthetic charts, panes

Drawings project through the bars the chart draws: the constructed series on Renko, Kagi and the
others, and the replay-truncated candles during replay. A time is on the bar that holds it. Times
beyond the data count the bars the series can have there (`bucket::Calendar`: a stock's nights and
weekends and holidays are none, a half day holds fewer; a currency pair's weekend holds none); bars
that follow no clock the app knows (a price-based chart type, Oanda's weekend-closed markets:
`DataSource::bar_clock`) extrapolate at their average interval, and a line chart's points at their
usual spacing at that end ([Linked charts](chart-sync.md)). So a drawing anchored after the replay
cursor stays where it is. Changing the chart type, the timeframe or the replay position never rewrites an
anchor; per-timeframe visibility is only a predicate on what is shown.

Visibility is a `u8` mask with one fixed bit per `VisibilityRow` (Hours 0, Days 1, Weeks 2, Months 3,
Quarters 4, Years 5, Minutes 6); a timeframe is shown under its row (`VisibilityRow::of`: minutes,
hours, days, weeks, 1-2M Months, 3-6M Quarters, 7-12M Years; seconds share the Minutes row, since the
mask has no bit left, and its label reads "Second and minute candles"), and the page lists the seven rows in
the order Minutes, Hours, Days, Weeks, Months, Quarters, Years. Bit 7 marks a mask written with
the Minutes bit. A mask without it was saved before minutes existed (the old "every timeframe" is
`63`): its minutes follow its Hours bit, so such a drawing is still visible wherever it was and
on minutes if it showed on hours. The last visible row cannot be hidden.
An anchor's time is edited through the shared date picker (`kit::date_picker`), which steps hours and minutes: on a chart of seconds an anchor nobody touched keeps its exact time, and one the user picks again lands on a whole minute. The picker has no seconds stepper.

### Drawing on indicator panes

Drawings can sit on a script's pane (RSI, MACD, your own Pine), as on TradingView (measured live
2026-12-21 on a BTCUSDT 15m chart with an RSI pane; closes issue #974).

- **Which pane.** `Filing::pane` (`Drawing::pane()`, `set_pane`) holds the `PineInstance::id` of the
  script, `None` on the price plot; a `Ruler` carries it as its own field. The first click fixes the
  pane and the layer's `engaged` pane holds it until the gesture, measurement or sweep ends; later
  points and endpoint drags clamp to that pane's plot; a body drag never moves the drawing to
  another pane. Anchors are in the pane's own values (RSI 36.95), so they may be zero or negative on
  a log chart; nothing converts them to a price.
- **One projection per pane.** `Projection::pane` is `None` for the price plot; a pane's holds its
  own `PriceScale` (`readable_pane_scale`) and plot (`pane_plot`). `DrawingFrame::pane` says which
  one the layer works on, and `DrawingFrame::shows` is the one predicate for what is seen and
  picked there. The card runs `DrawingLayer::update` once a frame, on `engaged_pane()` or else the
  pane under the pointer (`ChartCard::update_drawings`), and paints each pane in two passes
  (`Pass::Under` before the script's plots, `Pass::Over` for handles, drafts and measurements),
  between `begin_paint` and `end_paint`. TradingView puts a pane's drawings under the study's plot
  (z -15000..-10625, study -10000); the main pane's go over the series.
- **Lines across panes.** A vertical line or crossline belongs to the pane clicked, but its vertical
  segment is painted in every pane and a vertical line is picked and edited from any of them (a
  crossline's horizontal part, which has a value of one pane, only on its own).
- **Price-chart only.** Tools that read the candles (`Tool::reads_candles`: regression trend, long and
  short position, position forecast, bars pattern, ghost feed, anchored VWAP, both volume profiles)
  are refused over a pane (the pointer shows "not allowed"). TradingView accepts them and plots
  price values on the pane's scale; that was judged a bug to copy.
- **No magnet, no price alert, no sharing.** `Projection::bar_anchor` does not snap on a pane (TradingView's
  weak magnet did not take the RSI line either). "Add alert at this price" is offered on price drawings
  only. A pane's drawings take `own_next_id` ids and the menu offers no share levels (TradingView:
  `isSynchronizable()` is true only for the main series' drawings), so they never reach another chart.
- **Removal and undo.** A script that leaves the chart takes its drawings with it (TradingView does
  the same), in every market the chart holds. `ChartDrawings::follow_panes`, run each frame by
  `follow_shared_drawings`, sets them aside under the script's id (`buried`, in memory, never saved,
  64 at most) and gives them back when a script of that id returns, which is what undoing the
  removal does (ids are never reused within a session). Hiding the script keeps
  them and keeps drawing them, as TradingView does. A hidden script does not run, and one that
  failed, or has not answered since it was edited, has no output either, so the card remembers the
  output each pane drew last (`ChartCard::pane_scales`, in memory; a removed script's stays for the
  undo, until more than 16 are kept). `ChartCard::held_pane_scales` hands it to the frame as
  `FrameData::held_panes` for every pane with no output of its own. That output is only a scale:
  nothing of the script is drawn from it, it adds no label width to the axis and the values
  tooltip ignores it. A chart opened with the script already hidden has no remembered scale yet,
  so its pane draws nothing until the script is shown once. A folded pane hides the
  drawings; moving the pane moves them.
- **Saving.** A pane drawing is stored `"since": 4` (`PANE_FORMAT`): an older build keeps it whole as
  `Unreadable` instead of showing 36.95 as a price. Drawings off panes stay as they were.
- **Paste.** A copy of a pane drawing goes back to its pane, in its values, only on the chart it was
  copied from and while the script is there (`DrawingClip::placed(.., panes, ..)`; else `NoPane`).
- **Object tree and MCP.** The Object tree names the indicator in a pane drawing's detail. The MCP
  drawing list reports `pane` and marks those drawings not editable: its tools place price points.
- **Not done.** The TradingView importer reads no pane (its drawings land on the price chart);
  "Add alert on trendline" on a pane drawing (TradingView has it, we have no drawing alerts); a
  switch for a vertical line not to cross panes; moving a drawing over the indicator's plot; a
  pane drawing's labels show plain numbers (a pane that declares percent or volume units is not
  written with them).

## Not done, approximate or unverified

- **Drawing alerts.** A horizontal line, horizontal ray or crossline offers "Add alert at this
  price" (toolbar and menu), which opens the alert editor on that price for the user to review; it
  saves nothing itself. A sloped line needs a time-dependent condition in the alert engine (which
  also runs in a separate agent process) and was left out rather than offering a button that does
  nothing.
- **The new tools against TradingView.** The geometry follows the documentation and the
  Charting Library defaults listed above; nothing was compared pixel for pixel. Alt+J, the
  unextended fork length, the Inside fork's levels, the disjoint channel's parallelism, the flat
  channel's time span, the regression's divisor and its logarithmic fit, and the trend angle's sign
  are inferred.
- **Trend angle** has no numeric Angle field (TradingView's Coordinates tab has one): setting it
  needs the live projection, which the dialog does not have. The angle is shown and follows the
  anchors.
- **Info line and trend angle** statistics reuse the arrow's (distance in periods, the on-screen
  angle); pips are not offered.
- **MCP** lists and deletes the new tools but cannot create or update them: its argument shape is
  two anchors, a colour and a width (`docs/mcp-remaining-work.md`).
- **Rotated text** is laid out by egui like any text and may look a little softer than level text
  on a low-density display.
- **Unreadable drawings** (a tool, or a field, from a newer build) are never drawn or picked, are listed
  in the Object tree as "From a newer version" (only Delete works), and are written back byte for byte.
  See [iCloud Sync](icloud-sync.md#newer-versions) for how newer data reaches an older build.
- **Pips**, as above.
- **Bar-index coordinate field.** The Coordinates tab edits price and a UTC date-time, the latter
  with the calendar pop-over and hour/minute stepper of `ui/kit/date_picker.rs` (pure egui, so the
  same on every platform; no typed entry). A bar number is not offered.
- **Groups** are made and arranged in the [Object tree](chart-context-menu.md#object-tree), not on
  the chart: there is no "group" entry in a drawing's own menu.
- **Unverified against TradingView**: the Arc's three-point construction, the Curve control
  semantics (a true Bézier control, not a through-point), the angle formula, whether Return finishes
  a path, the floating toolbar's exact buttons, and every visual (line weights, handle sizes, fill
  alpha). Defaults come from the Charting Library's override pages, not from the product.
- **A single highlighter stroke** that crosses itself in mesh fallback (a stroke over 12 M pixels)
  can darken where it crosses. Separate strokes darken by design.
- **Locking and hiding all** act on every chart of the tab, with one undo step per chart because
  history is per chart. "Hide all" is a view toggle and is not saved.
- Market replacement (`switch_chart`) files the drawings under the market the chart leaves. Tab
  Linking switches are not undo steps, so they forget the chart's drawing steps
  (`switch_chart_outside_undo`); a replacement from the symbol picker is a step, and undo walks back
  through drawing and market steps in order.

## Performance

Screen shapes are cached per drawing, keyed by the drawing and the projection, so panning the
pointer never re-flattens a curve; bounds reject drawings that are off screen before any painting
or hit-testing. Measured in an unoptimized build: 400 drawings (100 each of rectangles, arrows,
ellipses and curves, many off screen) take about 3 ms a frame. There is no wall-clock test for
this (time bounds are flaky); measure with the ignored `drag_frame_cost_report` tests.

## Manual visual test matrix

Compare against TradingView in both themes, at 1× and 2× scale. For each tool: default look after
placement, selected (handles, toolbar), hovered, locked, with text, and under a log scale.

| Check | Where |
|---|---|
| Line weight and arrowhead size for Arrow, Path, Curve | 1.5 and 4 px widths |
| Highlighter blending where two strokes cross, and over candles | width 20 |
| Fill alpha over dark and light chart backgrounds | Rectangle, Ellipse, Arc |
| Arrow-mark size staying fixed while zooming the price axis | up and down |
| Handle size and hit area on a trackpad | rectangle corners |
| Grouped menu: clipping at the window edge, scrolling in a short window, keyboard | tile arrow |
| Floating toolbar placement above, below and for a shape larger than the plot | big circle |
| Properties dialog pages and the template menu | every tool |
| Properties dialog: equal gaps after every heading, inputs aligned on the right edge, one hairline above the footer, no resize when switching tabs | trend line, Fib, Arrow, Rectangle, arrow mark, Brush |
| Lines menu: width, row alignment, shortcut column, scrolling in a short window, keyboard | Lines tile arrow |
| Text along a line: sharpness at 1x and 2x, readable at every slope, above/on/below, a very short line | trend line, extended line, channel |
| "Add text" place and the editor: IME, clipboard, Return/Shift+Return/Escape, no shortcut firing | selected trend line |
| Option+T/H/J/V/C while typing in the editor and in a text field | macOS |
| Axis tags of a horizontal line and a vertical line, in a snapshot too | horizontal line, vertical line, crossline |
| Regression over a live bar, in replay, on a log scale and on a Renko chart | regression trend |
| Pitchfork levels, fills and the four variants on the same three pivots | all four forks |

The hand-run galleries (`DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib gallery -- --ignored`) write
the new tools, the menus, the dialog pages and the editor as PNGs from the app's own renderer, which
is a way to look at them without a window; they are not a comparison with TradingView.
