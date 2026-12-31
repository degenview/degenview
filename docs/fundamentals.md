# Fundamentals and corporate events

Company data comes from the providers themselves and is cached on this computer. Everything that
does not draw lives in the `degenview-fundamentals` crate (repository `degenview/fundamentals`,
pinned exactly like `degenview-brokers`); its `docs/providers.md` states what each endpoint was
verified to return.

## Today

For US stocks:

- dividends and splits (Alpaca's corporate actions, with the Alpaca sign-in while one is saved, else the saved keys),
- earnings: the days results became public (SEC EDGAR), once an address is saved under
  Settings ▸ Market Data ▸ SEC EDGAR (`sec.contact`, this computer only; `DEGENVIEW_SEC_CONTACT` while none is
  saved). Without it nothing is asked of the SEC.

## Parts in the app

| Where | What |
| --- | --- |
| `service/fundamentals/` | The one running service: its transport over `service::net` (so the proxy setting applies), the saved keys, clearing |
| `host/fundamentals/` | `FundamentalsHost`, shared by every window: `view` asks for a security and returns what is known now |
| `model/chart/events/` | Which bar an event belongs to, and how close markers share a place. Pure |
| `workspace/events.rs` | Hands each stock chart's card its actions and company every frame, asking only for what the chart marks |
| `mcp/fundamentals/` | `degenview_get_fundamentals`: the same figures for an MCP client, asked through `FundamentalsHost::ask` and read with `peek` (no window to repaint), a `markets.read` tool ([MCP](agent-guides/mcp.md)) |
| `ui/settings/sec_edgar.rs` | The SEC contact page |
| `ui/chart/card/events.rs` | The markers: placed and painted with the frame; hover, click and the dashed date line on the live chart only |
| `ui/fundamentals/event_popover.rs` | What a marker says |
| `ui/chart/settings/events.rs` | The Events page; the choice is `ChartCanvas::events`. Its errors are read from what the chart already asked for (`FundamentalsHost::known`): opening the sheet asks nothing |

## Financials window

One window (`app/financials`), showing whichever stock was last asked for: from the chart menu's
"Financials…", a pinned marker popover ("See all AAPL earnings", "More AAPL dividends", each at
its page) or the watchlist summary's buttons.

| Where | What |
| --- | --- |
| `ui/fundamentals/financials/` | Pages: overview (valuation at the last price, income, returns, latest results, next announced dividend), statements, statistics (ratios), earnings, dividends, filings |
| `ui/kit/table.rs` | The earnings, dividends and filings tables (also paper and live trading) |
| `ui/fundamentals/labels.rs` | Words for every metric (exhaustive `match`) |
| `ui/kit/column_chart.rs` | The columns |

Statements and statistics are the same grid: a chart of the chosen row over sticky names and
period headings; parts fold under their row; hovering a figure shows its concept, filing and
whether it was derived or restated. The last price is the Alpaca quote, leased while the window
draws; the open window draws four times a second, since a quote wakes only the root and tab
windows. A figure that cannot be given soundly shows why (`labels::unavailable`).

What the figures are is the crate's: which metrics and periods exist (`MetricId`,
`Statement::rows` by industry), a statement's table with its change from a year before
(`CompanyFacts::table`, built when the facts or page change, never per frame), the overview's
latest figures (`CompanyFacts::latest`: twelve months or a year, never one quarter), the figures
a release reported (`by_period_end`) and the dividend totals
(`CorporateActions::dividend_summary`). Only periods with figures are offered. A figure not
reported is a dash, never zero.

The releases are the filings' own: the Earnings page and the watchlist panel's last report show
them when the figures could not be loaded.

An earnings row names one release and links its report, so its figures are the ones that report
first stated (`as_released`). A later restatement, or a figure the report left out and a later
filing filled in, is not shown there: the row says a dash. The statements and the page's EPS chart
show each period as most recently stated.

A price is set against stated figures only once the splits are known: while the corporate actions
are loading or could not be had, valuations say so (`Unavailable::ActionsUnknown`) and are never
worked out as if there had been none.

## Figures behind the filings

The SEC's facts can trail its filings by weeks or a year (on 2026-11-29: NextEra by two quarters,
Toyota and TSMC by a year). The Financials window and the watchlist summary then say how far the
figures reach and which report is not in them (`ui::fundamentals::message::behind`).

A price tick costs the sidebar and the overview almost nothing: the crate works each series out
once for the facts it holds.

## Watchlist summary

The detail card itself, for every market, is laid out like the top of TradingView's details
panel: the row's own logo and the short name, the full name and venue, a stock's industry, the
price with its change, whether it trades and when it was last updated, and the day's volume against
its 30-day average. Both volumes come from the same daily candles (`degenview_market_core::market::trend::day_volume`),
so they compare; the average counts the current day. For US stocks daily candles are Alpaca's
consolidated (SIP) bars, 15 minutes late on the Basic plan, so the figures are whole-market volume,
unlike the IEX volume of an intraday chart. The sidebar's scroll bars are always shown.

