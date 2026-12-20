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
- Only releases the provider rates `high`.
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
| Only future events | on |
| Events breaks (colour, dash) | off |

A marker's right-click menu has **Settings…** and **Hide events on chart**. In a replay, "future"
is from the replay's moment, and releases past the newest bar are marked, as TradingView marks them
(company events are not: nobody knew their date ahead). Unlike TradingView, a release that has not
come out at the replay's moment shows no actual figure.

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

The app keeps the requests (`service::calendar`), the background work and repaints
(`host::calendar`), the markers (`model::chart::events`) and the screens.

## Data

`https://biquote.io/api/calendar` (no key) is read through `service::net`, so the proxy setting
applies. Measured 2026-12-19:

- The provider keeps about 90 days back and 90 ahead. Older bars have no markers.
- An answer holds at most 500 events and has no next page: the window is asked for 30 days at a
  time, and a full answer is halved and asked again. `from` equal to `to` is refused.
- `eventId` names a series, `id` one row; neither is relied on beyond deduplicating one fetch.
- A `timeMode` of `date` means the clock is a placeholder (always 00:00); only the date is shown.
  `tentative` (a central bank decision, an auction) carries the expected time and is read as one
  (174 `date` and 328 `tentative` rows in six months, 2026-12-20).

`host::calendar::CalendarHost` holds one list for every window, in memory. Only a chart that marks
releases asks for it. It is fetched every 15 minutes, every minute while a release that is out
still lacks its figure, and right after the next one is due; a failure keeps the last list.

## Differences from TradingView

- Which releases count as important is the provider's rating, not TradingView's.
- There is no "See all economic events" button: DegenView has no calendar view.
