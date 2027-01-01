# Linked charts

What the charts of a workspace share: the market, the timeframe, and how panning and zooming one
carries over to the others. The brief this
implements is the "Linked Chart Zoom and Horizontal Position" document; this file records what was
built, what is verified, and what is not.

Code: `model::chart::sync` (pure model and tests), `ui/chart/card/sync.rs` (a chart's side),
`ui/workspace/link_charts.rs` (the switches), `ui/workspace/grid/menu.rs` (the menu that holds them), and
`workspace/grid/navigation.rs` (who follows whom in a frame). Tests: `model/chart/sync/tests.rs` and
`ui/chart/card/sync_tests.rs` (several charts through egui's real pointer pipeline).

## What TradingView does, and what is ours

Verified from TradingView's public pages (support article and May 2022 announcement):

- *Date range* is one option of *Sync in Layout*, next to symbol, interval, crosshair and time.
- Scrolling or changing the visible date range of one chart carries it to the other charts in the
  same layout window.
- It works only on time-based chart types (bars, candles, line, area, baseline, Heikin Ashi).

Not stated by TradingView, so **inferred**: bar spacing and widths (the pages say nothing on
whether bar spacing is synced; a release-notes line claiming "matching bar spacing" could not be
found, so nothing here relies on it), behaviour with different intervals, less history, whitespace,
replay, how a toggle takes effect, and whether position and zoom can be split.

DegenView-specific:

- Position and zoom are **two** switches, not one "date range" switch (the brief's request).
- Different timeframes and different widths are first-class (see below).
- Charts with price-based types opt out of position and zoom, and the menu says which. They share
  the crosshair's time all the same.

## Symbol

Off by default. On, the market given to one chart is given to the others (`workspace/chart/symbol_sync.rs`):
by the symbol picker, a watchlist row, a [Tab Linking](tab-linking.md) delivery, or turning the
switch on, which puts every chart on the focused one's market at once. A chart *added* keeps the
market it was added with. Portfolio cards and CoinMarketCap's gauges neither lead nor follow: a row or
delivery arriving while one is focused moves the linked charts instead (`linked_target`), and a gauge's
own row is opened as without the link.

A follower takes the market as a replaced chart does: its drawings are the new market's, indicators
and scripts stay (waiting while the market takes none), and prediction choices come along. The focus does not
move. One change is **one Undo** for every chart it touched (`UndoEntry::parts`); removing a chart
leaves the others their part. A watchlist row moves the whole tab even when one chart already shows
it, where without the link that chart is only focused.

## Timeframes

`ChartSyncSettings::timeframe`, on by default, keeps every chart of a layout on one timeframe.
Code: `workspace/timeframe/`.

The tab has one shared timeframe (`ChartWorkspace::shared_timeframe`); a chart may hold its own
(`Chart::own_timeframe`, `PersistedChart::timeframe`), only while the switch is off. Everything that
needs a chart's candles asks `Chart::timeframe_in`; what speaks for the tab (toolbar, title, Tab
Linking) asks `ChartWorkspace::timeframe`, the focused market chart's.

- **Turning it off** moves nothing. The toolbar then changes the focused chart alone, and a new
  chart starts on the focused chart's timeframe. With a portfolio card in focus no chart is
  selected, so the timeframe buttons are greyed and every chart keeps its own.
- **Turning it on** puts every chart on the focused chart's timeframe at once. Charts already on it
  keep their candles.
- Live streams are opened per listing **and candle length**; compared markets are fetched per
  market **and timeframe**.
- A Tab Linking interval change reaches the focused chart only. The MCP `set_timeframe` tool stays
  workspace-wide: it moves every chart.
- A market or timeframe change on the replayed chart reloads it and re-enters at the moment reached;
  the wait for older candles lasts as long as requests for them fail (Stop ends it).
- **Replay** steps the bars of the chart it started on (`ReplaySource`), whatever is focused
  later; only a change of that chart's timeframe, or removing it (another takes over), moves it
  onto new bars. The new bars are entered at the moment reached, on the last that was over by
  then, once the reloaded history reaches that far. Every other chart shows the bars that are over
  by the end of the replayed one (`ReplayState::cut_for`), also on the same timeframe, because
  providers stamp the same day differently: a daily chart never shows a day an hourly
  replay is still inside, a stock replay never shows a crypto day still forming, and a bar cut
  short at midnight ends at midnight. Compared markets are cut by the same moment, each on its own
  grid (`ReplayState::end_ms`, the card's `shown_candles`). The partly formed bar is not built.
- A short timeframe's loaded history covers less time, so a replay may start before it. Such a chart
  fetches older candles until it shows enough (`Chart::replay_wants_older`), and with none to show
  says whether they are coming or the history does not reach that far (`ReplayGap`).
- MCP answers about a chart name that chart's timeframe (`ChartSummary`, `ChartData`); replay
  answers name the replayed one; workspace answers name the focused chart's.
- Older builds ignore a chart's own timeframe and the switch, and drop both from every `tab` and
  `saved_view` row they write. Each write of those tables also records them in the local setting
  `chart.keptTimeframes` (`store::chart::kept_timeframes`), which a read puts back on a row that no
  longer says whether its timeframes are linked, unless the layout's shared timeframe was changed
  there, the tab shows another layout or the chart another market. The app's own writes replace the
  records; rows iCloud Sync passes on keep them. Sync itself works on the stored rows (it keeps a
  hash of each), so only what the app reads is restored. A linked row carries
  no `timeframe` key (older builds' rows byte for byte); one linked again carries
  `timeframe_relinked`. The record is this machine's own and is not synced, so a
  machine that never wrote a layout cannot restore it.
- A TradingView import keeps each chart's interval ([TradingView import](tradingview-import.md)).

## The model

`HorizontalViewport { visible, right_offset }` stays the only horizontal state. It describes the
bars between two slot edges, `right = len - right_offset` and `left = right - visible`, with the
Canvas right margin as free space past `right`. `TimeAxis` maps a chart's slot edges to timestamps
and back, so a viewport *is* a time range.

- **Position** is the time at the right edge. At the newest bar it is the end of that bar, so
  charts of any interval agree on "now" and the margin (a presentation setting) never enters.
- **Zoom** is how many bars span the range. The wheel, the time-axis drag and the zoom buttons keep the right
  edge, so they never move the position. Ctrl/⌘ with the wheel and a pinch zoom about the pointer
  ([chart navigation](chart-navigation.md)): the right edge moves with them, so such a zoom is a
  pan as well, and `HorizontalChange` records both (`moved` and `zoom`). A wheel zoom's leader
  publishes the destination at once and eases what it draws; its followers set the destination at
  once too and ease from the view they last drew (`SyncHub::publish_eased`, `eased_for`), so the
  charts agree again when the 180 ms are over. An axis drag or a pan is not eased anywhere.

`TimeAxis` interpolates between a bar's open and the next open: a weekend inside a stock chart is
one slot wide, so the map is continuous and strictly increasing and a chart never oscillates
between Friday and Monday. Beyond either end it continues at the length of the first or last bar:
empty space is a position in time, never an invented bar.

A bar's length is `close_time - open_time + 1`. A line of points (Polymarket, Kalshi,
CoinMarketCap) closes each as it opens, which would make the empty space past either end run at a
millisecond per slot: a follower whose data ends before the leader's time would jump to its widest
margin, and with both switches on the span of a zoom would explode. A prediction line's newest
point is restamped to close when its ask was read, so a series is never told to be a line by its
newest point: a line source says so to linked charts, and other readers go by the oldest point
(`market::line::is_points`). Past either end a line runs on at its
usual spacing there instead (`sync::usual_spacing`): the mean
of the middle half of up to 32 spacings between its points at that end. A market just opened has one
point and no spacing: it runs on at the step its timeframe asks of points (`market::line::window`).
One spacing alone does not tell: the newest point is stamped when it was fetched, and
the oldest may have a gap beside it. Nor does the timeframe, or the median: a line thinned to 500
points (Polymarket's 720 hourly ones) alternates one and two steps, and CoinMarketCap ignores the
timeframe. Drawings past a line's ends use the same rule. Provider-shaped bars are covered by
tests, and the rule was checked against live Polymarket and Kalshi series (2026-12-30).

| Position | Zoom | A pan | A zoom |
| --- | --- | --- | --- |
| off | off | – | – |
| on | off | followers' right edge goes to the leader's time; their zoom is kept | only a zoom that moved the leader's right edge (about the pointer): followers' right edge goes to the leader's time |
| off | on | – | followers' bar count scales by the leader's factor about their own right edge; their position is kept |
| on | on | as above | followers show the leader's time range (count from the time span, right edge from the time) |

- Charts are matched by **time**, never by bar index. A 24-hour span is 24 hourly bars on one chart
  and 96 quarter-hours on another; a range over a weekend is matched in time, not in bars.
- Different **widths** need no special case: the viewport has no pixels, so linked charts show the
  same bars across their own plots (a narrower chart shows them thinner). The user's own zoom is in
  bars, as before.
- Zoom-only mode scales from the follower's count **when the burst began**, not step by step, so
  rounding cannot accumulate over a long wheel gesture. A burst ends with the first frame that does
  not zoom.
- A chart at its newest bar sends followers to **their** newest bar, so "go to latest" works even
  when one feed lags by a candle. With both switches on, the follower counts the bars of the
  leader's range only up to its own data: a stock chart on a weekend, behind a crypto leader, shows
  the leader's start to its own newest bar, not bars invented for the days after it.

## Who leads, and how loops are prevented

`ChartWorkspace` owns the settings and a `SyncHub`; nothing is global, so other workspaces, tabs
and windows are never touched (the boundary is the layout, not the native tab group).

1. Before a chart draws, `ChartCard::follow_sync` asks the hub for anything new and edits the
   chart's own viewport and draws the new window.
2. The chart draws. `body` remembers the viewport after live bars were accounted for and, once
   the frame's input is processed, diffs it: drag, wheel, swipe, axis drag, axis double-click, zoom
   and reset buttons and Escape all edit that one viewport, so they all produce the same
   `HorizontalChange`.
3. `publish_sync` hands the change to the hub with the chart's id and a growing sequence number.

The chart under the user's hand is the leader for that frame; any chart may lead the next. A
follower's viewport change is made *before* the frame's baseline is taken, so it is never a change
of its own, and the hub never delivers an event to its origin or twice to one chart. There is no
float comparison anywhere in the loop guard. A chart being dragged is never moved by the hub.
A move the user made outside the chart's draw (the menu's or Alt+R's reset, a zoom undone, Scroll to
bar) is newer than an event still queued for that chart, which is therefore dropped for it
(`SyncHub::supersede`).

Only the newest event is kept: a position is a time and a zoom is measured from its burst's start,
so skipping one loses nothing. Charts drawn **after** the leader in the grid (left to right, top to
bottom within a column) follow in the same frame; one drawn before it follows on the next frame,
which the workspace requests immediately. This is the one place the "same frame" goal is not met in
a single pass: egui's `request_discard` would repaint the grid twice every frame of a drag and
flashes a debug warning, so it was not used. See the measurements below.

Live data is never navigation: a bar that arrives changes the offset before the baseline, so it
publishes nothing. `follow_sync` accounts for an arrival (`keep_view_on_its_bars`) before the hub
maps the leader's time onto the chart's bars, which already include it; otherwise the body would
add the same bar to the offset the hub just set and show a scrolled-back follower one bar too old. Replay cuts the bars a chart receives; the time map reads those, so
unrevealed bars cannot be shown and nothing here steps replay.

## The crosshair

The crosshair stays shared by every chart of the tab, but by **time**, not by position on the plot,
and by the bar, as TradingView's: every column stands in the **middle of a slot**, the pointer's own
chart's too (`Slots::middle_under`: it jumps from bar to bar, through empty space as well, and a
slot cut by the plot's edge past its middle gives way to its neighbour; only the horizontal line
follows the pointer freely). The chart under the pointer reports the **period** of the bar
under it (`TimeAxis::bar_period`), and every other chart marks, in the middle of its slot, its own
bar for that period (`TimeAxis::slot_of`). The horizontal line is shared by **price**: every chart
of the tab draws the pointer's price on its own scale, in its own format and orientation, with its
tag, when that price is on its plot; a different market's price usually falls outside it. It needs
no column, so it is there too on a chart scrolled away from that time.
A value read in a script pane (`HoverLevel::Pane`) belongs to that pane and is drawn only on the
chart the pointer is over.

- A bar of a day or longer covers the calendar **day, week, month or year** its first trading date
  is in, midnight to midnight UTC, whatever hour its provider stamps it at (UTC midnight, New York
  midnight, the evening before); a shorter bar covers its timeframe's length from its open, or to
  where its session or trading day ends if sooner (a stock's 15:30 hour ends at 16:00). A line's
  points (prediction markets) reach to the next point, no longer than the spacing asked for, and
  an overlap under a twentieth (a stamp a few seconds late) counts as none.
- A chart of much longer bars (twice the period or more) marks the one holding the period's start:
  a week running from January into February is January's.
- Otherwise the other chart marks its bar that shares the **most** of that period, the first of
  equals; where none does (a stock chart under a crypto Saturday or a holiday) its first bar after
  it, which is Monday's. A currency pair's dates begin the evening before, so for hours its
  Thursday evening is Friday; dates are matched with dates.
- A chart of hours shown a bar of days or longer marks the bar holding the moment it **opens**: a
  stock's session open, a currency day's 22:00 or 21:00 UTC the evening before, midnight for a
  market that never closes; where none holds it, the next.
- So over a stock's Friday a crypto chart shows Friday, an hourly stock chart that session's first
  bar, and a month that begins on a Sunday starts with Monday's. A prediction market's point stamped
  seconds after the hour is that hour's.

These are TradingView's answers too, measured by handing its own `setExternalPosition` the time
one chart shares (`points().roughTime`) and reading the bar the other marks (AAPL and BTCUSDT,
days, hours and weeks around Thanksgiving, 2026-12-04; the test
`linked_charts_mark_the_bars_tradingview_marks`).
A chart whose bar is off its screen draws no column.

Price-based types (Renko, Kagi, ...) share the time too (`ChartCard::shared_period`,
`ChartCard::shared_slot`), though not position and zoom. They go by the date of each bar, the
candle `degenview_bars` dates it by:

- Under the pointer, the chart shares that bar's time.
- Following, it marks the first bar dated at or after the shared time, taken in its own candles'
  terms; of one candle's several bars, the first. Older than every bar is off the left edge.
- Past the newest date both count on in the market's candles from it, one empty slot each.

TradingView's follower does the same (checked on AAPL daily Renko, Kagi and Point & Figure,
2026-12-19).

`CrosshairInfo.x_fraction` stays for the chart's own column, read only by the chart that owns the
crosshair, which turns it into a slot as it draws, so a pan or a new candle cannot leave the column
between two bars. No setting was added. The readout's bar pick is made from the resulting x, as it was.

A script pane shares the time axis, so a pointer in one reports a column like the plot does
(`body::report_hover`). It has no place on the price scale: `CrosshairInfo.price` is `None` there,
and no horizontal line, price tag or hover anchor comes of it.

## Vertical independence

`HorizontalChange` carries no price information and `follow` reads and writes only
`HorizontalViewport`, so a price range, zoom, autoscale or log scale cannot cross charts. A diagonal
drag publishes only its horizontal part; a price-axis drag changes only the vertical state and
publishes nothing.

## Less history, gaps, whitespace

- A follower whose data starts after the leader's time stays at its oldest bars (with a screenful
  in view, the viewport's rule) and remembers it has not arrived. When older candles load it moves
  on, without any new gesture. The leader is never pushed back.
- With both switches on, the same applies to zoom: a follower that cannot show the leader's whole
  range yet (it has fewer bars than the range holds) shows as many as it can, and applies the
  range again when older candles load.
- Space past the newest bar is followed in time, within the limit every chart has. On a series
  with a bar calendar that time is the calendar's (`TimeAxis::counted_by`, `ChartCard::sync_axis`):
  each empty slot is the bar still to come there, as the time axis names it, so a stock's third slot
  past Thursday begins on Tuesday for every chart. Closed time between the newest bar's end and the first
  bar to come is squeezed into the first hundredth of that bar's slot, so a chart led into it stands
  just past its newest bar without counting as at it. A series without a calendar continues at its
  last bar's length.
- A chart with no bars is left alone, and the event it could not apply waits: it is delivered
  once bars arrive, unless a newer one has replaced it, so a pan made while a chart loads is not
  lost.

## Which charts take part

A chart takes part when it is time-based: every standard type, Heikin Ashi, lines and areas, and the
line charts of prediction markets. **Renko, Kagi, Line Break, Point & Figure and Range** neither
lead nor follow: their slots are price moves, not elapsed time, and a time borrowed for them would
make the charts disagree about the date. The menu lists such charts ("Time not linked: …"). Portfolio
cards have no time axis and are ignored (the switches are not shown with fewer than two market charts).

## Settings and persistence

`ChartSyncSettings { symbol, timeframe, horizontal_position, horizontal_zoom }`, all but `symbol`
**on** by default, lives in
`PersistedWorkspace.sync`, `SavedView.sync` and `LayoutSnapshot.sync` (all `#[serde(default)]`, so
rows saved before linking open linked and nothing is migrated; a saved choice, including
`ChartSyncSettings::UNLINKED`, is kept). The brief asked for both off so that existing layouts keep
behaving as before; the default was changed on request, so a layout with several charts now moves
together from the first pan or zoom. Linking is part of the layout fingerprint, so unlinking a
named layout with Autosave saves it and an unnamed one shows "(unsaved)". The session saves it with
the tab. The settings are kept while the layout holds one chart.

Turning a navigation switch on moves nothing: it takes effect on the next navigation. Turning one off leaves
every chart where it is. Changing a switch resets the hub, so a stale event is never replayed.

## UI

The **Link charts** column of the toolbar's chart grid menu (`ui/workspace/grid/menu.rs`), beside the
grid presets, drawn only while the layout holds two or more market charts. Four switches, each a
full-width row with its title and a "?" whose tooltip says what it does; the column is as wide as its
longest row. Rows take the keyboard (Tab, Space or Enter) and show a focus
ring, carry checkbox accessibility info, and use the app's theme colors. Nothing outside the menu
says whether charts are linked.

## Measurements

`cargo test --release --lib linked_drag_frame_cost -- --ignored --nocapture` drags the first chart
of N charts headlessly (egui's pipeline, no GPU), unlinked against both switches on:

| Charts | Candles each | Unlinked | Linked | Events for 60 frames |
| --- | --- | --- | --- | --- |
| 2 | 10,000 | 64 µs | 66 µs | 58 |
| 4 | 10,000 | 108 µs | 118 µs | 58 |
| 4 | 100,000 | 430 µs | 488 µs | 58 |

One event per drag frame (the first frame of a press moves nothing), none without input. Linking
adds about 10 % on top of a frame that is already drawing every chart; the cost is the follower's
`TimeAxis` lookup (a binary search). There is no allocation per event: a `HorizontalChange` is a
few `f64`s, and the hub allocates only when a zoom burst begins. Not measured: allocation rate
and CPU in the running app, hundreds of drawings or several Pine overlays together with linking.

## Not verified, not done

- Panning and zooming linked charts were exercised through egui's input pipeline, not with a
  physical mouse, and the keyboard focus ring of the switches was not looked at on screen.
- Trackpad pinch does not zoom a chart in this app (only the wheel and a vertical swipe do), so
  there is nothing to link; it would work once added, as it would edit the same viewport.
- The keyboard shortcuts that navigate a chart are Reset chart view (Alt+R / ⌥R) and Scroll to the
  most recent bar (Alt+Shift+→ / ⌥⇧→). Both link as their buttons do.
- Position-only linking of charts with different timeframes aligns the **right edge**. With
  different zoom the left edges differ by design.
- Combined mode matches the time range at a **zoom**; a later pan moves the right edge and keeps
  each chart's bar count, so across gaps (weekends) and over Volume Candles, whose uneven slots
  hold more or fewer bars as they pan, the left edges can drift until the next zoom.
- TradingView aligns charts when the option is switched on; here the first navigation does. This
  was chosen over jumping the charts under the user (the brief prefers it) and is unverified.
- A chart drawn before the leader trails it by one frame (see above).
- Replay and the paper-trading, alert and Pine overlays were not exercised with linking beyond
  sharing the same viewport transform.
- The crosshair's column is tested headlessly (same instant on charts of different zoom, none
  for a time off screen; price-based charts on hand-built bricks); it was not looked at in a window, nor across a
  weekend gap or on the second window of a tab.
