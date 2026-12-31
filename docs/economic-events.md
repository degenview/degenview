# Economic events

Important economic releases marked along the bottom of a chart, with their actual, forecast and
prior figures. The behaviour follows TradingView's, measured on its chart on 2026-12-19.

## What is marked

- Marked on crypto, forex and futures markets, index CFDs (Oanda's and biquote's), the dollar
  index and crypto market caps (`degenview_calendar::concern::Offer::Marked`). Measured on TradingView:
  `TVC:DXY`, `OANDA:SPX500USD`, `OANDA:DE30EUR` and `CRYPTOCAP:TOTAL` have the switch; `AAPL` and
  `SP:SPX` do not.
- Shares and the cash indices exchanges publish (`^GSPC`, VN-Index) are offered them off by default
  (`Offer::OnRequest`), which TradingView does not: they move on these releases too. They have a
  switch of their own (`EventMarkers::economic_on_stocks`), so a chart that goes from BTC to AAPL
  marks nothing unasked.
- Prediction markets, formulas, synthetic indices and custom series are offered none.
- A market follows the economies of the currencies it names (`degenview_calendar::concern::countries`):
  `EURUSD` the euro area and the US, `BTCUSD` and `XAUUSD` the US, `BTCEUR` the euro area,
  `ETHBTC` none. A stablecoin stands for its currency. An index follows its currency's economy
  too (`DE30` the euro area, as TradingView's `DE30EUR`). A share or cash index follows its price
  currency only: its ticker may spell another (`NOK`).
- Releases the provider rates `high`. With **Medium-importance releases** on, those rated
  `medium` too, ringed in amber; TradingView marks high ones only. A marker holding any high
  release stays red. Once a chart has marked them, the one list the charts share is asked for from
  medium up until the app quits (`CalendarHost::view`), the important ones already held standing in
  until it has come.
- A release is placed by its instant, on the bar that holds it; one made while the market is shut
  goes to the next bar to trade, never the one before. Yahoo stamps currency days by trading date,
  which is looked up as such. A release whose time is unknown is placed at noon UTC of its date and
  counts as future until the date ends.
- It needs no bar clock. Past the newest bar of a market
  that shuts at weekends (`DataSource::bar_clock` is `None`), slots are counted on the forex week.
- One release in a marker wears its economy's flag; several show their number. A click opens the
  list; hovering only draws the line down the plot.

## Settings

Chart settings ▸ Events, stored per chart in `EventMarkers` with TradingView's defaults:

| Setting | Default |
| --- | --- |
| Economic events | on (off on shares and cash indices) |
| Medium-importance releases | off |
| Only future events | on |
| Events breaks (colour, dash) | off |

A marker's right-click menu has **Settings…** and **Hide events on chart**. In a replay, "future"
is from the replay's moment, and releases past the newest bar are marked, as TradingView marks them
(company events are not: nobody knew their date ahead). Unlike TradingView, a release that has not
come out at the replay's moment shows no actual figure.

## Calendar panel

**See all economic events**, at the foot of a release's popover, opens a docked panel on the right
of the tab (`ui::calendar::panel`, `workspace::calendar`), as TradingView's Calendar panel does:

- one week from Monday, the week and day of the release clicked; the week button opens a month to
  pick another, with **Today**;
- every day of the week has its heading, today's with a bar at its side; a day with nothing listed
  says **No events**. A change of filters keeps the day at the top;
- releases grouped by day in the chart's time zone (`degenview_calendar::week`), each with its time,
  flag, importance, name, actual, forecast and prior. A release with no time of day keeps its own
  date;
- every rating, holidays included, unlike the chart's markers;
- filters (kept in the `calendar.filters` setting, this Mac only): only high importance,
  categories (the provider's `sector`) and countries. The default is the G20, TradingView's
  "Top 20 economies"; a country picked adds to it, and with nothing picked every country shows;
- country names are the app's own, translated (`ui::calendar::countries`): the provider names many
  only by code;
- in a replay, no actual figure for what had not come out yet.

The panel is not tied to a chart and is not kept across sessions.

## Where the code is

`crates/calendar` (`degenview-calendar`) holds everything that draws nothing, and names no network,
thread or clock: the caller gets the pages and says the time.

| Module | Holds |
| --- | --- |
| `release` (re-exported at the root) | A release and how its figures are written |
| `concern` | Which charts mark releases, and of which economies |
| `biquote` | The provider's answers, asked for through a `get` the caller gives |
| `refresh` | When to ask again |
| `placement` | Which releases a chart marks and which bar each sits on |
| `week` | The calendar panel's filters and the days it lists |

The app keeps the requests (`service::calendar`), the background work and repaints
(`host::calendar`), the markers (`model::chart::events`), the saved filters (`store::calendar`) and
the screens.

## MCP and Doji

`degenview_get_economic_events` (`mcp::calendar`, permission `markets.read`) gives the same
releases to an MCP client and to Doji, with no chart and no app thread. It lists `from` to `to`
(UTC days, default a week from today, or the week ending on a past `to`; at most 31) for every economy, the `countries` named, or the
economies of a `source` and `symbol` (`concern::countries`, as a chart of that market; a market
that offers no events is `UNSUPPORTED`). `min_importance` defaults to `high`. It asks the provider
on each call (`McpShared::calendar_fetch`, on biquote's lane), stops between pages once the caller
has given up, and keeps nothing. Days outside what the provider holds are marked `partial` with a
note, so a missing release is not read as none; figures are the
text the app writes, with the current time and whether each release is out.

## Data

`https://biquote.io/api/calendar` (no key) is read through `service::net`, so the proxy setting
applies. Charts ask for the important releases of the whole window; the panel asks for every
release of one week (with the day either side: the provider's `to` takes its first midnight only),
and for `/api/calendar/countries` once. Measured 2026-12-19:

- The provider keeps about 90 days back and 90 ahead. Older bars have no markers. Measured
  2026-12-21: the oldest release was 90 days back to the hour, the newest scheduled 87 days ahead.
- An answer holds at most 500 events and has no next page: the window is asked for 30 days at a
  time, and a full answer is halved and asked again. `from` equal to `to` is refused.
- `eventId` names a series, `id` one row; neither is relied on beyond deduplicating one fetch.
- A `timeMode` of `date` means the clock is a placeholder (always 00:00); only the date is shown.
  `tentative` (a central bank decision, an auction) carries the expected time and is read as one
  (174 `date` and 328 `tentative` rows in six months, 2026-12-20).

`host::calendar::CalendarHost` holds the answers for every window, in memory: one list for charts,
one per week the panel has shown. Only a chart that marks releases, or an open panel, asks. Each is
fetched every 15 minutes, every minute while a release that is out
still lacks its figure, and right after the next one is due; a failure keeps the last list.

## Differences from TradingView

- Which releases count as important is the provider's rating, not TradingView's.
- The calendar panel lists economic releases only: no Earnings, Dividends or IPOs tabs.
- It has no time zone filter (it follows the chart's) and no toolbar button of its own.
