# Symbol picker

`src/ui/chart/symbol_picker/` is the one modal for choosing what goes on a chart: a market, a
prediction market, a CoinMarketCap index or a view of the user's portfolios. It opens from

- the symbol button at the left of the toolbar and ⌘K / Ctrl+K (`shortcut::SYMBOL_SEARCH`, handled in
  `workspace/input.rs`): **Chart** mode, a pick replaces the focused chart's market;
- **typing on a chart** (below): **Chart** mode, with what was typed in the box;
- the new-tab page's search launcher: **Add** mode, a pick adds a chart
  (`ChartWorkspace::open_add_picker`); the toolbar has no Add Chart button, ⇧Return and the row's plus
  add from Chart mode;
- the toolbar's Compare button: **Compare** mode (below);
- a watchlist's plus: **Watchlist** mode (below);
- Pine Studio's market button and a script alert's market field: **Script** mode
  (`symbol_picker::script`), a pick is the market a script runs on. Both take whatever a chart takes
  a script on (`DataSource::takes_indicators`), formulas included. Neither keeps a list of its own.
  The highlighted market is priced as on a workspace (`SymbolPicker::highlighted_quote`); having no
  workspace, these pickers find the feed `install_quotes` left on the egui context.

The workspace side (`src/workspace/chart/symbol_picker.rs`) opens it, keeps the highlighted market
priced, feeds it the watchlists and portfolios while their tabs show, and applies a pick. The
shared pieces it and the portfolio's asset picker are made of (recents, suggestions, artwork, result
rows, search box, header art) live in `src/ui/chart/picker_kit/`.

## What it does

What a row can be used for in the open mode is decided once (`offer.rs`, `Offer`): what Return does,
whether it does anything, and what else is offered (add as a chart, compare). The footer's key hints,
the preview's button and menu, the row's right-click menu, the keys and the row clicks all read it, so
a new mode or action is added there. The footer therefore hints ⇧↵ and ⌥↵ exactly when the button's
menu offers them: not for a market already on the chart, nor for an add that Return already does.

- **Opens searching for the market on the focused chart** (`Chart::picker_query`): the exchange's own
  name for Binance, Coinbase, OKX, Kraken, Bybit, Bitget, KuCoin, BingX, Gate.io, MEXC, Bitvavo, Bitstamp, Bitpanda, Twelve Data, Robinhood, Hyperliquid (the pair's label for a numbered one such as `@107`), Alpaca and CoinGecko, the base token for a DEX pair, nothing for a
  prediction market or a CoinMarketCap gauge. The text is selected, so typing replaces it. Add,
  Compare and Watchlist modes open empty.
- **Typing on a chart opens it** (`ui/workspace/chart_typing.rs`, `open_on_typing`), as on
  TradingView: any character typed while nothing takes the keyboard (the conditions of the
  [interval box](workspace-toolbar.md)) lands in the box, caret after it (`open_typed`), so the next
  key goes on. Armed drawing tools do not stop it, and Esc then closes only the search. Not taken:
  `1`–`9` and `,` (the interval box), a space, `/` and `.` (TradingView keeps them for other things),
  anything held with Cmd, Ctrl or Alt, and Shift+T while the pointer is on a price (the order key).
  Unlike TradingView the box keeps the case as typed (it also takes token addresses and prediction
  questions) and opens on the All tab, not the last one used.
- **The search box keeps the keyboard.** Tab switches tabs without moving the focus off it
  (`large_search_box`). egui takes the keyboard away on a click anywhere else, so the box, the
  picker's only field, takes it back with what was selected in it, except while a menu is open
  (`layout`).
- **Return replaces** the focused chart's market (`replace_focused_market`, which is
  `replace_chart_market`: the chart keeps its settings, indicators and place in the grid, shows the drawings of the new market (each market has its own set), and
  its candles reload). The replacement is one undo step (`Snapshot::Market`, with the indicators when a
  prediction market or gauge, which take none, removes them); undo reloads the old market's candles. A
  watchlist click on the focused chart replaces the same way; Tab Linking's follow does not, as it is
  not this tab's own edit. **⇧Return or the row's plus adds** a chart instead. **Right-clicking a row** opens
  a menu with `Replace <the chart's market>` (only in Chart mode with a chart focused) and
  `Add to this tab`, with the keys that do the same (`list.rs`, `context_menu`); the row becomes the
  highlighted one. With no market chart focused, or in Add mode, Return adds one. The footer names
  what Return will do ("Replace ETHUSDT", "Add chart", "Add card", "Add to Favorites").
