# Portfolio page

The Portfolio tab: the shared top bar (`ui/portfolio/tab/bar.rs`: portfolio picker, currency, privacy, Import or Export, Add Transaction), a section bar
(Overview, Holdings, Transactions, Statistics) and the page of the selected section. The grid
cards are a separate surface: see [portfolio cards](portfolio-cards.md).

## Where things live

- `ui/portfolio/tab/mod.rs`: the tab (`PortfolioTab::ui`), the centred column (`capped`), and the
  order of a frame (see "One frame"). `tab/figures.rs`: the feeds and the figures they give;
  `tab/pages.rs`: the section bar and the four sections; `tab/sheets.rs`: which sheets are open and
  what their answers do to the ledger; `tab/import.rs`: the import and export sheets.
- `host/portfolio/mod.rs`: `PortfolioHost`, the ledger, its saved preferences and history rebuilds;
  `host/portfolio/import_flow.rs`: the import and export work (file dialogs, parsing, matching, the
  ledger write) the sheets drive.
- `service/portfolio/quotes.rs`: `PortfolioQuoteFeed`, the valuation the views read.
- `ui/portfolio/overview/`: the Overview (hero, key figures, charts, lists); `ui/portfolio/statistics/`:
  the Statistics tab; `ui/portfolio/blocks.rs`: the painting helpers and stat cards both share.
- `ui/portfolio/history_notice.rs`: the "Incomplete" badge and the sentences about what a value
  history leaves out; `model/portfolio/gaps.rs`: the marks behind it; `service/portfolio/daily.rs`:
  an asset's daily candles and why they could not be had.
- `ui/portfolio/holdings/` (the page, its `band` and its `row`), `ui/portfolio/transactions.rs`,
  `ui/portfolio/grid.rs`: the tables.
- `ui/portfolio/charts/`: the value history and the allocation, and the line, fill and arc
  the hero and the grid cards draw theirs with; `ui/portfolio/text_stack.rs`: lines of text one
  over the other, such as a ticker over its name.
- `ui/portfolio/sheets/`: New Portfolio (`create`) and Manage Portfolios (`manage`).
- `ui/portfolio/empty.rs`: the pictures and introductions for a page or panel with nothing in it.
- `ui/portfolio/gallery_tests.rs`, `state_gallery_tests.rs`: hand-run galleries of the pages and
  sheets, the second in their rarer states (see "Looking at it"); `click_tests.rs` and
  `tab/flow_tests.rs`: the sheets and the whole tab clicked through over a ledger in memory.

## One frame

`PortfolioTab::ui` computes first and draws after:

1. `Sources::gather` drives the quote feed and the history for the portfolios in view and returns a
   `PageFigures`: transactions, holdings, closed positions, totals, histories and how the prices
   stand. What follows from the ledger and the quotes alone is `PageFigures::new`, which touches no
   feed and no window and is tested with made-up data.
2. `Pages::show` draws the open section from it. `Pages` holds the state of all
   four, so the Overview can open the Transactions of one asset; anything else a section wants
   comes back as a `PageRequest` (edit this transaction, open this asset, save this sort).
3. The tab hands the requests to `Sheets`, or to the host for the sort. The asset detail is drawn
   with the page, since it shows the same figures; the other sheets follow, lowest first.

The figures are worked out again every frame, also when nothing changed, except for the assets a
history leaves out (`UnpricedMemo`) and the intraday replay.

## Revaluation is throttled

The quote book changes several times a second while markets are busy. Every change used to
rebuild the projection (holdings, history, cards) and flip `is_updating`, which made the hero's
"Updating…" label flash. Now:

- A **price tick alone** (same ledger, selection and currency, a valuation already published)
  revalues at most once per `REFRESH_INTERVAL` (2 s). A tick inside the window is not recorded, so
  the first frame after it picks it up; `PortfolioQuoteState::refresh_pending` asks the host for
  that frame.