Under the watchlist's detail card, a US stock (an Alpaca market) is summed up
(`ui/fundamentals/summary/`): key stats, quarterly diluted EPS, dividends with the payout ratio,
and one statement charted over five years or quarters, with buttons into the Financials window at
that page. The panel then scrolls and can be dragged taller; other markets keep the fixed card.
Data is asked for only while a stock's card is drawn. With no SEC contact saved, what would come from the SEC is replaced by one
sentence and "Set up SEC EDGAR", which opens Settings on that page; dividends, from Alpaca, still
show.

It follows TradingView's details panel (looked at for AAPL and NFLX, 2026-11-29): the order of the
sections and the figures each statement chart draws (income: revenue, net income, net margin;
balance sheet: assets, liabilities, liabilities to assets; cash flow: operating, investing,
financing). Left out because neither provider has it: the next report's date, EPS estimates,
shares float, beta, and the company profile. Left out because it is not fundamentals: performance,
seasonals, technicals, analyst ratings, bonds and options.

## Rules

- **Asking is the only trigger.** A view calls `FundamentalsHost::view` each frame it shows
  something. Nothing is scheduled, so a hidden tab downloads nothing. An MCP client asking
  for company data is the one other trigger (`FundamentalsHost::ask`, on that call only).
- **Only Alpaca markets are securities** (`host::fundamentals::security`). Never match another
  source's symbol to a company.
- **Markers never touch prices or the scale.** Alpaca's candles are already
  adjusted for splits, not for dividends (`adjustment=split`); showing either changes no data.
- **Dates are New York calendar dates.** A candle's date is its stamp's UTC date
  (`session::bar_day`): a folded bar opens at UTC midnight, which read as an instant is the
  evening before. "Upcoming" is measured from today, a replay's from when its newest bar stopped
  trading (`session::traded_until`, not the bar's `close_time`), which knows half days and the
  exchange's scheduled holidays (`session::is_holiday`); closures called once are not in it.
  A bar of a day or less takes the first bar trading on or after the date; a longer bar takes the
  one whose period holds it. Past the newest bar, the slot comes from
  `degenview_market_core::market::bucket::Calendar` (weekends and holidays skipped).
- **A replay shows nothing past its newest bar**: Alpaca states no announcement date, so an
  upcoming action cannot be shown as known then.
- **Earnings**: an `E` is dated by the 8-K item 2.02 that announced the results, else by the
  periodic report and then called "Results filed", never an announcement. The square is grey:
  there are no analyst estimates, so no surprise to colour it by, and there are no upcoming dates.
  Before/after market is read from the SEC's acceptance time. On bars shorter than a day, a
  release marks the bar it was made in, or after the last hours drawn (the close, 20:00 with the
  post market) the next session, also while the
  candles lag behind it (`events::bar_of_event`); a replay shows a release only once its newest bar's last session
  closed after it, and of that release only the filings public by then (`ChartCard::releases`).
- Chart types that close bars by price movement (`!ChartType::is_time_based`) place a marker on
  the constructed bar its candle went into, and show none for a date still to come. Heikin Ashi
  has one bar per candle and is marked like candles.
- The cache is the crate's own SQLite file under the cache folder (`disk::Kind::Fundamentals`),
  never the app's store, never synced. Settings ▸ Storage counts and clears it. While the service
  runs it alone deletes that folder (`DiskCache::clear`): a chart on screen reopens the
  database as soon as it is cleared.

## Pointer

- Pointing at a marker shows a preview that takes no pointer (`kit::popover::preview`), with a
  dashed line down its date. A click pins the popover; Escape, a click elsewhere, a click on the
  marker or a change of market puts it away.
- A press on a marker neither pans nor selects what lies under it. An armed drawing tool, the
  Eraser and Demonstration cursors, Zoom In, Select portion and a pick of bars come first: markers
  then take no pointer at all (`ChartCard::markers_take_pointer`).
- A popover spells out at most three events of a crowded marker; zooming in separates them.
- Only a pinned popover has buttons. The two into the Financials window are worded and placed as
  TradingView's (seen 2026-11-29). A split's popover has none: there is no splits page.

## What the provider does not give

- No declaration or announcement dates.
- Amounts are as paid then, not restated for later splits.
- Alpaca makes no promise how soon an announced action appears.

Seen on TradingView (2026-12-08, `AAPL` hourly): with extended hours an earnings release at 16:30
marks the 16:00 bar and a dividend the 04:00 bar of its ex-date; on 24 hours the dividend marks the
20:00 bar of the evening before.

## Not verified yet

- The Financials window's layout against TradingView's.
- Marker shapes, placement, grouping of close events, and hover and click behaviour against
  TradingView (its popovers did not open for the browser used to look). Default visibility (all
  on) and the settings order were seen in TradingView.
- In a real window: replay, the offline and bad-key states, markers on intraday bars, and any of it
  on Windows or Linux. Checked live on macOS (2026-11-30): markers on weekly charts, popovers and
  their buttons, the Financials pages and the watchlist panel, with Alpaca's dividends and splits
  (its cash dividends name no currency).