- **Compare** ([chart overlays](chart-overlays.md)): **⌥Return**, the compare button left of a highlighted
  row's plus, or the row menu's `Compare with <the chart's market>` draws the market over the focused
  chart (`Output::Overlay`) and closes. The toolbar's Compare button opens the picker in `PickMode::Compare`
  (`open_compare`): nothing is searched for at first, Return compares and the picker **stays open** so
  several markets can be added in a row, ⇧Return still adds a chart and closes, and the check mark means
  "already on the chart or compared" (`Env::overlaid`); picking one of those does nothing. The footer reads
  "Compare with ETHUSDT". A chart that takes no overlay (`Env::can_overlay` false) is never offered it.
  Only crypto and stock markets can be drawn over a chart: Compare offers only the All, Stocks, ETFs, Crypto
  and Watchlists tabs (`Scope::tabs`), and ⌥Return on a prediction market or an index adds it as in
  Chart mode.
- **Watchlist mode** (`open_for_watchlist(name)`): a pick follows the market in that list
  (`Output::Watchlist`, `WatchlistCard`) and the picker **stays open** so several can be added in a
  row; the footer says what was added. It records no recents, offers no Replace or Compare, has no
  Watchlists tab, and the workspace keeps the target list (`WatchlistPane::picker_target`) only while the picker
  is open.
  - **The list's own markets** come in each frame as `Env::in_list` (the target list's instruments,
    portfolio cards by `instrument_id`), the way `Env::on_tab` carries a chart tab's. A row already in
    the list shows the check instead of the plus, the footer's Return hint reads "Already in {list}",
    and Return, ⇧Return or a click on it adds nothing and acknowledges nothing (`commit` refuses it, so
    "Added X" is never said for a duplicate; the store's `add_to_list` still answers `Ok(false)` for any
    other caller).
  - **The footer names the market** Return adds, resolved from the highlighted row: "Add Binance ·
    BTCUSDT to Favorites" (the venue as `lookup::short_name` says it, so "Alpaca (IEX)" is "Alpaca",
    then the row's name; an event's title for a prediction market).
  - **Names in the Return hint are cut to the room** (`footer::ReturnHint`): the market replaced, compared
    with or added and the watchlist's name all go through one cut, by width, so a name of any length and
    script leaves the footer inside the dialog. A name gives up room (`footer::name_widths`) before another hint
    is dropped (`kit::hints::Hint::shortening`): the narrowest cut is as wide as an ordinary ticker,
    so at the dialog's full width the longest name leaves the same hints as "BTCUSDT" does. "Added
    {market}" at the right cuts its name the same way.