- `is_updating` is true only while a valuation is being built where there was none: the first
  load, or after the ledger, selection or currency changed. Those are never held back, and the
  views show them as a loading state, not as a label.
- A revaluation that produces the same projection does not repaint.
- The hero shows no "Updating…" label. A dot beside the price caption says how current the prices
  are (`PriceStatus`: green live, orange cached or partly unpriced, red failed).

## Value history

- A daily point is stamped at a local midnight and means the portfolio **at that instant**: the
  holdings after every transaction before it, priced at the close of the last daily candle that had
  finished by then (`last_finished_bar_at`). A candle still forming is never used, so a point never
  sees a price from after its holdings. Today's point is therefore priced at yesterday's close; the
  live value covers today.
- The Portfolio page keeps the system time zone, not the one chosen in Settings: its stored days
  are cut there. Local midnights follow it through `service::system::timezone` (`ZoneOffset`): a
  daylight-saving day is 23 or 25 hours. Non-macOS builds and tests read UTC. The transaction
  editor still shows a past time with today's offset.
- A rebuild carries `transactions_fingerprint` of the transactions it was computed from and is
  stored only while the portfolio still has exactly those (an edit made while it ran drops it).
  The fingerprint is stored in marks (`basis`), so it is a fixed hash, FNV-1a over 64 bits of a
  documented byte encoding of each transaction's fields, added up so the order does not matter
  (the standard hasher may change between Rust releases and would void every stored basis). The
  frame reads it through `Bases`, kept by the host and cleared whenever it publishes a new ledger,
  so a marked portfolio with missing days costs no pass over its transactions per frame. The
  fingerprint covers the transactions' ids, which a move to new hardware retags, so each marked
  portfolio's `basis` no longer matches afterwards: it is rebuilt once, and the new mark converges.
