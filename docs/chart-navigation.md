# Chart navigation

## One viewport

`model::chart::viewport::ChartViewport` is the only description of what part of a chart is on screen. It
lives in `ChartCard::viewport`; every gesture edits it and every painter reads what it resolves to.
Nothing else keeps an offset, a bar count or a price range, with two exceptions. A script pane's
stretch (`PaneLayout::zoom`) belongs to the pane and is saved with its script, as the pane's height
is. A wheel zoom in
motion (below) keeps the geometry it started from for 180 ms. It is never saved, shared or read by
anything but the frame's `View`.

| State | Meaning |
| --- | --- |
| `horizontal.visible` | Bars across the plot (zoom), 20 to the larger of the bars held and the default 120, so a short series (young pool, coarse timeframe) keeps a deep market's bar width and leaves blank space on the left rather than jumping to fit. Saved as `candle_count`. |
| `horizontal.right_offset` | Bars scrolled back from the newest, as an `f64`. Negative is empty space past the newest bar. `0` is *follow latest*. |
| `vertical.zoom` | The price-axis drag's stretch of the *automatic* range about its centre. Saved as `y_zoom`. |
| `vertical.manual` | A price range the user placed: a drag of the plot with autoscale off, Zoom In, or the price menu's Auto. While set, autoscale is off. |

`canvas::visible_window(len, visible, right_offset, reserved)` turns it into the bars to draw. The
offset is continuous, so the first and last bar may be cut by the plot's edge; `Window::lead` is
the (fractional) number of slots between the plot's left edge and the first shown bar. Painters
that draw bars are clipped to the plot for that reason.

The offset counts from the **newest** bar. Two consequences are deliberate:

- Older candles loading in front never move the view.
- A bar that arrives while the previous newest bar is on screen (`HorizontalViewport::shows_newest`:
  its centre is inside the plot, so the offset is below the reserved margin plus half a bar) leaves
  the offset alone: the new bar takes the newest bar's place and the chart slides left one slot,
  whether the chart is at offset `0`, scrolled back a few bars or dragged into empty space. This is
  Lightweight Charts' `shiftVisibleRangeOnNewBar` rule (`ChartModel.updateTimeScale`), the open-source
  engine of TradingView's charts.
- A bar that arrives while the newest bar is already out of view (scrolled back past the margin) is
  added to the offset (`ChartCard::keep_view_on_its_bars`) so the same bars stay on screen.
- A bar that arrives mid-drag with the newest bar on screen moves the chart a slot under the
  pointer, as there; the compensation for a held view is applied to the drag too.