- **Tabs** All, Stocks, ETFs, Indices, Crypto, Forex, Futures, Options, Predictions, Dashboards, Watchlists (Tab cycles the tabs of the mode)
  and a filter pull-down at their right: the exchange ("All venues"), the prediction provider, or on
  Dashboards the portfolio ("All Portfolios"), or in an option chain the expiry date. With venues of several categories the venue list is headed
  "Crypto exchanges", "DEX & aggregators", "Stocks & forex" and "Synthetic indices" (Deriv alone, on All and Indices; `search::venue_group`). All is every
  spot and index market together; prediction markets and CoinMarketCap's gauges never appear in All
  or Watchlists. The few futures of Yahoo and Vietcap have their own tab, and Yahoo's currency pairs are under Forex.
  - **ETFs** lists the funds of Alpaca, Yahoo and Interactive Brokers (`SearchResult::etf`; [Market data](agent-guides/market-data.md)
    says where the flag comes from) and Stocks the rest: `Scope::shows` splits them, All keeps
    both (Options lists only US listings, `is_us_stock`), the venue pull-down offers Alpaca, Yahoo and Interactive Brokers (biquote has no ETFs), and the Venue column says
    "ETF". With the box empty the tab lists the recent funds, else the well-known ones
    (`well_known::STOCKS` marked `etf` and `ETFS`).
  - **Indices** lists stock market indices (`DataSource::is_index`): Yahoo's (`^GSPC`, found as
    `SPX` too; see [Market data](agent-guides/market-data.md)) and Oanda's and Tiingo's CFDs on
    them. They say "Index" and are in All too; Yahoo's are not under Stocks, and the CFDs stay
    under Forex. With the box empty the tab lists all of Yahoo's, not the recent picks, and under a
    second heading "Crypto market cap" the eight of `CRYPTOCAP` (below), then Vietcap's headline
    indices and, under "Synthetic indices", all of Deriv's (`search::synthetic_indices`). The **Crypto** tab lists them when
    something typed finds them, but its empty box stays on recents or popular markets: it has no
    headed list of its own.
  - **Crypto market caps** (`DataSource::CryptoCap`, `TOTAL`, `TOTAL2`, `TOTAL3`, `BTC.D`, `ETH.D`,
    `USDT.D`, `OTHERS`, `OTHERS.D`; see [Market data](agent-guides/market-data.md#crypto-market-caps)) are a venue of the
    picker, found in All, Crypto and Indices (`Scope::includes`; not Stocks or Forex) and listed in the venue
    pull-down, as `CRYPTOCAP`, under "DEX & aggregators". Its venue answers from the fixed table
    (`market::crypto_cap::matching`: the start of a ticker or of the name, or from three letters the start of
    a later word of it, never the inside of a word: `eth` is Ether's, not Tether's; `btc` also finds `BTC.D`,
    `TOTAL2` and `TOTAL3`, whose names say "Excluding BTC") and asks nobody. A hit is
    `TOTAL — Crypto Total Market Cap`, its id `TOTAL`. Typing a ticker (`TOTAL`, `BTCD`) puts the index
    first of its tier, before the markets that carry the name (`rank::is_index_ticker`), as a stock
    named by its ticker leads; `CRYPTOCAP:TOTAL` is the prefix form, read like any served prefix.
    A venue's catalog of indices (these six, Yahoo's stock indices) is searched by one rule
    (`search_text::finds_entry`): the start of a ticker or alias, of the name or of a later word of the
    name (from three letters), never the inside of a word, so `eth` is Ether's and not Tether's and
    `one` is not the Dow Jones. An exact ticker or alias is the market itself (tier 0, and leads its tier
    as a stock named by its ticker does); any other match keeps the tier its own text earns, so typing a
    coin (`btc`, `eth`, `bt`) lists the coin's exchange pairs first, then the dominance of that coin,
    then the indices that only name it ("Excluding BTC"). What a catalog entry found does is move the
    markets of anyone's (`rank::is_long_tail`: DEXScreener pools, CoinGecko coins, and the markets of a
    HIP-3 dex someone deployed on Hyperliquid, `para:TOTAL2`; Hyperliquid's own perpetuals and spot pairs
    are an exchange's) behind every other hit (`Key::behind_a_catalog_index`), whichever tier and provider
    order: a pool `DOMINANCE/USDC` or a coin called `tether` does not stand before `BTC.D` or `USDT.D`, and
    `TOTAL` lists TOTAL, TOTAL2 and TOTAL3 before `para:TOTAL2`. A query that finds no catalog entry leaves
    them in their tier. A DEX pool is no exchange's spot pair of
    a coin (`coin_has_a_pair`), so it cannot put a coin's ticker before an index's or a share's.
    `Scope::includes` says which venues a tab asks, `Scope::shows` which of their hits it lists.
  - **Forex** lists Oanda's and Tiingo's currency pairs, metals and index CFDs and Yahoo's own list of
    currency pairs (`EURUSD=X`), from `market::contract` (found by `EURUSD` too). Yahoo's rows say
    "Forex". With the box empty, and nothing recent, the tab lists Yahoo's pairs
    (`search::contracts`).
  - **Futures** lists the futures of the fixed list, `market::contract`. Yahoo's (metals and energy such as `GC=F` gold and `CL=F` WTI,
    the equity indices `ES=F`, `NQ=F`, `YM=F`, `RTY=F`, and the grains `ZC=F` corn, `ZW=F`, `KE=F`,
    `ZS=F`, `ZM=F`, `ZL=F`; found by `GOLD`, `BRENT`, `CORN` too), then Vietcap's index futures
    (`VN30F1M`, `F2M`, `F1Q`, `F2Q` and the VN100's four), and nothing else: the venue pull-down
    offers only Yahoo and Vietcap, and Oanda's and Tiingo's metal and oil CFDs stay under Forex.
    Rows say "Futures". With the box empty, and nothing recent, all of them are listed. No row of
    either tab is under Stocks.
  - **Watchlists** lists the markets of the user's watchlists, one captioned group per list in the
    list's own order (`watchlists.rs`); nothing is searched, the box filters by ticker, asset or
    company, and the venue filter applies. Lists holding only prediction markets, indices or portfolio
    cards are left out. The workspace hands the lists over each frame while the tab shows
    (`wants_watchlists`).
  - **Predictions** (`predictions/`) searches Polymarket and Kalshi (both, or the one the filter
    names) and groups the answers by event. An event with several choices is a header row (artwork,
    title, "N choices · the likeliest", chevron, checkbox) over its choices (checkbox, label, chance);
    a lone choice is a row like any market, indented to line up with the events' artwork, with its
    chance left of the provider. Choices under an event carry no artwork of their own. Several
    events start folded, one alone starts open. Return, or a click, on a header folds it; on a choice
    it uses that choice. **Ticking** choices (the checkbox, or the header's for all of them) charts
    them together as the lines of one chart: Return on a choice of that event, or the footer's
    `Chart N choices` button (shown from the first tick; "Add N choices" in Watchlist mode), takes every tick (`event.series`, the first in the event's order leads
    the chart). Ticks live in one event only, and are dropped on another tab. The empty box lists the
    topic chips (`PREDICTION_TOPICS`, on at most two lines that scroll sideways) and "Trending on Polymarket" (`predictions/trending.rs`, 10 minutes
    fresh, a failure retried after 30 seconds and shown as nothing); Kalshi cannot rank its markets,
    so with it chosen only the topics show. Predictions are never kept as recents.
  - **Dashboards** (`dashboards.rs`) is a list, not a search: "Crypto sentiment" (the four CoinMarketCap
    gauges, `degenview_market_core::market::cmc::CHART_TYPES`) and "Portfolio" (the four card kinds, `CardKind::ALL`, for the portfolio
    the pull-down chooses). The box filters titles and descriptions. An index replaces or adds a chart
    like a market; a card only ever adds (`Output::AddCard`, a card cannot take a chart's place), and
    a check marks a card or index already on the tab (`Env::cards_on_tab`). Without a portfolio the
    cards are not offered and a note says where they come from (`wants_portfolios` feeds the list
    while the tab shows). Nothing here has a price to fetch.
  - **Options** (`options/`) charts one option contract of a US stock or ETF, from Yahoo Finance,
    Alpaca or Interactive Brokers. It takes two steps. First the stock: the box searches both sources' shares and funds
    (Alpaca's need its keys), the pull-down narrows to one, and the row chosen says who lists the
    chain. Empty, it lists contracts picked lately and the well-known stocks, Yahoo's unless Alpaca
    is chosen. Return or a click on a stock opens its
    **chain** and picks nothing (`Item::Underlying`, `Primary::OpenChain`). The chain is laid out as
    TradingView's: one row per strike (`Item::Strike`, `StrikeRow`), the **call at the left of the
    strike and the put at the right**, each its own contract. The bar (`options/rows.rs`) has the
    back button, the ticker, its price and who lists the chain; under it **Calls** and **Puts**
    head their halves and the columns are captioned. A side shows, outermost first, Delta,
    Breakeven, IV, Last, Bid, Ask, Distance (the strike's gap to the share), Volume
    (with volume over open interest under it) and Open int. (with a bar as long as its share of
    the date's largest, green for calls and red for puts); the put side mirrors the call side with
    Open int. next to the strike (the bid still comes before the ask, `Geometry::put_order`). Which of them fit is `Geometry`'s choice by need (Bid, Ask,
    Open int., Volume, Delta, IV, Breakeven, Distance, Last; a narrow list drops from
    the end, never the prices) and the rest of the room is shared out in proportion. The sheet is
    wider than on the other tabs (`OPTIONS_WIDTH`) only while a chain is open, and eases between the
    two widths (`SymbolPicker::sheet_width`; it starts at the right one when the picker opens). The
    preview of a contract is lower on chart and higher on figures. The bar says when the date on
    screen ends ("Expires in 5 days", counted in New York days to the 16:00 close;
    `option_price::days_to_expiry`). **Delta, Breakeven and the preview's Theo price are
    worked out here**, since neither source sends greeks (`degenview_market_core::market::option_price`): the
    Black–Scholes price and delta from the contract's implied volatility (solved from the middle of its bid and ask with this same model, `option_price::implied_volatility`; the source's own figure only when there is no usable bid and ask: none, crossed, or below what the contract is worth without volatility; the IV column and the preview show the same figure), the share's price
    and the time to 16:00 New York on its expiry day (counted from now while the session is open, else from the last close, as TradingView does: measured on a Sunday, its figures matched this model to a cent with its own IV and three days to run), at one fixed rate (`RISK_FREE_RATE`, 4%, an
    assumption; no source names one) and no dividends, European exercise; Breakeven is the strike
    moved by the theoretical price. They are blank for a contract with neither a usable bid and ask nor a
    quoted volatility, or no time left, and they will not equal TradingView's, which uses its own
    rate and clock. A half in the money sits on a faint
    wash, the strikes stand in a plate at the middle, and the share's price is a line across the
    table, with its figure in a plate, over the first strike at or above it (under the last strike
    for a price above all of them; `PriceLine`). A strike with only one side leaves the other half
    empty. The highlight is the cursor's half of its row and starts at the strike nearest the
    share's price. The pull-down at the right of the tabs is the **expiry date**. The box narrows
    strikes by number; a letter leaves the chain and searches for another stock. Esc leads back
    before it closes the picker, and with an empty box so does Backspace; ← → move the cursor
    between the calls and the puts (`Options::set_right`), and the pointer, a click and the context
    menu act on the half they are over. The half's contract is used like any market (replace, add,
    watchlist; the plus at the outer edge of its side adds it and a check says it is on the tab;
    compare is in the menu, ⌥↵ and the preview, there is no button for it in the chain). The picker opened on a chart of a
    contract starts in that contract's chain, at its strike, on its side. A chain is fetched once per date for as
    long as the picker is open; its figures do not tick.
    The tab is the only way to browse; a whole
    contract symbol (`AAPL261218C00200000`) typed on All also finds it.
- **Typed `VENUE:SYMBOL`** (`lookup.rs`, in every mode): `BINANCE:BTCUSDT`, `nasdaq: aapl`. The prefix
  is read by `degenview_market_core::market::venue`, the same parser the watchlist import uses (a provider's
  watchlist slug, `TSX`, `TSXV`, `TADAWUL`, `BVC` or `NSE` (Yahoo Finance's `.TO`, `.V`, `.SR`, `.CL` and `.NS`), or a US exchange, which is
  Alpaca's with keys saved and else Yahoo Finance's,
  `api_keys::stock_source`), in any case and with spaces. The symbol is the
  query and the prefix's provider the venue filter, over whatever the pull-down says (the pull-down
  then shows that venue). `BINANCE:` alone lists the venue's recent or popular markets. The Watchlists
  and Predictions tabs read only a prefix they know (a prediction title can hold a colon), Dashboards
  none. A prefix the open tab has no markets of (`BINANCE:` on Stocks) says so.
  - **Never silent.** A prefix no provider serves (`POLONIEX:BTCUSDT`, BITFINEX, HKEX, SSE, futures venues,
    CoinMarketCap's `CMC`) is a word of 2-12 letters or digits followed by a colon and a symbol: the
    symbol is searched on every venue of the tab (a venue picked in the pull-down does not narrow it,
    as the prefix overrides it) and listed under "POLONIEX isn't supported · matches from
    other venues", and with no match the card reads "POLONIEX isn't supported. Searched: Binance,
    Coinbase, OKX, …". A plain miss reads "Nothing matches “zzz”. Searched: …". Both name the
    venues that answered the search (`Listing::answered`), not one without its key or whose program
    is not running. Where none answered (`OANDA:zzz` without a key), the card says that the venue
    could not be searched. Return on no result does nothing.
  - **A builder's dex is not a venue.** Hyperliquid writes the markets of a third party's dex
    `dex:TICKER` (`io:AAPL`, `xyz:SP500`), and which dexes exist is not known to the parser, so for
    an unknown prefix Hyperliquid is asked for the whole text (`Lookup::query_for`). When it lists
    a market of that dex, the list holds those alone and says nothing about the prefix;
    `HYPERLIQUID:io:AAPL` works as any served prefix does.
    Two sources are never merged into one row.
- **Rows** sit on shared columns (`columns.rs`, computed once per list): artwork, the market as its
  exchange names it over its pair (`BTC / USDT`), **Description**, **Venue** (logo, exchange, kind) and
  the marks: a check when the market is already on a chart of the tab, a plus on the highlighted row.
  Room for the compare button is kept whenever the chart takes overlays, so nothing shifts under the
  pointer. Hairlines separate rows, except against the highlighted box and captions. Captions
  ("Symbol", "Description", "Venue") stay above the scrolling list on All, Stocks, Crypto, Forex and
  Watchlists. A list too narrow for 110 pt of description drops that column and says the description
  under the symbol instead. Prediction, index and portfolio rows run their titles across Symbol and
  Description and share the Venue column.
- **Detail panel** (300 to 344 pt; hidden when the *sheet* is narrower than 760 pt): small artwork,
  ticker and what it trades, price and change from the quote feed (the percent at two decimals, with
  the amount beside it, trimmed of trailing zeros, only while both fit), one line with the exchange
  and, to its right, "Open 24/7" for crypto or the stock's market state (a long exchange name is cut
  before that is), the **last day's chart** (below), "Also trades as" (the other dollar markets of
  the asset on Binance, Coinbase, OKX, Kraken, Bybit, Bitget, KuCoin, BingX, Gate.io, MEXC, Bitvavo, Bitstamp, Bitpanda, Robinhood and Hyperliquid,
  `SymbolSearch::related`; clicking one uses it. Of Hyperliquid only the main dex's perpetuals are
  listed: anyone may list a spot pair or a builder dex there under any ticker, so those markets
  show no such list and appear under no other) and a **button** doing what Return does ("Replace chart", "Add chart",
  "Compare", "Add to watchlist", "Add card"), with a chevron for the other actions. It is greyed
  when Compare or a watchlist already has the market, and an event header has none.
  `detail/layout.rs` places every part (the renderer only draws into its rects): other markets are
  dropped first, and under 360 pt the padding tightens. A prediction market shows the event's artwork
  and title, its chance, the provider, its chance's last day when there is room, and what the
  provider says about the event (`EventStats`); an index or a card says what it charts.
- **The chart** (`detail/chart.rs`) is the last 24 hours in 15-minute closes (a stock's last session),
  starting at the span's opening price, so a session of one candle already draws, ending at the
  quoted price and coloured as the change is. It is fetched through
  `service::discovery::trend::TrendLoader::last_day` only once the highlight has rested 200 ms, and a
  queued fetch for a market scrolled past is dropped, so arrowing asks the providers for nothing.
  "No chart for this market" when the provider has none; failures are asked again when the picker is
  next opened. There is deliberately no range picker.
- **Empty box**: recent picks (shared with the new-tab page and the portfolio asset picker), else
  popular markets (`degenview_market_core::market::well_known`, the one list the new tab's starter tiles use too).
- **Tab bar width** (`fit_tabs`): the tabs, drawn as pills in one well, and the pull-down do not fit
  at the narrowest width with roomy padding, so the row gives up room in order: tab padding 28 → 20, the pull-down to
  its icon, tab padding 12, then 8. The tab titles are measured, not guessed. The narrowest picker a
  chart window gives (912 wide) must hold all ten, Russian included.

## Names

A market is named as its exchange names it everywhere: `DataSource::display_symbol` (the venue's
`SymbolGrammar::display`, in `degenview_market_core::market::grammar`) upper-cases and nothing else. There is no `BTC/USDT` rewriting any more. A pair's parts are never guessed from the
name: `SearchResult::base` and `quote` carry what the provider listed (Binance `baseAsset`,
Coinbase `base_currency`, DEXScreener token symbols), and `DataSource::base_asset` reads the asset
out of any spelling for artwork, alerts and paper tickets. Portfolios keep their stored
`BASE/QUOTE` label (`SearchResult::pair_label`). DEXScreener's `PEPE/WETH` is the DEX's own name and
stays.

## Asset names

The Description column and the line under the preview's ticker come from
`service::discovery::names::Directory` through `describe.rs`. They are market data and never translated.

| Provider | Name from | Otherwise |
|---|---|---|
| Gate.io | `base_name`, `quote_name` | coin ranking, currency table |
| MEXC | `fullName` | same |
| Bitvavo | `/assets` `name` | same |
| Bitstamp | `/markets/` `description` (`Bitcoin / Euro`) | same |
| KuCoin | `/v3/currencies` `fullName` | same |
| Hyperliquid | built-in names for the S&P 500, Nasdaq 100 and gold perpetuals (`xyz:GOLD`, `PAXG`) | coin ranking, currency table; nothing for any other market of a third party's dex |
| Binance, Coinbase, OKX, Bybit, Bitget, BingX, Kraken | none in the lists used | coin ranking, Gate.io/MEXC/Bitvavo names, currency table |
| CoinGecko | `/search` `name` | coin ranking by id, the title-cased id |
| DEXScreener | `baseToken.name`, `quoteToken.name` | nothing: a ticker would name another token |
| Alpaca | the company, without "Common Stock" and the like (cut once, in the catalog's hit label) | the well-known companies (`degenview_market_core::market::well_known`) |
| Oanda | `displayName`, when it says more than the id | currency table only |
| Twelve Data | the listing's own name (`/stocks`, `/etfs`, `/cryptocurrencies`, `/commodities`; a forex pair from its `currency_base` and `currency_quote`) | the shared tables |
| biquote | the description in `/symbols` (`Gold / US Dollar` names both sides) | currency table only |
| MetaTrader 5 | the broker's description of the symbol (not for pairs); asked only while it is turned on | the name itself |
| Tiingo | its built-in list's name for a metal, index or oil CFD (`tiingo::catalog`) | currency table only |
| Polymarket, Kalshi | the event's title | |

A watchlist row keeps its own name (`WatchlistInstrument::from_market`): a stock's is the company the
same way, and a stock added without one (from a chart, an import) takes the well-known company's name,
else stays the ticker. `Watchlist::repair`, run when lists load, renames rows saved before this.

The coin ranking is the top 250 by market cap (`service::discovery::coin_index`, shared with the icon
resolver, asked of CoinGecko's `CoinDirectory` once a day); the biggest coin owns a ticker. A long-tail ticker that means different coins on two
exchanges can borrow the wrong name. The ranking and the Gate.io/MEXC/Bitvavo lists load in the background
when the picker first opens; until then, and if they fail, those descriptions are blank. Recents
store the pair and the provider's names. Searching "bitcoin" does not find exchange pairs by name.

## Ranking

`service/discovery/rank.rs` is the one rule, used for each provider's hits (`settle`: a venue leaves
its matches unordered and says what it looked for and how many to keep) and across all of them (`merge_ranked`). A query is normalised to letters and digits, so `btc/usd`, `BTC-USD` and `BTC USD`
are one query, and Binance, Coinbase, OKX, Kraken, Bybit, Bitget, KuCoin, BingX, Gate.io, MEXC, Bitvavo, Bitstamp, Bitpanda and Robinhood match it against their own lists the same way
(`BTC-USDT` finds Binance's `BTCUSDT`, Coinbase's `BTC-USDT` and OKX's `BTC-USDT`; Kraken's legacy `XBT`
is read as `BTC`, so `xbtusd` finds its `BTC/USD` and ranks it as `btcusd` does, `XNO` as its `NANO` and `LUNC` as its `LUNA`). Tiers:

0. the exact market, or the asset in a dollar quote (USD, USDT, USDC, USDS, FDUSD, BUSD, TUSD, USDP,
   DAI) on every exchange, or in the exchange's own main quote (EUR on Bitvavo, so its `BTC-EUR`
   leads its `BTC-USDC`);
1. the query is the asset plus the start of a dollar quote (`BTCUSD` finds `BTCUSDT`);
2. the asset in another quote (`BTCTRY`, `BTC-EUR`);
3. assets and companies that begin with the query;
4. anything that contains it;
5. the rest.

A prediction market has no pair to rank: the Predictions tab keeps each provider's own order,
Polymarket first. Inside a tier: provider order (Binance, Coinbase, OKX, Kraken, Bybit, Bitget, KuCoin, BingX, Gate.io, MEXC, Bitvavo, Bitstamp, Bitpanda, Robinhood, Hyperliquid, CRYPTOCAP, DEXScreener, CoinGecko, Alpaca, Yahoo Finance, Interactive Brokers, Vietcap, Moscow Exchange, Tiingo, Oanda, Twelve Data, biquote, Deriv), then quote (the
exchange's main quote first: EUR on Bitvavo and Bitpanda, USDT on Binance, OKX, Bybit, Bitget, KuCoin, BingX, Gate.io and MEXC, USD on Coinbase, Kraken, Bitstamp and Robinhood, USDC on Hyperliquid, whose perpetuals name no quote and count as that; then USD, USDT, USDC...), then
a pair before its perpetual (Binance, Bybit and Bitget list `BTCUSDT`, then `BTCUSDT.P`, labelled "Perpetual"), then
the provider's own order. A coin or a share has no quote and counts as dollars. Each provider still
keeps its first 20 (`catalog::search::HITS`; `WIDE_HITS`, 30, for Alpaca and Tiingo; 50 for Oanda,
`WIDE_HITS` and one for each of its `QUOTED_MARKETS`; Binance 20 of each of its two markets) after
ranking, so the dollar markets are never cut off by the odd quotes.

## Search

`SymbolSearch` asks each provider of the scope after a 220 ms pause through
`work_queue::start_search`: CoinGecko and GeckoTerminal searches take their provider's lane and wait
for its rate-limit slot instead of running beside its candle requests; the rest run on search workers
of their own, so a busy chart never delays the list. It keeps every
answer under `(query, provider)` so switching tabs or venues re-reads instead of re-asking, and
reports a failing provider without hiding the others. Stocks need an Alpaca key: a missing key
(`ErrorKind::MissingKey`) shows a card pinned to the bottom of the list with an Open Settings
button (`Output::OpenAlpacaSettings`); any other Alpaca failure shows its message without the button.
On a broad search, where stocks still come from Yahoo Finance, the card only advertises Alpaca and has
a close button: the choice is kept (`symbolPicker.alpacaOfferDismissed`, this machine only). The
card still shows, without the close button, where Alpaca is what was asked for, since it explains the
empty list, and after a pick was refused for want of a key.
Forex has two venues, Tiingo and Oanda: a venue's key card shows where it is the venue chosen, or
where every venue of the tab failed for a missing key, naming the first (Tiingo's, whose free plan
serves every country; `notice::nothing_searched`). While one of them answers, the other's missing
key is no card.
The key is checked only when a stock is picked, never per frame. `Backend` lets tests replace the
providers.

## Formulas

Text that is a formula (`BTCUSDT/ETHUSDT`; [Formula symbols](formula-symbols.md)) asks no provider:
the list holds the one market it names, or says why it cannot be read ("Not a formula yet"). Read on
the tabs that list markets, not on Watchlists, Options, Predictions or Dashboards.

## Verified and not

Unit tests cover the names and their fallbacks, the columns and the preview's layout, the ranking, the search state, the keyboard (arrows, Return, ⇧Return, Tab, Esc),
scopes, modes and venues, the prediction grouping and ticking, the dashboards lists and filters,
recents and popular markets, the tab bar's fitting, the workspace replace/add/prefill behaviour
(including a prediction market keeping its title, artwork and lines) and layout at several widths.
The footer's key hints are `kit::hints::spaced_hint_row` and the field `kit::search_box`, shared with the
[timeframe picker](workspace-toolbar.md#timeframe-picker).

`gallery_of_the_symbol_picker` (ignored, set `DEGENVIEW_GALLERY_DIR`) writes pictures of every tab and
mode in both appearances. Not checked: Linux and Windows windows; real Polymarket, Kalshi and
CoinMarketCap answers in a running window; the "Open 24/7" line is a fact about crypto markets, not a
feed.