- A rebuild fetches only the assets the stretch holds at its start or buys within it (a purchase dated
  after now is not within it): one sold
  before it costs no request and says nothing about it, and a portfolio that holds none gets its
  points with value zero (what it realized stays). A rebuild that could not get such an asset's
  daily candles for the stretch, or got only some of them, stores what it could price (so the chart
  has something) together with an `UnpricedHistory` mark (`model/portfolio/gaps.rs`): where the
  stretch begins (`from`), a `HistoryGap` per asset saying why, the day the candles of an asset that
  begins late do begin (`priced_from`), the fingerprint of the transactions it was built from
  (`basis`) and the moment it reached (`through`), when to try again (`retry_at`), how many tries
  in a row have left a gap that waits for the clock (`attempts`), the state of the key each
  `NoKey`/`Denied` gap waits for, by source (`keys`: whether it was saved, the run of the app that
  counted, and in that run how many times it had been replaced or removed), and which `NotListed`
  verdicts were doubted (`doubts`: `pending` or `spent`). The mark lives in the ledger
  snapshot (`unpriced_history`) and the local `portfolio.unpricedHistory` setting, written in the
  same transaction as the stretch, so a restart keeps it. The change count of a key means something
  only within the run that counted it (`key_standing::run`, a random number chosen when the app starts, never a clock's reading), so a key
  state is stored with both and `KeyState::differs_from` reads the count of another run as 0, where
  a run starts: a reload within the run keeps what the mark counted, a restart does not carry it
  over. A mark an older version wrote decodes with no `basis`, `keys` or `doubts`, which
  never says its stretch was tried or what it waits for, and loses the gaps that need a day it does
  not have; the next rebuild writes it whole.
- **A mark that cannot be read is not the person's data.** The marks are read one portfolio at a
  time and leniently (`Store::setting_entries`; the transactions and snapshots stay strict): a mark
  this version cannot decode, such as one a newer build wrote with a reason this one has no name
  for, becomes a mark that only says where its stretch began and that it is due
  (`UnpricedHistory::to_rebuild_from`), so that portfolio's history is rebuilt and the mark written
  again. A mark that does not even say where it began, or a setting that is no map, would leave
  stored points understated with no badge and no retry, so it stands in as a due mark from the
  portfolio's first transaction: for the portfolio whose entry cannot be read, and, with the whole
  setting unreadable, for every portfolio with stored points. The other portfolios keep theirs, and
  the ledger loads and stays editable. Deleting a portfolio removes its entry from the stored
  setting without reading the others.
- **Why, and whether to ask again** (`service/portfolio/daily.rs::gap_of`, from the provider's own
  `ErrorKind`, never its text; `HistoryGap::retry`). Asked again after a pause: `Unreachable` (rate
  limited, transport failure by `is_transient`, interrupted, or no exchange rate), `Refused` (the
  venue refused or sent something unreadable), `Blocked` (Bybit, Gate.io and MEXC's open endpoints
  answered 403: not available in the person's country, or a client that asks too often, which
  passes) and `CutShort`. Asked again when a key is saved: `NoKey` (no key saved), which nothing but
  a saved key mends, and `Denied` (unauthorized, not in plan), which is also asked once a day
  (`Retry::WhenKeysChangeOrDaily`), since a plan upgraded at the venue leaves the key as it is.
  Only recorded: `NotListed` (unknown symbol, no data, not on the feed,
  no such timeframe or time range) and `StartsLate`. A recorded gap is cleared by a rebuild that
  prices the asset, by a ledger change that takes the asset out of the portfolio (a remap, a delete:
  `UnpricedHistory::settle` keeps earlier gaps only for assets still held), and by deleting the
  portfolio. A later stretch that prices an asset an earlier one found `NotListed` makes the mark due
  once (the verdict may have been one empty answer): the asset is `pending` in `doubts` until the
  earlier stretch is asked for, and then `spent`, however it answers, so the same asset does not
  repeat the cycle each day. `StartsLate` is not doubted this way, since new days are always
  covered. A retry of the very stretch the mark describes (same `from`, same `basis`) on the day it
  was built (the day of `through`, in the person's time zone) does not request an asset it found
  `NotListed` (`UnpricedHistory::standing_unlisted`; not a `pending` one): its gap carries over and
  its days are valued without it, as before. A verdict is good for the day it was given, so the
  rebuild of a new day asks, once, which is how a market that is listed again is noticed, also for a
  portfolio that holds only such assets (nothing stored, so every new day rebuilds it). `StartsLate`
  assets are asked for again, since their candles are what prices the days that follow.
- **Rebuilding is decided by the mark, not by a timer in memory.** `rebuild_start` returns the
  earliest of the day an edit invalidated, the first day missing after the newest stored point and
  the mark's `from` once `retry_at` is due. Where a stretch may begin is defined once, for all
  reasons, the first missing day included (so a portfolio whose transactions are all dated in the
  future is rebuilt from today, stores that day, and is left alone until the next one): not before
  the portfolio's first transaction (`Bases` keeps its moment beside the fingerprint) and not after today, whatever an edit's date or the mark says; `UnpricedHistory::settle`
  (given the first transaction's day) reads a previous stretch that says it began earlier as beginning at the first transaction, so a
  rebuild from there replaces the mark and does not keep its old gaps and wait as an earlier stretch
  (which would leave the mark due at once, for ever). A mark's times are also bounded when it is read
  (the years 1 to 9999), so a corrupt number never reaches the calendar sums. An invalidated or missing day the mark `has_tried`
  (same `basis`, not before `from`, the rebuild reached today in the person's time zone, which a
  rebuild that claims a moment still to come, from a clock that was ahead, did not, mark not
  due) is not asked for again today: a rebuild that stores no points (nothing could be priced, or
  every day was one a late asset is held on) leaves the history looking like missing days, and that
  is what lets the wait survive restarts, reorders, syncs and edits to other portfolios. A change to
  the portfolio's own transactions changes the `basis`, so it asks again at once, and a day after
  `through` is new: a market whose first candle was today's may be priced tomorrow, so a portfolio
  that stored nothing is rebuilt at most once a day, and one that stored points is rebuilt from the
  first day after them.
- **Backoff.** Each rebuild that leaves a gap that backs off (`Retry::After`) waits longer than the
  one before (`UnpricedHistory::wait_after`, counted in `attempts`, which a restart keeps): 10, 20,
  40, 80 minutes, then 2 hours for twelve failures in a row (a day), and after that a day, so what
  keeps failing (a blocked country, a venue that is gone) costs one rebuild a day and not twelve.
  A `Denied` gap waits a day (`Retry::pause`), and does not count: a rebuild
  that leaves both waits the shorter, and one that leaves only the refusal starts `attempts` over.
  A new run of the app asks once more for the gaps that back off, whatever their wait: the venue may
  be well again after the app was closed. The mark remembers the run that last asked about them
  (`run`, set from `key_standing::run` by the rebuild; a mark an older version wrote has none and is
  asked once), `PortfolioHost::follow_marks` makes it due when that is not this run, and the rebuild
  records this run, so it is once per run, and the backoff goes on counting. The gaps that wait for a key,
  a day (`Denied`) or nothing (`NotListed`, `StartsLate`) are not asked this way.
  The host asks egui for a frame at the next moment a stretch is due (`next_history_wake`, for the portfolios that are rebuilt, archived ones not: its
  `retry_at`, which holds the daily wait of a refused key, the start of the day after the one it
  reached, the end of a pause after a result that could not be stored, and the end of the pause after a mark that could not be saved), since nothing else
  draws an idle window. The schedule is worked out from the gaps that wait for the clock (`UnpricedHistory::schedule`),
  each with its own wait: a stretch rebuilt for a new day waits from now for the gaps it found,
  and an earlier stretch's gaps it did not find again keep their `retry_at` and `attempts`, so
  that a day's rebuild never pushes back, or starts over, what is already waiting. The mark is due
  at the first of them.
  A mark with no `retry_at` (only recorded gaps, or `NoKey` gaps) never makes a rebuild by itself,
  though the daily rebuild of new days carries it on. A mark
  with a `NoKey` or `Denied` gap becomes due when a key it waits for is not as it was when the
  stretch was built (`PortfolioHost::follow_marks`, every frame): saved or removed, or replaced in
  the same run (counted by the key stores themselves, only for a save that changes the key: Settings
  autosaving what it already holds changes nothing; a state of another run counts from 0, so a mark
  read back after a restart wakes when the key is replaced in that run, not when the app starts). The app starting, the
  key of another provider, or any other key saved changes nothing, and a wake-up that could not be
  stored is found again after a minute (`keys_paused_until`). **The frame does no I/O and takes no
  lock for this:** it reads `api_keys::key_stamp`, which is the key stores' atomics
  (`keychain::key_standing::KeyStamp`: saved or not once known, and the change count). Whether a key
  is saved is not known until a store has looked at the Keychain item's attributes (never the
  secret, so never a prompt) or been written to; the first sight after launch of a source some mark
  waits for is looked up by a worker (`PortfolioHost::sample_unknown_keys`, a `work_queue::Pending`
  polled each frame, one at a time), and until it answers nothing is decided about that key. The
  rebuild worker reads the same state with the lookup (`api_keys::sample_key`). A later stretch
  keeps the earlier gap and its `from`; one that starts at or before it replaces it. The keys a mark
  waits for are those of the sources of its gaps that wait for one, each as it was when the wait
  began (the earlier stretch's, where it had one; `UnpricedHistory::settle`), so a source nothing
  waits for any more is forgotten and a later stretch does not hide a key saved meanwhile. A result that could not be stored waits a minute
  (`HistoryRebuilder::defer`), as does a ledger that could not be replayed.
- **A partial retry.** A retry that prices some of the assets a stretch left out stores the whole
  stretch again, so an asset it could not price this time (and did before) is left out of those days
  until the next retry; it heals as the gaps do.
- **Edits.** A rebuild that priced nothing keeps the points no edit invalidated and drops the ones
  from the edit on, so the chart never shows a value that includes a deleted buy.
- **Cut short and late.** A time range that fails for a passing reason is followed by the newest
  1,000 candles, which price the recent days: those assets are `CutShort`, and the whole range is
  asked again with the backoff. A range that answers nothing, or a source that never pages back
  (CoinGecko, Polymarket, DexScreener get the newest 1,000 for a longer span), gives `StartsLate`:
  asking again cannot help. One rule for every reason (`build_snapshots`): a day with a held asset
  that has no price is a point, flagged incomplete, whose value leaves that asset out, so the same
  days are points whether the asset's candles could not be had (`Unreachable`) or begin late
  (`StartsLate`), and a retry that finds more candles never makes fewer points.
- While a mark covers the portfolios in view, the Overview's Portfolio Value header (beside the
  range control, not over the 1D intraday replay) and the Statistics Value Range strip show an
  orange "Incomplete" badge (`ui/portfolio/history_notice.rs`; the assets it names are found from the
  ledger by `UnpricedMemo`, which reads every transaction, only when `PortfolioHost::revision` or the
  portfolios in view change, not every frame); hovering it gives one sentence per
  reason (and per venue, day and remedy where the sentence says them), naming the assets and what
  to do: add a key in Settings, remap in Holdings (only for an asset held now, since Holdings lists
  only open positions and has the only remap menu), or that DegenView tries again later (the
  interval is not in the text: it grows). Each sentence says what `build_snapshots` does for that
  reason: every day is a point valued without the asset, and a late asset's says from when its
  prices begin ("no prices before {date}, so this history leaves it out before then"); a market
  that is not listed says only what is true when it is the only asset held (no value at all) as
  well as beside others: "so this history cannot value it". A gap's day is the
  one of the portfolio whose reason is listed, not the latest of any. Two markets with one ticker are told apart
  by their pair and venue. The badge is laid out in the room between the title and the control
  beside it (the whole badge, else a dot, else nothing; `history_notice::fit`), never over either.
  When nothing could be priced at all the Portfolio Value chart says so with the first reason
  ("History Unavailable") instead of "No History Yet".
- Candles quoted in another currency than the portfolio's are converted at each day's rate
  (`in_currency`, the same FX service as the live valuation); a day with no rate has no candle.
  A span over 1,000 days asks the provider for a time range where its venue pages back
  (`service::pages_back`); the rest give their newest 1,000. Where an asset's candles really begin
  after the stretch needs them, the days it is held on before then are points flagged incomplete and
  the asset is marked (see "Cut short and late"). The 1D chart is still dollar-quoted markets only.
- A ledger that cannot be replayed (a sale of more than is held) is shown as an error, not as an
  empty portfolio, and its history is not rebuilt into zeros.
- Realized profit counts positions closed completely (`holdings_and_closed`), not only the open
  holdings. Quantities carry float error, so a remainder within 1e-12 of the position's peak
  quantity counts as zero.

## Currencies

`PortfolioCurrency` is what a portfolio reports in, a transaction is priced in and a holding's
market is quoted in; `format::PORTFOLIO_CURRENCIES` is the list the pickers and CSV import read.
A market quoted in a currency outside it is counted as dollars (`from_quote_symbol`), so
`holdable` refuses a listing outside the US priced in one.

A new fiat currency also goes in `service/fx/frankfurter.rs` (`QUOTES`; a test compares the two).
Rate files written before it lack it: kept current rates that miss a currency asked for are
fetched again however young, and so is a stored day that lacks one (an older day of the week
answers only when that fetch fails). An older build cannot read a ledger naming the new currency
([Newer versions](icloud-sync.md#newer-versions)).

## The bar

`ui/portfolio/tab/bar.rs` draws the tab's top bar on the shared flat bar (`ui::kit::bar`, see
[Workspace toolbar](workspace-toolbar.md)): `kit::bar::HEIGHT` (44) on `theme::chrome()`, the same
as the chart's toolbar, across the whole window (only the page below is capped at
`CONTENT_MAX_WIDTH`). Left: the portfolio menu (its name, never dropped when narrow) and the currency
menu (disabled, with the candle indicator, while a conversion rebuilds the valuation). Right, from the
edge: the privacy toggle (lit while values are hidden), Add Transaction (its label drops to the icon
when narrow) and the Import or Export menu; the last two only with a portfolio. With no portfolio at
all the bar is dropped with the section strip (`shows_header`).

## Layout

- The host puts the section bar and the page in one column at most
  `CONTENT_MAX_WIDTH` (1480) wide, centred, so a full-screen window does not stretch rows and
  tables across the screen. The pages keep `PAGE_MARGIN` (16) inside that column; the section bar
  is inset by the same amount (`aligned`), so its tabs share the
  content's left and right edges at every window width.
- Overview has two layouts. From `WIDE_MIN` (1000) of content width it puts a `SIDE_WIDTH` (400)
  column beside the main one: value chart over holdings on the left, allocation over the best and
  worst performer tiles on the right, each pair ending level. Below that everything stacks, as
  before, with the performers as short cards. Statistics key-figure rows go from four across to
  two below 640.
- Statistics: a hero (total P&L large, how it splits between unrealized and realized in the
  middle, the 24 h move at the edge), four value cards, a Value Range strip (today's value
  between the history's low and high), then P&L by Asset beside a side column (from `WIDE_MIN`):
  the Win Rate ring over the four activity cards two across, both columns ending level at the
  taller of the bars and the side column. Below `WIDE_MIN` the Win Rate, P&L and activity cards
  stack. The P&L rows share their panel's height within 30 to 54 pt; below 520 pt the percentage
  column is dropped.
- Holdings: a summary band (total value and profit; one bar of how the money divides, in the
  colours the Overview's donut gives the same assets) above the search field and the table.
  Rows are 52 pt: the 24 h move is a tinted pill, the allocation cell carries a bar against the
  largest position, and P&L is the amount over its percentage. The band shows skeletons while
  prices load and is absent for a portfolio with no holdings.
- Transactions: the same band above the toolbar (the ledger's count with buys and sells, one bar
  of the mix by type in the capsule colours, fees paid), 48 pt rows with the date over the time,
  the asset over its name, and a tick in the type's colour at the row's edge. The table shows
  100 rows per page (25, 50, 100, 250 or 500 from the footer's menu); the footer's pager appears
  once the filtered list has more than 25 rows. A change of filter, search or sort returns to
  page one. The Type and Asset menus are as wide as their longest entry. The shared table
  code (`portfolio_grid`) is unchanged apart from a `put` text helper both bands use.
- Every block has a fixed height and paints at measured positions, so nothing reflows while prices
  stream in.

## Asset picker

The Add Asset, Remap and CoinMarketCap Match sheets share `portfolio_asset_picker`. It is built
from the pieces the symbol picker shares (`ui/chart/picker_kit`): the header art for the section, and
under the suggestion chips the same Recent card (`widgets::recents_card`) over the same stored list
(`addTicker.recentMarkets`), so a pick here appears in the symbol picker and the other way round. Crypto and stock markets are
kept; prediction markets and CoinMarketCap indices are not, so the Predictions section has none.

## Import sheets

Both import sheets open with the picker kit's header art (the CoinMarketCap scene, and the Portfolio
scene for the preview) and use no accent colour: the main button is the neutral Primary footer
button, a ticker's filled button is the inverse of the sheet (light on dark, dark on light), and
colour only carries meaning (green ready or matched, orange to match or a warning, red an error).
They share `card_background`, `problem_card` (errors and warnings, scrolling when long) and
`status_dot` from `portfolio_import_preview`.

**CoinMarketCap import** (`portfolio_cmc_import`). A band says how many tickers have a market
(`tally`) with one bar split by state: matched, searching, to match, skipped. Each ticker is a
fixed 60 pt row: its initials (or the market's icon once matched), the transactions it carries, an
arrow, then the market with the exchange's logo and an Auto-matched pill, or Searching, Skipped,
Not matched; the actions follow the state. Fee exchange rates are their own card with a progress
bar, a loaded line, or one row per failure with Skip Item. The footer counts the transactions that
will import.

**Import Preview** (`portfolio_import_preview`). A band with the transaction count, buys, sells
and assets, and the Transactions page's by-type bar (`type_mix`); then errors, a failed import and
warnings as cards; then the rows in the Transactions table's own cells (the type tick, date over
time, asset over name, type capsule), newest first; the footer says Ready to import, N errors to
fix or N warnings, and carries Import N Transactions.

The header menus (portfolio, currency, Import or Export) take the labels they will show and open
exactly as wide as the longest, never narrower than their button.

## Asset detail

`portfolio_asset_detail`, the sheet a double click on a holding opens. The picker kit's header art with
"BTC Transactions" over "Bitcoin · Binance · Values in USD"; the position as one card of eight
figures (two rows of four on a hairline grid, each cell reserving the caption line so figures
line up); and the asset's transactions in the Transactions table's own cells (type tick, date
over time, type capsule), with a row menu sized to its labels. An asset whose transactions net to
zero shows a note in place of the card.

## Edit Transaction

`portfolio_transaction_editor`: the picker kit's header art with a line that says what the sheet does in
its mode, a card for the asset (icon, ticker over name, where its prices come from), the type
tabs, then the fields and the summary card. No accent colour: the main button is the neutral
Primary one whatever the type, and the quantity is selected on open instead of keeping the
last sheet's cursor.

Asset subtitles come from `asset_subtitle`: a pair reads BTC/USDT, and CoinGecko's bare tickers
get the currency they are priced in (PEPE/USD). Row menus (the ... button) are sized to their
labels with `fit_menu`.

## New Portfolio

`portfolio::sheets::show_create`: the picker kit's header art, a name field, and a grid of base-currency
tiles with no accent colour (the chosen tile is the one in full ink with a check). A name another
portfolio already has shows a warning and disables Create Portfolio (and Return), since the
ledger would refuse it; the warning line is reserved, so the sheet never changes height.

## Manage Portfolios

`portfolio::sheets::show_manage`. The sheet opens with the picker kit's header art and uses no accent
colour. Each portfolio is a fixed 68 pt card: a grip of dots (drag to reorder, a line shows where
the row lands), its base currency on a tile, its name (click to rename in place) over what it
holds, then a green Viewing pill or a grey Archived one, Duplicate and Delete. A rename that
clashes with another portfolio's name shows the reason under the field in red and is put back
instead of being sent; Escape puts the old name back; Escape with nothing focused closes the
sheet. With no portfolios the card holds the empty picture. The footer has New Portfolio\u2026 and
Done. The card, pill, status dot and problem list the import sheets use live in
`ui::kit::sheet_parts`. The ticker rows and the band above them are `ui::kit::matching`, shared with
the [TradingView import](tradingview-import.md).

## Empty states

`portfolio_empty` draws them with the `Art` helpers the Pine Studio's Logs, Problems and Profile
introductions use: a disc and a card, with a badge for the page.

- **A page with no transactions** (`portfolio_empty::page`): one picture per section, three steps,
  an example row with made-up figures, and the Add Transaction and Import buttons. The portfolio
  with no portfolios yet has its own.
  With no portfolios at all the page also drops the header (picker, currency, privacy, Import or
  Export; `shows_header`) and the section bar: Create Portfolio is the only control. A ledger whose
  portfolios are all archived keeps the header, since its picker leads back to them.
- **A panel waiting for data** (`portfolio_empty::compact`): Allocation, Portfolio Value history,
  Top Holdings, the Statistics P&L and Win Rate panels, and the Holdings and Transactions tables with no rows.
  A search or filter that matches nothing keeps its glyph and message.

## Not verified

- Only looked at through the hand-run galleries and the pure tests; not in a real window at
  full-screen sizes, on a second monitor, or at other scale factors.
- The 2 s interval is a judgement, not a measurement.