The Canvas right margin stays the default placement of the newest bar; panning into empty space is
temporary viewport state and never writes the Canvas setting. It goes on until two bars are left on
screen (`MIN_BARS_AHEAD`, Lightweight Charts' minimum), so what a script or a drawing put ahead of
the last bar can be brought into view.

## Gestures

Which gesture a press starts is decided by where it lands (`navigation::Regions`) and, over the
plot, by whether a drawing gesture claimed it (`DrawingLayer::claims_drag`, checked first). Only a
press held on the plot is claimed: a [half placed drawing or
measurement](drawing-tools.md) leaves the axes and panes to be dragged.

| Input | Result |
| --- | --- |
| Drag the plot | Pan. Follows the pointer exactly (`PanGesture`: measured from the press, no rounding, no dead zone, no jump on release). |
| Shift + drag, cursor in hand | On empty plot or an unselected drawing [measures](drawing-tools.md#measuring-with-shift) instead of panning; on a selected drawing [drags it held](drawing-tools.md#shift-on-lines-and-channels). |
| … vertical part | Follows the price scale menu's **Auto (fits data to screen)** (`VerticalViewport::is_default`). Checked: the drag scrolls through time only, however far it strays up or down, and the prices stay fitted. Unchecked (a placed or stretched range): the press pins the range shown and the drag moves it both ways. |
| Drag a script pane | Pans through time only: panes share the time window. |
| Drag, wheel or pinch on a script pane's value scale | Stretches that pane's values about the centre of the range its script fits, with the price axis' speed and limits. Autoscale stays on. A folded pane and one with no output have no scale to take. Not a step on the undo stack. |
| Double-click a script pane's value scale | That pane back to the fitted range. The Reset button and ⌥R reset every pane. |
| Drag the price axis | Stretches the range. Autoscale stays on and `zoom` changes; on a manual range it scales that range about its centre. Never pans sideways. |
| Drag the time axis | Stretches the bars (`visible`); the newest bar stays put. Dragging right spreads them. |
| Double-click the price axis | Autoscale at the natural scale. |
| Double-click the time axis | Newest bars at the default spacing. |
| Reset button | Both of the above. |
| Alt+R (⌥R), the plot or time-axis menu's Reset chart view | The same, on the focused chart (the menu: the clicked one). Linked charts follow all three. A text field keeps the key. |
| Scroll / zoom buttons | As before; the scroll buttons stop at the newest bar, only a drag goes on into empty space. |
| Alt+G (⌥G), the navigation group's calendar button, the plot or time-axis menu's Go to date… | [Go to](#go-to) on the focused chart (the button and the menu: the one clicked). |
| Scroll to the most recent bar button, Alt+Shift+→ (⌥⇧→) | `right_offset = 0` (`HorizontalViewport::follow_latest`): the newest bar goes back to where the right margin puts it, the zoom and the price range stay. The shortcut acts on the focused chart, linked charts follow, a text field keeps the key. See [the button](#scroll-to-the-most-recent-bar-button). |
| Wheel | Zoom the bars about the right edge, as the time-axis drag and the zoom buttons do (`HorizontalViewport::zoom_at` with the anchor at 1, which is `set_visible`). |
| Ctrl/⌘ + wheel, trackpad pinch | Zoom the bars about the pointer: the bar under it stays under it (`zoom_at`; `f` is the pointer's fraction of the plot's width, `right_offset += (1 − f)(S − S′)` for `S` slots before and `S′` after, the offset moved before it is clamped). Ctrl/⌘ + wheel steps as the plain wheel does; a pinch is egui's zoom factor (spreading shows fewer bars). A pointer off the plot zooms about the right edge. |
| Wheel, Ctrl/⌘ + wheel or pinch over the price axis | Stretches the price range (`VerticalViewport::stretch`, applied to the current range for each event; wheeling up makes the candles taller like dragging up). Autoscale stays on; a manual range scales about its centre. The time is left alone. |
| Sideways trackpad swipe, sideways or Shift + wheel | Scrolls through time (swiping right shows older bars), 80 points for 100 pixels however thin the bars are, in the frame the event arrives. Mostly vertical swipes still zoom. |
| Escape during a drag | The view returns to where the press found it; the rest of the drag is ignored. The Escape is reported as consumed so nothing else answers it. |
| Cursor | The chosen cursor's pointer over the plot (crosshair for Cross, hidden for Dot, the platform arrow for Arrow, unless a drawing under it chose one ([Picking and moving](drawing-tools.md#picking-and-moving)); [Chart cursors](chart-cursors.md)), a grabbing hand while panning, resize arrows on the axes. |

A drag that began on a drawing handle or body edits the drawing; a drag on a **locked** drawing pans
(the layer starts no gesture for it); with a drawing tool active the drag draws. Panning produces no
`DrawingCommand`, so it is never an undo step, and drawings hold time+price anchors that are never
rewritten.

A drag ends with the button: if egui reports the button up (released outside the chart, window lost
focus) the gesture is dropped, so there is no stuck drag.

Linking the charts of a workspace is built on this viewport: see [linked charts](chart-sync.md).

## A flicked chart glides

A plot or pane let go while the pointer is still moving goes on and slows down
(`navigation/glide.rs`). Measured on tradingview.com by dispatching timed mouse events and reading
`timeScale().rightOffset()` every frame:

- It leaves at the drag's speed, capped near 530 points a second, and slows exponentially with a
  time constant of 85 ms: at most about 43 points, in under 0.3 s. Bar spacing does not matter.
- Recent movements count more than older ones.
- A pointer that rested about 0.1 s or longer before the release stops the chart dead.
- Only time glides; prices stay where the drag put them.

A press on the chart catches it, and so does anything else that moves or zooms the bars. Linked
charts follow it. Axis drags do not glide, and neither does anything with animations off.

## Scroll to the most recent bar button

`buttons::latest` draws a 24 pt plate at the right end of the navigation group's row (bottom-right
of the plot, `INSET` in, above the event markers, sliding left of a script table in that corner),
with the double-chevron `Icon::ChevronsRight`. The tooltip is "Scroll to the most recent bar" and the
key, as the Reset button's is. A click is `NavAction::ScrollToLatest`, applied by
`ChartCard::scroll_to_latest` on the one viewport.

It is part of the navigation buttons, so the canvas Buttons ▸ Navigation setting governs it, and it
shows only while the newest bar is out of view (`!HorizontalViewport::shows_newest`: its centre
outside the plot, scrolled back past the right margin or dragged into the empty space until it
left on the other side). "Visible on mouse over" means the pointer is in the plate's corner
(`LATEST_ZONE`: 160 × 105 pt at the plot's bottom-right), not anywhere on the chart.

**Observed on tradingview.com** (BTCUSDT 1h, web, 2026-12-15): the `»` plate sits in the row of
the navigation group at the right end of the plot; with the setting on mouse over it came up with
the pointer about 110 px left of it or 60 px above it and not at 150 and 75; Always visible shows
it without the pointer and Always invisible never; it is absent while the newest bar is on screen,
even a few bars back (11 and 18 bars back had none) and appears once the newest bar has left;
a click and Alt+Shift+→ both return to the view the chart opened with (the margin on the right,
zoom unchanged). **Not copied:** TradingView eases the scroll over about a second; here it is one
jump, as every other scroll button here. **Not checked:** whether the price range is touched
(here it is not), and the dragged-into-the-empty-space side.

## Wheel speed

Measured on tradingview.com (Chrome, macOS) with wheel events of known size, reading the time
scale's bar spacing and the price scale's range before and after; the rules are in
`chart_card/navigation/wheel.rs`.

- A wheel is read in browser pixels. A trackpad's points are pixels. A line (a mouse wheel) is 40
  pixels on macOS, where a slow notch is a tenth of a line, 100 on Linux, where a notch is one line,
  and on Windows a third of 100 for each line of the "lines to scroll at a time" setting (120 for
  "one screen at a time"), which winit does not apply (`service::system::mouse`).
- Over the chart, bar spacing changes by `pixels / 100`, clamped to ±1, times a tenth, for each
  event. Ctrl/⌘ changes only the anchor, not the speed.
- Over the price axis, the range is scaled by `s / (s + 0.15 × pixels)`, `s` being the pointer's
  height over the bottom of the scale plus a fifth of the scale's height.

Checked in virtual machines: Edge and tradingview.com on Windows 11 (100% and 150% display scale,
lines settings 0 to "one screen": no correction for the scale), and Firefox on Fedora (Wayland,
132 pixels a notch, a full step). Not compared: trackpads on Windows and Linux, X11, Chromium on
Linux, and the pinch. Bars are whole here, so a single slow macOS notch may only show with the next
one.

- Sideways, TradingView scrolls 80 points per 100 pixels, and so does this
  (`wheel::read`). On Windows a sideways line is sized by the "characters to scroll at a time"
  setting, as in Chromium.
- Both are read from the frame's `Event::MouseWheel`s, not from egui's `smooth_scroll_delta`,
  which spreads a wheel that counts in lines over the next tenth of a second. A Windows touchpad
  read as a wheel counts in lines, so the chart trailed the fingers.

### A Windows touchpad's flick

Plain wheel messages stop when the fingers do, so a flick did not coast. As Chromium and Firefox
do, `ui::window::touchpad` takes a precision touchpad's contacts into DirectManipulation
(`windows_dm.rs`, one viewport a window) and turns what it reports into egui's own events
(`gesture.rs`): point-sized `MouseWheel`s with `Start`/`Move`/`End` phases, `Momentum` while it
coasts, and `Event::Zoom` for a pinch. The whole app gets them, not only charts, since Windows
sends no wheel messages for a contact DirectManipulation holds. A mouse wheel, a touch screen and
a touchpad without precision support keep the wheel messages, as does a window where
DirectManipulation cannot be set up (printed to stderr).

## Wheel transition

Each wheel event still contributes its full step to the viewport immediately. The drawn chart
eases toward that destination over 180 ms (`model::chart::viewport::ease`, state in
`ChartCard::wheel_zoom`). A new step starts from the current on-screen geometry, even on a
reversal. The curve is a local choice, unverified against TradingView.

The transition is one frame input, `Framing::eased`, read by the one function that builds a
view (`ChartCard::view_with`); nothing patches a `View` afterwards. The prices a view fits to
still come from the viewport's own window (the destination); the eased window only decides which
bars are drawn, the slot width and the reference of Percent and Indexed scales (the first bar
shown). Spacing and the automatic price bounds share one cubic ease-out. Logarithmic bounds move
in log space; a transition between a log axis and the linear fallback (a bar at or below zero
entering or leaving the window) has no common space and is not eased. The visible window can span
fractional slots, including uneven slots. Candles, overlays, drawings, hit tests and the time
axis of every script pane use that same projection. The axis column's width eases from its old
width inside the layout (`Eased::axis_width`), so a label gaining a digit moves no bar in one
frame.

Linked navigation, saved layouts and Pine range queries see the destination directly. A linked
chart that follows a leader's wheel zoom eases too, from the view it last drew
(`SyncEvent::eased`); it does not for an axis drag or a pan, which follow the leader exactly. Bars
that arrive while the view holds on to its bars move both ends of the transition. Pressing the
chart holds the painted view until release, also for a wheel step made during the press. A drag
takes over at the nearest whole bar count before it reads any geometry, so the pan is measured at
the scale the chart then has. Shortening replay history cancels the transition. A pinch, price-axis
stretch and any other change to the viewport end it and remain direct.

## Zoom In

The magnifying-glass tile under the Ruler arms a **mode** (`DrawingTools::is_zoom_armed`), not a
drawing tool: there is no `Tool` variant, no `Geometry`, nothing stored, synced or put in a
template. The zoom itself is an undo step (below). Arming it puts any drawing tool down and arming a drawing tool (or picking a cursor, or
Escape) puts it down; a finished zoom does too, whatever the Keep drawing setting says.

| Input | Result |
| --- | --- |
| Drag on the main plot | A rectangle (neutral ink wash and 1 pt outline, over the drawings, clipped to the plot). On release the view becomes it, on both axes, and the tool goes back to the crosshair. |
| Any drag direction | The corners are normalised; the result is the same. A press outside the plot, or a release off it, clamps to the plot. |
| Click, or a drag under 8 pt wide | Nothing; the tool stays armed. |
| A drag under 8 pt tall | The time axis only; the price axis is left as it was. |
| Escape during a drag | Drops the rectangle, changes nothing, and is spent (the next Escape puts the tool down). A second mouse button, losing the window, the card going unseen and putting the tool down do the same. |
| Axes, script panes | Behave as before (the price axis still stretches, panes still pan). Only the main plot is a zoom surface. |
| Cursor | `ZoomIn` over the plot and while a rectangle is dragged. |

The maths is `model::chart::viewport::zoom`, over the geometry the card already draws with:

- **Time.** The rectangle's sides are slot coordinates (`first + (x - left) / slot_width`, `first` being
  the first drawn bar minus its `lead`). `visible` is the width in slots minus the reserved right
  margin, set through `HorizontalViewport::set_visible` (so 20 bars at least, as any zoom), and
  `right_offset` centres the rectangle in the plot. `visible` is whole, so the edges land within half
  a bar; a rectangle narrower than 20 bars grows about its centre. The offset is clamped like a pan, so
  the view never leaves the bars.
- **Price.** The prices at the rectangle's top and bottom come from `PriceScale::price`, the exact
  inverse of the scale in use, so a logarithmic scale gives a ratio-correct range. The range becomes
  `vertical.manual` (autoscale off, as a vertical pan does) when it can be drawn (finite, ordered,
  positive on a log scale, wider than a billionth of the price); otherwise only the time axis zooms.
  Percent and Indexed scales are linear in the price and store real prices.

The edit is made inside the frame, so linked charts follow through the usual `end_sync_frame` diff
(time only; prices never sync; price-based types do not take part) and older history pages as for any
pan. Replay already hands the card replay-cut bars, so a zoom cannot show a bar that is not there.

Zoom In's pointer check (`ChartCard::pointer_is_held`) is shared with the snapshot menu's Select portion,
which also owns the pointer while it runs: [Select portion](snapshots.md#select-portion).

**Zoom out** appears under Zoom in (as in TradingView) while the focused chart has a zoom to go back
from: it restores the exact view the last zoom came from. The card keeps up to 8 (`MAX_BACK`), cleared
by `reset_view`, a symbol or timeframe change and a switch to or from a price-based type; none is saved.
Being outside a frame, it records the old view in `scroll_from` so linked charts follow it.

Both tiles give way to the bottom group on a short window, as the options below them do.

**Undo.** A zoom and a Zoom out are steps on the workspace's one undo stack (`Snapshot::View`), in the
order things happened with drawing and indicator steps; a new step ends the redo line. A stored view is a
`ViewStep` the card makes (`ChartCard::view_step`): the whole `ChartViewport`, plus two numbers.

- `arrivals`: the card counts every bar that arrives at the newest end. The offset counts from the newest
  bar, so a stored view that did not show the newest bar is moved by the bars that arrived since it was
  stored when it is put back (`restore_step`), the rule the live view follows (`keep_view_on_its_bars`);
  one that did show the newest bar keeps its offset and follows it.
- `epoch`: which series the offset counts in. It moves when a chart switches to, from or between
  price-based types (`set_chart_type`) and when a price-based construction is edited (noticed in the next
  frame's draw). A step of another epoch is stale: `zoom_out` and `apply_view` refuse it, and Undo/Redo
  drop it and take the step beneath instead of doing nothing. A symbol or timeframe change drops the
  chart's view steps outright (`forget_views`).

Zoom out's history (`MAX_BACK` = 8 views) follows undo and redo by an explicit `ViewMove`, never by
comparing what it holds: applying a step `Back` removes the history's newest entry if it still has one
(a zoom older than the 8 it keeps finds none and adds none), applying it `Forward` adds the view it
replaces. A zoom records `Back`, a Zoom out records `Forward`, and applying an entry records the
inverse. The swap is made outside a frame, so it records `scroll_from` and linked charts follow it. A
view is not part of a layout, so undoing a zoom does not mark one changed (it never calls
`LayoutSession::drawings_edited`).

**Observed on tradingview.com** (1D BTCUSDT chart, web): the tile sits under the Ruler; a drag zooms both
axes to the rectangle and the tool reverts to the crosshair; a click without a drag does nothing and the
tool stays armed; a contextual Zoom out tile appears under it after a zoom and restores the previous view
exactly, then goes. **Inferred, not verified:** the 8 pt minimum and the time-only zoom for a flat
rectangle; the 8-deep Zoom out history (one level was observed); Escape and the second-button cancel; the
cursor glyph; clamping a release to the plot; the rectangle's colour (TradingView's is blue; ours is
neutral by the app's no-blue rule); that Keep drawing does not apply; no keyboard shortcut; that Zoom out is itself an undo step (TradingView's
undo button turned on after a zoom, nothing more was checked); behaviour on log scales and in indicator panes.

Tests: `model/chart/viewport/tests.rs` (`zoom_to_a_rectangle`), `chart_card/navigation_tests.rs` (`zoom_in`),
`sync_tests.rs`, `workspace/drawing/tool_rail.rs`, `workspace/tool_sidebar.rs`. Pictures: `gallery_of_zoom_in` (strip and chart)
and `gallery_of_the_zoom_icons`, run by hand with `DEGENVIEW_GALLERY_DIR`.

## Price range

`VerticalViewport::resolve(auto, logarithmic)` is the single place the displayed range is chosen:
the manual range if it is valid for the scale, else the automatic range stretched by `zoom`. A pan
moves the range in the scale's own space (log space on a log scale), so a log drag changes prices by
ratio and can never produce a non-positive minimum; a drag too far to draw is refused and the
previous range stays. A manual range does not follow the data.

Percentage and indexed scales exist as [price scale modes](price-scale.md). They are linear in the
price, so they change nothing here (the range, pan and zoom are the same), and a mode switch keeps a
manual range that is valid for the new map. `logarithmic` in these calls is the frame's effective flag:
false while the view holds a price a logarithm cannot take. What the automatic range fits ("Scale
price chart only") and the Auto row are in
[what the automatic range fits](price-scale.md#what-the-automatic-range-fits).

## Persistence

`PersistedChart::viewport` (`SavedViewport`, `#[serde(default)]`) keeps `right_offset` and the
manual range next to the existing `candle_count` and `y_zoom`. It is chart/layout state, not
appearance: templates (`ChartAppearance`) neither carry nor reset it, and `LayoutSnapshot` still
ignores it, so panning does not mark a layout dirty. Tab switches and window resizes keep it (it is
in bars, not pixels); a symbol or timeframe change resets it as before (`reset_view`).

## Older history

`degenview_market_core::market::history` holds the pure rules; `workspace::Chart::{request_older, receive_older}` own the
request. When the view is within two screens of the oldest candle held (`ChartCard::near_oldest_bar`),
or right after the first fetch (`OlderHistory::untouched`, so the first page is already there when
the user scrolls), or while a script on the chart is visible and the chart holds fewer than
`history::SCRIPT_DEPTH` candles (5,000, what TradingView's Basic plan runs a script over; a script
keeps state over days, so over the first 500 candles it draws less than it does there), the chart
asks `service::fetch_candles` (`Span::Between` from 0) for the 1,000 candles before it,
through the work queue. One request is out at a time, a failure waits 15 s, an empty page marks the
start of history, and a page for a market or timeframe the chart has left is dropped; the chart
holds at most 100,000 candles; a full series drops its oldest 1,000 at once and is not paged back
where it was cut.

A refresh asks for the newest candles and never forgets the ones before them
(`history::refreshed`), paged or not: a provider that answers a window of its latest candles moves
the window on with every new bar, and a series that moved with it would be another history each
time (scripts would start over, silently, and a new bar's once-per-bar alerts would be lost with
the replay). The series starts again only when it does not have the candle an answer begins with:
what lies between is unknown (a sleeping computer, or a live candle added after an outage), and what
was known of the older history is forgotten with it. An empty answer changes nothing. One gap is not
seen: a live feed that kept adding candles for longer than an answer spans while every refresh failed,
with candles of its own missing. Line charts (prediction markets,
CoinMarketCap) are the window they were asked for, so each answer replaces them.

`service::pages_back(source, timeframe)` says what can page: a source whose venue serves older
pages (`Candles::serves_ranges`) and whose history goes on past one page of its base candles
(`DataSource::history_outlasts_a_page`, which only GeckoTerminal's 180 days limit). Coarser bars (1w, 1M, 3M, 1Y)
are folded from finer pages with `bucket::Grid::fold`, whose first bucket is dropped when the
page was cut by the request, so a bar is never split across two pages.

| Provider | Older pages |
| --- | --- |
| Binance | Yes, every timeframe (3M / 1Y fold monthly klines). |
| Coinbase | Yes, every timeframe (daily or hourly pages of 290, folded). Not verified live. 1m to 4h (for Pine's requests, not the chart) were fetched live once: no gaps, bars on UTC boundaries. |
| MEXC | Yes, in windows: its `/klines` ignores an `endTime` alone, so an older page is a `startTime` + `endTime` window of up to 500 candles, up to 20,000 base candles a request. One-minute candles reach back about a month, 5- to 30-minute ones at least 320 days, hours and up years. Its oldest days, weeks and months (before about 2018-12) are cut at UTC+8 midnight and are left out, so daily history starts where it is on the grid. Bucket opens match Binance's (`live_sources_cut_the_same_buckets`). |
| Bitvavo | Yes, every timeframe (pages of 1,440 with an `end`, the moment by which a candle has closed, spaced 100 ms, at most 20,000 base candles a request). Back to the market's first candle (2019). |
| Bitpanda | Yes, every timeframe (pages of 1440 bars ending at `to`, at most 57,600 base candles a request); no stated limit on age. |
| Twelve Data | Yes, every timeframe (pages of 5000 bars ending at `end_date`, at most 100,000 base candles a request, each page a credit of the plan's per-minute budget). Back to the listing's first bar (AAPL: 2007 in one page). |
| Robinhood | Yes, every timeframe (`span=all` windows of at most 500 candles with `start` and `end`, spaced 100 ms, at most 20,000 base candles a request). It keeps about a month of 1m, a year of 5m, 30m and 1h (patchy scraps older than that are not reached), and days back to November 2018. |
| Bitstamp | Yes, every timeframe (pages of 1,000 with an `end`, the latest second a candle may open at, at most 20,000 base candles a request). Back to the market's first candle (BTC/USD: 2011). |
| Hyperliquid | Yes, back to the newest ~5,000 candles of the interval, which is all it keeps. |
| Gate.io | Yes, to a limit: it refuses a request that reaches 10,000 points back in the interval asked for, so a chart holds the newest 8,900 candles of an interval (a week of 1m, a month of 5m, a year of 1h, 24 years of 1D), then an older page is empty. Pages of 1,000 with a `to` cursor, folded. Bucket opens match Binance's (`live_sources_cut_the_same_buckets`). |
| Bybit | Yes, every timeframe (`kline` pages of 1,000 with an `end` cursor, folded, at most 60 pages = 60,000 base candles). Bucket opens match Binance's (`live_sources_cut_the_same_buckets`). Weeks and months reach back only to the 2021 listing. |
| Kraken | Once. Its `OHLC` always answers the newest 720 candles of an interval (`since` cannot page back), so a chart holds 12 hours of 1m, 30 days of 1h, 120 days of 4h and 2 years of 1D: the first 500 load with the chart, the first older page brings the other 220 and the next one is empty. 1W / 1M / 1Y fold from those days, and a fold's first fragment is dropped. |
| OKX | Yes, every timeframe (`history-candles` pages of 300 with an `after` cursor, folded; spaced 100 ms for its 20 requests per 2 seconds). Bucket opens match Binance and Coinbase (`live_sources_cut_the_same_buckets`). |
| Alpaca | Yes, every timeframe (needs the API keys; `start`/`end` bars). Not verified live. |
| DexScreener | Hourly only. A first candle that began before the 180 days is left out. GeckoTerminal's free API serves the last 180 days (`before_timestamp` older than that is HTTP 401, taken as the start of history), so daily bars arrive whole (about 180) and 1W / 1M / 3M / 1Y are shallow by nature. |
| CoinGecko, crypto market caps, prediction markets, CoinMarketCap | No: no time-range fetch is implemented. The chart reaches back to its first load (CoinGecko keeps what later refreshes leave behind; line charts do not). |

There is no loading indicator; the view does not move while a page loads.

## Go to

TradingView's "Go to" sheet (`ui::chart::go_to_sheet`), with its Date and Custom range tabs.
`workspace::go_to` owns it; dates and times are in the chart's time zone, and days after today cannot
be picked on the calendar. Today is the newest bar's day where that is dated past the wall clock's.
The calendar's title leads to lists of months and years. A click outside the sheet closes it, as
Cancel does; Esc stops a load first and closes on the next press. Return with nothing focused is
"Go to" (`kit::focus::default_enter`).

`model::chart::go_to` says which candle a moment falls on, as TradingView picks it (measured
2026-12-30 on 1h and 1D): the one it is inside, or, where the market was shut then (a night, a
weekend, a holiday), the next one; the newest where none comes after. Both ends of a range follow the
same rule. A price-based chart goes to its own bars of those candles. The range fields open on the
first and last bar on screen; left as written they carry the bars' instants, so the hour a clock
falls back over is not read twice.

- **Date** puts that bar in the middle at the zoom already set, with the [bar marker](#scrolling-to-a-bar).
- **Custom range** fits exactly the bars from one moment to the other across the plot, at least two
  of them, so the zoom may go below the usual 20 bars, down to `MIN_ZOOM`; a view that tight zooms
  both ways from where it is. A range shorter than the right margin itself leaves the margin out
  (`ChartViewport::margin_folded`, saved with the chart). It returns once zoomed out far enough
  (`ChartCard::unfold_margin`), with "Scroll to the latest bar", when a linked chart leads back to
  the newest bar, and with a view reset.
  TradingView stops zooming out at a few pixels a bar and then keeps the end of a wide range; this
  chart has no such limit and shows all of it.
- Either refits the price scale to the bars shown. A price range the user had placed is placed
  again on those bars, so "Auto" stays off. Linked charts follow, as they do any pan. It is not an
  undo step.

**Older history** is loaded first (`Chart::seek`, the same pages as [scrolling back](#older-history),
asked until the moment is held), while the sheet says so and Cancel stops it. Unlike the logs'
"Scroll to bar", scripts run again over the longer history. Where there is nothing older (the source
does not page, its history starts later, or the chart holds `history::FULL_CANDLES` bars) the chart
goes to its oldest bar, in the middle of the plot, and says so.

The button is on the workspace's charts only (`ChartCard::offer_go_to`), not on Pine Studio's preview,
and only where the plot has room for it beside the other controls (`buttons::navigation_group`).

## Scrolling to a bar

`ChartCard::scroll_to_time(time_ms, candles)` puts the bar holding a time in the middle of the view
(`right_offset = bars after it - visible / 2`, clamped like any pan) and marks it. A time past the
newest bar means the newest; a time before the oldest bar held goes to the oldest bar and reports
`Scrolled::BeforeHistory`. It only moves the viewport: no script reruns, no drawing changes, and
linked charts follow through the usual time-range sync. The Pine logs pane's "Scroll to bar" calls
it with the bar the message was written on (`LogEvent::bar_time_ms`), over the replay-cut candles
while a replay runs.

A bar older than the candles held is not paged for: loading older history makes the script run
from scratch, which would clear the very messages being browsed. The chart goes to its oldest bar
and says so; scrolling back from there loads history as usual.

On a price-based type (Renko, Kagi, Line break, Point & figure) the bars are the constructed ones,
which is also where scripts run and write their messages, so the scroll is over those. The scroll is
made outside a frame, so the card remembers where the view was (`scroll_from`) and the next frame
measures the change from there: that is how linked charts follow it.

The marker (`chart_card/bar_marker.rs`) is a vertical line with a tag at the time axis, in the accent
colour, for five seconds. Its label is the date for a daily or longer timeframe and the date and
time below. Like the locked cursor line it is view state, drawn by `paint_frame` and never saved,
never a drawing, never in a template. Not verified in a real window.

## Pine and indicators

Panning re-projects cached output; indicators are computed over the full series and sliced to the
window. A Pine script is run again on a pan only if its source reads `chart.left_visible_bar_time`
or `chart.right_visible_bar_time` (`reads_visible_range`); otherwise the visible range is not part
of its run revision. A chart with no scripts no longer hashes the series every frame, and one with
scripts hashes it only when its bars changed (`host::pine::chart`).

## Verified and not verified

Verified by tests (`model/chart/viewport/tests.rs`, `ui/chart/card/navigation_tests.rs`, `model/history`,
`workspace`): the pan maths, fractional offsets, bounded whitespace, vertical pan on linear and log
scales, autoscale versus manual range, axis drags and double-clicks, Escape, release outside the
chart, drawing ownership (handle, locked drawing, tool), a drawing's anchors unchanged and no
commands during a pan, live bars and older pages not moving the view, persistence, and script
reruns. A drag frame over 100,000 candles and 200 drawings costs about 0.12 ms headless in release
(`drag_frame_cost_report`, ignored).

**New-bar shifting** follows the Lightweight Charts source and docs; tradingview.com itself was not
compared.

**Not verified against TradingView.** TradingView's public docs do not state axis-drag direction,
double-click behavior, right-side whitespace limits, or when autoscale turns off. These are
inferred: the time axis stretches with the newest bar fixed. Check it against the product before
calling it final.

**Observed on tradingview.com** (BTCUSDT 1D, web, 2026-12-30): with Auto checked a diagonal drag of
the plot leaves it checked and the prices stay fitted; dragging the price axis unchecks it; with it
unchecked a drag of the plot moves the prices. Here an axis drag stretches the fitted range, which
the menu also shows as unchecked but which still refits while the time is scrolled or zoomed, until a
drag of the plot pins it.

## Not done

- **Per-pane vertical scales.** Script panes autoscale their own range every frame; a vertical drag
  in a pane does nothing. Horizontal navigation is shared by every pane.
- Price-based chart types navigate on their constructed bars' index, and "near the oldest bar" means
  the oldest constructed bar, so scrolling back there fetches older *source* candles and rebuilds.
  Not tested.
- **Replay** is untested end to end: replay cuts the bars the chart receives, so whitespace and
  stepping follow from the bar list, and a stepped-in bar adjusts the offset like a live one.
- Alert lines, paper-trading overlays and Pine drawings are projected through the same `View` as
  before; they were not exercised by panning tests beyond the shared geometry.
- Not driven in the running app: all of the above was exercised through egui's input pipeline in
  tests, not with a physical mouse.
