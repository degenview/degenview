# Market data guidance

## Adding a provider

1. Add `DataSource` metadata in `degenview_market_core` (display name, watchlist slug,
   prediction flag, volume and line/candle mode). A new `DataSource` is saved data (charts,
   watchlists, alerts and synced layouts name it, `snake_case`): a build that does not know it
   cannot read them back, so it is released as a release candidate first
   ([Releases and updates](releases-updates.md)).
2. Keep venue code in `crates/market/src/<venue>/`. `mod.rs` holds the venue, its `Venue` impl and
   static `VenueInfo` (id, `Caching`, optional pace). Split implemented capabilities into files such
   as `klines`, `catalog`, `search` (remote search), `quotes`, `candle_stream`, `quote_stream`,
   `depth`, `liquidations`, `taker_flow` and `wire` for shared response shapes.
   - Implement candles (`CandleSource` or `NewestCandles`) and `SymbolSearch`. Implement optional
     `QuoteSource`, `PoolChains`, `CandleStream`, `QuoteStream`, `Trending`, `NamedAssets`,
     `PriceSteps` (every exchange that publishes a step: [Price steps](#price-steps)),
     `CoinDirectory` (CoinGecko rank and artwork), and `ExchangeVenue` (depth, liquidations and
     taker flow) where supported. Unsupported accessors return `None`. Capability types live in
     `degenview_market::venue`.
   - Build the venue with `new(&MarketContext)` and keep its state (catalogs, response caches) and
     needed `Http`, `Clock`, `Credentials` and `CacheStore` ports as fields. Use port types
     (`http::Error`, `http::Retry`, `cache::Cached`). The crates exclude app and infrastructure
     dependencies, and `layout_tests.rs` bans `std::fs`, `std::net`, `std::process` and
     `SystemTime`. See [The market crates](../architecture.md#the-market-crates).
   - Use `Request::get(url)` with any needed `headers`, `retry`, `max_body_bytes`, `paced` and
     `statuses` settings, then `http.fetch(venue, &request)`. A single pace constant feeds
     `INFO.pace` (worker lane) and each paced request (limiter). Requests without it are unpaced.
     A pace either spaces every request (`Pace::spaces_requests`: one worker, charts and failed
     fetches asked less often) or is a budget a minute (`Pace::Alpaca`, `Pace::Binance`: requests go
     at once while there is room, a lane of several workers, the usual refresh cadence). Only that
     lane's workers wait for a budget (`work_queue::may_wait_for_budget`); elsewhere (a watchlist
     round, a script) a request is counted and goes. A venue that asks from threads of its own runs
     `Http::inherit` on each, so they may wait if the asker may.
     Binance's budgets are of request weight, one for spot and one for futures, each with its own
     lane: every request says what Binance charges for it. Each answer says what Binance has counted
     for the address (`x-mbx-used-weight-1m`), and what is missing here, another program's
     requests or a weight that has changed, is added to the tally (`RateLimiter::spent`). After an
     HTTP 418 or 429 nothing is sent to that host for as long as its `Retry-After` asks
     (`rate_limit::HostPause`), and the transport's own retry takes a turn like any attempt
     (`net::http::Turn`). Pine alerts and chart scripts run on background workers. Their
     `request.security` calls use the shared Pine series cache.
   - For sockets, supply `venue::socket::Session` (URL, subscriptions and `Keepalive`) and parse
     `Frame`s. App feeds open sockets via `service::net::ws::run` (proxy and reconnect). Each venue
     capability attempts once. A prerequisite lookup that fails (e.g. Bybit's liquidation
     market list) returns `None`; the feed owns `Worker::retry` and shutdown.
   - Declare native intervals and use `DataSource::plan` for all candles. For fixed-size backward
     pages implement `KlineEndpoint` with `Paging`, a page reader (`before: None` for newest,
     `Some(ms)` for older opens), and any history `reach`. `kline_endpoint::candles` owns spans
     (`Latest`, `Between`, older history starting at 0), caps, paging and folding. A range may start
     before 1970 (an index's chart does), so an endpoint sent the start clamps it to what its API
     takes. Set
     `Paging::history_start` from what the endpoint does, measured with gaps and old history: a page
     of fewer rows than asked is the start of the market's history (`ShortPage`), or says nothing
     (`EmptyPage`: Bitvavo, Bitstamp, MEXC; every request then goes through the pager). Measure
     the newest page too, across several turns of a candle: a venue that writes a row late
     answers one short there (Bitstamp, MEXC, measured 2026-12-24). Return
     `Candles::Ranged` or `Candles::Newest`; the latter reports `NoTimeRange` for range requests.
3. Classify failures with `degenview_market::error::ErrorKind` at the response boundary.
   - `http.fetch` treats 429 as `RateLimited` and uses each request's `Statuses` table for other
     codes (default `Transport`). Tables belong to request kinds. Only a request naming a market
     can classify its 400 as `UnknownSymbol` (watchlist bisection). Gate.io/MEXC separate market
     and list requests; Oanda separates market and account. Alpaca's SIP 403 may be `NotInPlan`,
     while IEX, snapshots and account use `Unauthorized`. CoinMarketCap distinguishes keyless
     `MissingKey` from keyed `Unauthorized` or `NotInPlan`; region or address bans are `Blocked`.
   - Decode venue envelopes once in `wire` (Bybit `retCode`, Kraken `error`, OKX/MEXC `code`).
     Return `RateLimited`, `UnknownSymbol`, `Refused` with any provider message, or `Malformed`.
     Readers that recognize unknown-market codes (Kraken `EQuery:`, OKX `51001`, MEXC `-1121`)
     take `error::Asked::{Markets, List}`; a list refusal backs off the source.
   - Quotes reuse the endpoint tables and readers with `Retry::Never` because the engine owns
     backoff. Return follow-up lookups (e.g. Oanda's 24h reference) in `Fetched::background`;
     `watchlist_quotes::provider::LiveProvider` schedules them on the lane. A job owns its
     deduplication guard until dropped, including if it never runs. The engine takes
     `batch_size` and `resolve_chain` from `QuoteProvider`; test with a fake or
     `LiveProvider::over` a port rig. Use `ProviderError::through` for failures from another
     service acting for the venue (GeckoTerminal for DEXScreener).
4. Register the field and lookup arm in `degenview_market::venues::Venues`. Derive stream
   listings, pool networks, trending, quote batch size, caching, worker lanes, chart pacing and
   paging from venue metadata or capabilities. Update the capability lists in
   `crates/market/src/venue/tests.rs`.
   - Test offline with `ports::fakes::Rig`, `rig.context()`, `rig.http.on` / `.fail` and
     `rig.http.sent()`. Assert requests (URLs, headers, retry policy), parsed candles and errors.
     The rig supplies a fixed clock and test credentials. Assert search hit membership, order
     policy and cut; the app's ranking belongs in `service::discovery::tests`.
   - Run `cargo test -p degenview-market` offline. Put live-only tests in the app's
     `service::wiring::live_tests` with `#[ignore]` and run
     `cargo test -p degenview --lib service::wiring::live_tests -- --ignored`.
     Currency conversion (`service::fx`) is outside the venues and owns its transport and retries.
5. Say what an id of the venue looks like in `model::watchlist::text::instrument_on`, the one
   check of the MCP tools (charts, candles, quotes, alerts, paper orders, calendar, fundamentals)
   and of text lists. It takes every id the venue's search lists (add the venue's odd shapes to
   `LISTED_SHAPES` there) and nothing that would read as more than a name in the venue's address.
6. Route picker predictions through `is_prediction_market()`. Use `SearchResult::named` for
   search names and `NamedAssets::fetch_asset_names` for names other venues lack. Set the
   fallback in `service::discovery::names::Directory`. See [Asset names](../symbol-picker.md#asset-names).
7. Add the `SourceLogo` asset in `assets/source_logos/`, its `ui::kit::source_logo::source` arm
   and attribution in [source logos](../source-logos.md).

Prediction markets: lines under Predictions, REST refresh. Kalshi ids are `"SERIES/MARKET"`; cache
its series index in memory, rank locally.

Search groups `SearchResult::event` choices as a tree. Choices selected from one event make one chart:
`EventInfo::series` holds them, the first supplies symbol and candles, `ChartCard::set_series` draws
them by position with end labels. Persisted in `PersistedChart::pm_series`/`title`; not yet in
watchlists.

## Price steps

An exchange's published tick is `DataSource::min_tick`: what `syminfo.mintick`, order price checks,
alert steps and drawing nudges count in. A venue keeps it on each market of its catalog
(`ListedMarket::price_step`, Binance on its own `Pair`) and answers `venue::price_steps::PriceSteps`.
`service::fetch_candles` publishes it into `degenview_market_core::market::price_step` before the
candles are asked for, so a chart, script or alert has it. Without one (an unlisted market, no list,
a source that publishes none) the old guesses stand: the places of the candles for scripts, 1e-8 for
orders. Hyperliquid publishes a rule that depends on the price (5 significant figures), not a step,
and is left to the guesses. Unit tests publish nothing from the network. The rules of stock
exchanges whose step grows with the price are **Price steps abroad**, below, which the arrow keys
alone read.

## Names and search

- How a venue names its markets is one file in `degenview_market_core::market::grammar` (`binance.rs`, `kraken.rs`,
  ...), which implements `SymbolGrammar` and is reached through `grammar::of(source)`, the one
  match on a venue for naming. It says the venue's `id` for a market (the one spelling:
  `InstrumentId::canonical_symbol`, the part of `InstrumentId::key()` after the slug, and what the
  venue's API takes), how it is `display`ed, its `base_asset` and `quote_asset`, which `market` an
  id is (read from the id, never from the text as typed, so `BTC.P/` and `BTCUSDT.P` are one perpetual),
  how a ticker `split_pair`s and how `pair_symbol` writes one. Text is trimmed once, where it
  becomes an `InstrumentId` (typed or read from a file), a `VenueSymbol` or the argument of
  `DataSource::display_symbol`/`base_asset`/`quote_asset`; the grammar's methods take trimmed text. `DataSource::display_symbol`, `base_asset`
  and `quote_asset`, `InstrumentId` and the TradingView import ask it; nothing else matches on a
  venue to name a market, and the service layer never derives a name of its own. The grammar is
  pure and in `model` because the identity of a saved market (keys, drawings per market, watchlist
  entries, synced layouts) is decided by it: `grammar/pinned.rs` holds, for every spelling,
  what the code before the grammar made of it (key, display, base, quote, market, short name, split
  and pair writing, the stored keys it respells) and `grammar/tests.rs` checks them; a change there is a
  change to saved data. Take new values from the old code, never from the grammar under test.
- A venue is asked about a market by a `model::VenueSymbol`, built with
  `VenueSymbol::new(source, text)` where text a person typed or a file saved becomes a request
  (`service::fetch_klines*` do it for a caller that holds text; one that asks for a span builds it for
  `service::fetch_candles`). It
  holds the grammar's `id`: what `InstrumentId::key()` files the market under after the slug and
  what the venue's API takes (Binance's carries `.P` for a perpetual), so a venue never
  canonicalises: it reads `symbol.as_str()`. A `QuoteRequest` carries one (`InstrumentId::venue_symbol`),
  and so do the symbols a `CandleStream` and the products a `QuoteStream` are opened with; what an
  answer names is matched as the venue writes it (a ticker's product id is upper-cased, an
  address compared in lower case).
- Binance, Bybit and Bitget ids join base and quote, and a bare asset is quoted in USDT. Telling the two
  apart is `grammar::joined::split_binance_pair`: every quote the exchanges list or have listed
  belongs in `BINANCE_QUOTES` (a missing one asks for a market that does not exist, and a halted
  market's history is still served), and an asset whose name ends like a quote (`PENGU`) in
  `ASSETS_READING_AS_PAIRS`; MEXC has `MEXC_QUOTES`.
- Name a market as its exchange does (`BTCUSDT`, `BTC-USD`); `DataSource::display_symbol` only
  upper-cases. Never rebuild `BTC/USDT` labels. Asset: `DataSource::base_asset` /
  `SearchResult::base_asset`; pair: `SearchResult::base`/`quote_asset()`.
- A venue does not order its hits: `search_tickers` answers `venue::search::Found { hits, order, cut }`,
  and `service::search` settles it once with `service::discovery::rank::settle`. `order` is
  `Order::Ranked { looked_for }` (the app ranks the hits by what the venue matched them against,
  which is not always what was typed: Kraken's `XBTUSD` looks for `BTCUSD`, its `XNOUSD` for `NANOUSD`) or `Order::Answered`
  (the venue's own service ranks, and its order stands); `cut` is `Cut::All`, `Cut::First(n)` or
  `Cut::OfEachMarket(n)` (Binance's spot markets and perpetuals, `n` of each). Every venue states
  its cut there, never by truncating its own hits. See [Symbol picker](../symbol-picker.md).
- A venue with no search endpoint hands over its whole list of markets and the app searches it.
  The list is a `catalog::Catalog` (a field of the venue, built with the `CacheStore` port, with
  its own disk namespace, never renamed: that would discard users' cached lists). Its item
  implements `catalog::search::ListedMarket`: the `SOURCE` every hit names, how many hits it keeps
  (`HITS`; `WIDE_HITS` where the venue keeps more), its id, the two sides and the names the venue
  gives them. `search_tickers` is one call to `catalog::search::find(query, list)` (`asset_names`:
  `catalog::search::asset_names`), where a query is normalised (`BTC-USDT`, `btc/usdt` and
  `BTCUSDT` are one, `degenview_market_core::market::search_text::normalize`), read as the venue's list spells it
  (`SymbolGrammar::listed_as`: Kraken's legacy `XBT` and `XDG` are `BTC` and `DOGE`, Nano's `XNO` is its `NANO` and Luna Classic's `LUNC` its `LUNA`) and matched; it
  returns every match with that spelling as `looked_for`, and the app ranks and cuts. `Catalog::new(listing, namespace, context)` joins
  the context's `catalog::registry::Registry` itself: Settings ▸ Storage clears every list in
  memory through it (`wiring::catalogs()`), with nothing to list and nothing to forget, and a
  catalog built from another context (a test's) is untouched. A download that panics counts as a failed attempt (the held list is served, the
  provider left alone for the back-off). A search that does not fit (Binance's two lists, Alpaca's
  company names) matches on its own and says what it looked for and keeps in the same `Found`.
- **ETFs** are a flag on the hit (`SearchResult::etf`, set by `.fund(..)`), not a kind of market: the
  symbol picker's ETFs tab lists the hits that carry it and Stocks those that do not (`Scope::shows`),
  and a stock venue's cut counts each separately (`rank::first_of_each_kind`), so a query's funds never
  crowd its shares out of the first 30. Yahoo says it itself (`quoteType` `ETF`). **Alpaca's `/v2/assets`
  does not** (SPY, QQQ and AAPL carry the same fields; "Invesco QQQ Trust, Series 1" and "SPDR Gold
  Trust" have no "ETF" in their names; measured 2026-12-09), so `alpaca/funds.rs` reads Nasdaq Trader's
  symbol directories (`nasdaqlisted.txt`, `otherlisted.txt`: keyless, one pipe-separated row a symbol with
  an `ETF` column of `Y`/`N`, found by its header name because the two files put it in different columns)
  into a second catalog (`catalog_us_funds_v1`, once a day like the asset list) and marks a hit that is
  among them: 5,864 of Alpaca's 14,472 assets. With the directories unreachable and no copy held, search
  still answers and lists the funds as shares until the next search finds them. Biquote's shares carry no
  flag, so it has no ETFs. A recent pick keeps the flag (`RecentMarket::etf`).
- `VENUE:SYMBOL` text (`BINANCE:BTCUSDT`, `NASDAQ:AAPL`) is read only by `degenview_market_core::market::venue`
  (watchlist slugs plus `US_EXCHANGES`, and `TSX`/`TSXV`/`TADAWUL`/`BVC`/`NSE`/`XETR`/`MIL`/`BME`/`VIE`/`SIX`/`TWSE`/`TPEX`/`EURONEXT`, which are Yahoo's `.TO`/`.V`/`.SR`/`.CL`/`.NS`/`.DE`/`.MI`/`.MC`/`.VI`/`.SW`/`.TW`/`.TWO` and, by the ticker, `.PA`/`.AS`/`.BR`); the watchlist import, the picker and Pine scripts all use
  it. An exchange names a listing, not a provider: each caller passes who serves US stocks
  (`api_keys::stock_source`, or `stock_source_looked_up` where it may wait: Alpaca with keys saved,
  else Yahoo Finance, whose share classes take a hyphen, `venue::us_ticker`). The TradingView import
  passes Alpaca and falls back to Yahoo itself, so it can say a key was missing. A new provider's slug is `DataSource::watchlist_slug`; do not add a second
  prefix table. Where a symbol is written as text and the venue may be left out (a script's
  `request.security("TOTAL", …)`, a script alert's key), `venue::resolve` is the one reading:
  `PREFIX:REST` is `REST` on the provider the prefix names (`None` for a prefix nothing serves, never
  guessed; a pair joined as TradingView writes it is spelled as the venue writes it,
  `venue::pair_from_tradingview`), and bare text is what `venue::bare` says, the same as inside a formula: a crypto market
  cap (`TOTAL`, `BTC.D`) is that index on `CRYPTOCAP`, a `^` index is Yahoo's, a well-known US share
  or fund (`AAPL`, `SPY`) is the stock, and any other is a Binance symbol as written. A formula is that formula's market
  ([Formula symbols](../formula-symbols.md)).

## Crypto market caps

`DataSource::CryptoCap` (slug `CRYPTOCAP`, TradingView's exchange name, which is also its display name: a name, not words;
the picker's heading for its eight is `tr!("Crypto market cap")`)
lists `TOTAL`, `TOTAL2`, `TOTAL3`, `BTC.D`, `ETH.D`, `USDT.D`, `OTHERS` and `OTHERS.D`, a fixed table in
`market-core`'s `market::crypto_cap` like Yahoo's stock indices (`CRYPTO_CAPS`: symbol, name, other
tickers, `Unit`, artwork). Their `syminfo.type` is `index`, `DataSource::is_index` is true, they take
indicators and alerts, and paper trading refuses them (`DataSource::has_tradable_price`). A cap is raw
US dollars (`TOTAL` 1.73e12, never billions: scripts and alerts read what the source says; the axis
prints the whole number), a dominance a percent with two decimals (`written_currency` is `None`).

- **Unofficial data.** The venue (`crates/market/src/crypto_cap/`) reads the website data behind
  coinmarketcap.com, `api.coinmarketcap.com/data-api/v3/global-metrics/quotes/historical?format=chart_altcoin`
  (`interval` 5m, 1h or 1d; `timeStart`/`timeEnd` in seconds, inclusive; at most 2,200 readings a
  request; `/data/quotes[]` with `timestamp`, `btcDominance`, `ethDominance` and `quote[0]`'s
  `totalMarketCap` and `altcoinMarketCap`). It needs no key but a `User-Agent` (403 without one), has no
  published allowance and no promise to stay: it answers HTTP 200 with its own `status`, whose
  `error_code` is a **string** (`"0"` is success; 400 to 599 is read as that HTTP status, `"500"` is
  "the system is busy"; other codes are a refusal in its own words). The chart says so
  (`labels::chart_feed`, which writes "CoinMarketCap website data (unofficial)" in the language in use
  where the core crate has no words). `TOTAL` is the total cap, `TOTAL2`
  its `altcoinMarketCap`, `TOTAL3` the total times one minus both dominances, `BTC.D` and `ETH.D` the
  dominances of the whole market, **before the definition below makes them TradingView's**. Measured
  2026-11-21 to 2026-12-07: the daily reading is stamped at some hour of the day (10:10 UTC on 11-18 to
  20, 00:55 on 11-30).
- **TradingView's definition** (`crypto_cap/composition.rs`, `market::crypto_cap::Composition`).
  `TOTAL` is the market cap (price times circulating supply) of the top 125 coins of TradingView's
  Crypto Coins Screener, ranked by its `crypto_total_rank`
  ([its note](https://www.tradingview.com/support/solutions/43000550480-where-do-i-find-crypto-market-capitalization-and-dominance/)):
  wrapped, staked and bridged tokens (stETH, WBTC, WETH) and a few others (USDS, WBT) are unranked there and
  not counted; `TOTAL2` is `TOTAL` less Bitcoin, `TOTAL3` less Bitcoin and Ether, each `X.D` the cap of X
  over `TOTAL`. The website data has the whole market only, which is some 1.2 % more (1.7238T against
  1.7024T on 2026-12-08), so the venue reads the listing
  `/data-api/v3/cryptocurrency/listing?start=1&limit=200&sortBy=market_cap&sortType=desc&convert=USD&cryptoType=all&tagType=all&audited=false`
  (some 290 KB; `data.cryptoCurrencyList[]` with `id`, `cmcRank` and `quotes[]` whose `name == "USD"` has
  `marketCap`) and counts **the 125 coins of the greatest `marketCap`** (not `cmcRank`, null or zero caps
  skipped; fewer than 125, or no Bitcoin or Ether, is no composition and an error), with the caps of
  Bitcoin, Ether and Tether (CoinMarketCap ids 1, 1027, 825). Measured 2026-12-08 against TradingView:
  top 125 1.70667T against its 1.70579T (+0.05 %), `BTC.D` 55.761 against 55.756. CoinGecko's top 125 was
  3.7 % off (it ranks tokenized funds), and CoinMarketCap's `listings/historical` snapshots are gappy
  (−14 % in 2021): neither is used.
  - **Three factors, each measured at one instant** (`Composition::pair`, `Factors`): the cap's
    `total = counted / whole market`, and one for Bitcoin's and one for Ether's dominance,
    `bitcoin = (BTC cap / counted × 100) / the history's btcDominance` (1.0084 on 2026-12-08: the feed's
    dominances are of another basis than a coin's cap over the counted sum, a fifth of a point on Bitcoin's,
    so they cannot be divided by the cap's factor) and `ether` likewise. Every reading of the history becomes
    TradingView's in **one place**, `Reading::counted(&Factors)`, called from `CryptoCap::counted` for charts
    and quotes alike: `TOTAL = global × total`, `BTC.D = btcDominance × bitcoin`, `ETH.D = ethDominance ×
    ether`, `TOTAL2 = TOTAL × (1 − BTC.D)`, `TOTAL3 = TOTAL × (1 − BTC.D − ETH.D)`, `USDT.D = Tether's cap
    / TOTAL`; at the instant they were measured every index is the listing's own figure.
  - **Why an instant, and not the website's own whole-market figure** (measured 2026-12-08, 64 samples a
    minute apart over 50 minutes). The listing is **one snapshot**: all 125 coins carry the same
    `lastUpdated` (16:17:12), one is made about every 2½ minutes, and about one in two lands within a minute
    of a five-minute mark. The history is the whole market **at the marks** (a reading stamped 16:25:00 is
    `global-metrics/quotes/latest` with `last_updated` 16:24:59.999), published two to four minutes late. The
    whole market that goes with a listing, `quotes/latest.totalMarketCap` and the `dominance` of each coin
    (which is `cap / quotes/latest`), is the last one published, minutes older than the caps it divides, so a
    share made of it absorbs the market's move in between: `counted / latest` ranged 0.3675 % (std 0.11 %)
    over 18 snapshots where the share cannot. The first version (`quotes/latest`) stepped at the join by
    +0.9 % on TOTAL2, +1.4 % on TOTAL3, −0.7 % on BTC.D and ETH.D. So the website's whole-market request is
    not made, and a snapshot is **kept with its own instant** (`lastUpdated` of Bitcoin's quote, not the
    clock) until the history has reached it, then set against the history read along the line between the
    marks either side of it, **only if it was made within 75 s of a mark** (`PAIR_WITHIN_MS`). Of the 18
    snapshots, those 9 gave `total` within 0.1 % (std 0.028 %), `bitcoin` 0.06 % (0.016 %), `ether` 0.064 %
    (0.019 %); all 18, read along the line, 0.2 % (0.048 %), 0.1 % and 0.12 %. The same snapshots against the
    per-index figures: TOTAL2 0.046 %, TOTAL3 0.043 % within the near ones (std 0.013 %).
  - **Kept**: the snapshots of the last three hours (12 at most, `crypto_cap_composition` / `recent`) and the
    factors last measured (`factors`, with their snapshot's time); they are measured the first time a
    snapshot newer than those is within 75 s of a mark the history has published, by whichever chart or quote
    asks next, and every chart and the next launch use them. **With none ever measured** (a first launch,
    the first ten minutes or so) the newest snapshot is estimated (`Composition::pair_estimate`: along the
    line where the history has the instant, else against the newest reading) and not kept, as far off as the
    market moved in between, a few tenths of a percent; `global-metrics/quotes/latest` is not used.
  - **At the join** the newest value (below) against the scaled history's newest mark, over 37 minutes of
    simulated app use (a listing at most every five minutes, six measurements): TOTAL +0.016 % on average
    (std 0.057 %, at most 0.165 %), TOTAL2 +0.011 % (0.028, 0.087), TOTAL3 +0.006 % (0.026, 0.093), BTC.D
    +0.004 % (0.028, 0.062), ETH.D +0.010 % (0.037, 0.095), against the steps between neighbouring marks of
    the same series (std 0.14, 0.09, 0.07, 0.06, 0.09 %, at most 0.37 %): the join is the market's own move.
    `live_crypto_cap_join_steps` (ignored) prints the same live.
  - **The newest value** is the listing's own (`Composition::reading`: sum, less Bitcoin, less Bitcoin and
    Ether, shares of the sum, Tether's cap from the listing), appended when it is newer than the history's
    last reading (its own instant, not the clock's), so the open candle closes on it and a watchlist price
    is it; the factors are measured against the same snapshots, so the history joins it without a step.
  - **Kept and asked rarely**: the composition is kept through the `CacheStore` port
    (`crypto_cap_composition`) and **asked at most once in five minutes** across every chart, timeframe and
    quote; a failed request (or a listing that is not the definition) keeps the one last read, however old,
    and is not tried again for five minutes (`attempted`), so a failing listing is not downloaded by every
    refresh. With none ever read the request fails like any other fetch failure; the factors are never
    guessed. The request goes on the same one-a-second lane, unkeyed, `Retry::Never`.
  - **The past is TradingView's month ends** since 2017-07-14 (`crypto_cap/history.rs`, `TRADINGVIEW`;
    measured 2026-12-26). The factors above are for now: the top 125 were 11 % under the whole market in 2016 and
    1 % under it now, so today's factors put `TOTAL` 1 to 5 % off and `OTHERS.D` up to 6 points high.
    The table holds, per month end, TradingView's `TOTAL`, `BTC.D`, `ETH.D` and `OTHERS.D` over the
    global daily reading at the same midnight, as four factors (the last: of the excluded coins' share).
    Between two months it is the line, after the last it runs into the live factors, so the present stays
    the listing's and no update is needed; a later table only sharpens the newest months. Against
    weekly closes (not what it is made of), mean error in points or %: `OTHERS.D` 0.47 in 2021, 0.40 in
    2022, 0.14 to 0.20 since (worst week 2.1); `BTC.D` 0.03 to 0.14; `ETH.D` under 0.07; `TOTAL` 0.05 to
    0.4 %. To extend it, read the four symbols' monthly closes off TradingView's chart and set them
    against the readings of those midnights. Between August 2017 and February 2018 month ends were too
    coarse (up to 23 % on `TOTAL2`), so single days are in the table too: within 3 % of every day's
    `TOTAL` and `TOTAL2`.
  - **Before 2017-07-14 only the altcoins are scaled** (`crypto_cap/narrow.rs`, `NARROW`; measured
    2026-12-31). TradingView's `TOTAL` was then Bitcoin, as the history has it, and 5 to 54 % of the
    history's altcoins. With Bitcoin's dominance at 95 to 99 %, a factor on the dominance put `TOTAL2`
    out by half and more, so the table holds one factor of the altcoins' cap per kept day (330 of
    them): the line between them is within 5 % of TradingView's daily `TOTAL2` on every day from
    2014-04, within 1 % on half. TradingView's figures move on their own there (2 % a day on the median
    day against the history's altcoins), so no formula comes closer without a row for every day. No
    fixed list of coins gives them either.
  - **The global feed's holes.** It states `ethDominance` 0 before about November 2020: the indices
    Ether is part of (`ETH.D`, `TOTAL3`, `OTHERS`, `OTHERS.D`) read Ether's own daily caps there
    (`with_ether`). It states `btcDominance` 0 on some days and hours of 2019 and 2020, and 0.0011
    at 2025-11-01 21:00 (a `TOTAL2` wick of the whole market): a reading with a share under 1 % is left
    out (`windows::readings`). `ETH.D`, `OTHERS` and `OTHERS.D` are charted from July 2017, where
    TradingView's `ETH.D` begins and before which its `TOTAL` barely counts Ether, and `TOTAL3` from
    2017-07-14, where TradingView's begins. A factor read between two months never makes the shares
    more than the whole, and Ether never takes all of what is beside Bitcoin (`Reading::counted`,
    `ALTS_KEPT`).
- **What a candle is made of: one rule** (`crypto_cap/plan.rs`). Every candle, open or closed, is built
  from the finest readings that cover it, and never from two spacings. A spacing makes candles of a
  length only if the longest of them (a month is 31 days, a quarter 92, a year 366) **fits in one
  window of its grid** (`plan::fits`): five-minute readings for candles of up to six days (a day, 4h),
  hourly readings up to eleven weeks (a week, a month, two months), daily readings beyond (a quarter,
  a year); a chart of hours never reads days. The series is cut at fixed candle starts into a stretch
  of each spacing it uses, newest finest. A cut is the first candle start at or after the start of the
  window before the one that holds now, on the grid of its spacing (`plan::region_start`), so it
  **moves only when a window begins** (every 6.9 days for five minutes, 83 days for hours), never with
  each refresh, and because the longest candle fits in a window the candle open at any time began
  after the cut: its spacing never changes while it is open. A closed candle keeps its spacing for at
  least a window less its own length: five days for a day of five-minute readings, eleven weeks for a
  week of hourly ones, through a restart of the app; the walk-the-clock test
  (`no_candle_changes_its_spacing_while_open_and_a_closed_one_keeps_it_for_a_window_less_its_length`)
  checks 1D to 12M. The one exception is the open candle's close: a candle made of hourly or daily
  readings also takes the newest five-minute reading (`CryptoCap::push_newest`), and then the
  listing's own figure where it is newer (the one quotes and alerts read), so a quarter does not close on
  a daily reading up to a day old while the watchlist shows the price of five minutes ago. That reading moves the close, and the high or low only when
  it passes them; a failed request leaves the close on the candle's own spacing. Until then a closed day is the five-minute readings' (its high and low include the
  03:00 reading the daily snapshot never saw); after, the hourly ones', and a day older than the hourly
  stretch is CoinMarketCap's daily snapshot reading or readings in that UTC day: few samples for an
  open, high, low and close. A stretch whose readings cannot be read (a failed request with nothing
  kept, an answer with no readings) is left to the next coarser spacing, whole, with no error; the
  oldest stretch failing is the chart's error.
- **Written in units.** `TOTAL`, `TOTAL2` and `TOTAL3` are sums of trillions: `DataSource::quoted_in_units`
  is true for the three (and no other market), so charts, watchlists, tab titles, the picker and alerts write
  `1.74T`, `773.0B` as TradingView does, and `1.74万亿`, `7,730亿` in Chinese (the units follow the
  interface language, from `i18n::number`); the dominances are
  percents to two places (`quoted_decimals`). See [charts](charts.md).
- **`USDT.D`** is Tether's market cap over the whole market's. The global reading has no figure of
  Tether, so its own history is read from the same website, `/data-api/v3/cryptocurrency/historical?id=825&convertId=2781`
  (hourly or daily points only: five minutes answers an error; the `v3.1` path ignores the time
  range), whose point carries `quote.marketCap` at `quote.timestamp`. Each global reading holds the
  newest Tether point at or before its time, **one rule everywhere** (`crypto_cap::with_tether`): the
  newest hourly point where hourly points were read (the newest two windows of the hourly grid, or from
  an hour before the chart begins), else the newest daily one (read only when the chart begins before the
  hourly points do). Tether's cap moves slowly, so five-minute readings use the hourly one; a reading
  before the first point of both is left out. A chart's forming candle and a watchlist quote therefore
  say the same of one global reading. That history is asked for only when `USDT.D` is, kept in its own
  namespaces and on the same lane.
- **`OTHERS` and `OTHERS.D`** are `TOTAL` without the ten biggest coins **of each day** (TradingView's
  history follows the ten of the day, not today's names). From 2026-05-18 one of the ten is Lido
  Staked ETH, which `TOTAL` does not count, so nine counted coins are left out
  (`crypto_cap::excluded_coins`; measured 2026-12-25: 8.93 % at TradingView, 8.85 % computed with
  nine, 8.09 % with ten). Bitcoin and Ether come from the global reading; every other coin that was
  ever among the ten at a month's end (`crypto_cap::others`, `LEADERS`) has its cap history read as
  Tether's is, and its **share of the altcoins** (the market without Bitcoin and Ether) at each point
  is held until the next (`crypto_cap::with_others`), so neither a market that moves between points
  nor Bitcoin moving against the rest moves `OTHERS` by the others' size. Held as a share of the
  whole market, a Bitcoin spike drew a false wick: 2026-08-21, `OTHERS.D` low 5.3 where TradingView
  has 7.2. A share is taken against the global history **at the spacing of the coin's points**
  (hourly points against hourly readings, daily against daily), whatever is charted
  (`crypto_cap::altcoin_shares`), so every timeframe leaves the same share out. A reading is priced only when every coin in the ten at the month ends around it has a
  share, and no fewer coins than are left out: a missing one would count as `OTHERS`. Coins are read
  in hours over the two hourly windows the chart draws in hours, as Tether is. The newest figure is
  the listing's own. A long daily range comes thinned to a point
  every two days. The share of those coins from July 2017 to
  September 2026 is bundled, one figure a day (`crypto_cap::past`, `PAST_SHARES`, about 14 KB in the
  app), so only the days after it read the coins, each over the months it may have been among the
  ten only (`leaders`). Cold, a weekly `OTHERS.D` chart takes about half a minute at one request a
  second (27 s, 2026-12-27; 137 s without the bundled days). The file need not be kept current: a
  coin's later days cost the same however long ago the bundled ones end, up to 2,000 days. The coins
  are kept, and their open window is asked again every half hour. Regenerate `LEADERS` from `listings/historical` (month ends, top 11 without wrapped
  tokens) when a new coin has been among the ten at a month's end; the listing's ten are read
  whatever the table says.
- **Answers with holes.** The website has answered a request for 2,000 readings with hundreds
  missing all through it (2026-12-28: 1,244 of 2,000 days, 1,328 of 2,000 hours), only in the
  compressed answer its CDN held for some minutes for the windows' exact dates. Such an answer
  (`Interval::holed`) is asked again uncompressed (`rest.rs`), its points are added to those
  already kept, and the copy is marked doubtful: asked again every half hour, never final
  (`windows.rs`). Which of two answers is fuller
  is not told by counting points. A coin's history is thinned, so
  there a step of more than 8 spacings is the hole (`Interval::coin_holed`; whole answers step 6
  at most).
- **Candles** are folded from the readings with `samples::fold_samples` (CoinGecko's fold: a sample on a
  boundary closes the candle that ends there; a candle opens at the previous close; no volume). A
  length is served when it is a whole number of five minutes (`DataSource::serves`), from the coarsest of
  5m, 1h and 1d readings that divides it (`Interval::for_timeframe`); one minute is refused before any
  request. Requests are windows of 2,000 readings on a grid fixed from the epoch (`interval.rs`), at
  most the newest four per chart, so a window that is over is the same request for ever: kept per window
  through the `CacheStore` port (namespaces `crypto_cap_5m`, `crypto_cap_1h`, `crypto_cap_1d`,
  `crypto_cap_tether_1h`, `crypto_cap_tether_1d`, `crypto_cap_coin_1h`, `crypto_cap_coin_1d`; never renamed), the open window for 60 s,
  5 and 30 minutes, a failed request served from what was kept however old. The first candle of a
  series whose first window does not reach the start of the history (2013-04-29) is left out: the
  window cut it.
- **Older history** (`Candles::Ranged`). A chart pages back from its newest candles to the start of
  the history, as for any venue. A page is built by the same rule as the newest candles (`plan::plan`
  takes where it ends and, apart from that, now, which alone places the cuts), with its coin histories
  read up to its end; one that ends in the past takes no newest reading. An empty page is the start of
  that index's history. That includes a page the website answers with no readings: any range ending
  before late December 2013 gets none (seen 2026-12-31), so pages stop at October 2013. Pages are not held by the app
  (`OlderPages::Refetch`): they are folded again from the kept windows, so they follow the factors and
  spacings as those move.
- **Cost of a chart** (counted 2026-12-08, 500 candles): a cold start asks 1 window of five-minute
  readings for a 5m chart, 3 for 1h, 5 for 1D and 1W, and 8 for `USDT.D` at 1D (Tether's hourly and
  daily windows added), **plus the listing (1)** unless it was read in the last five minutes: 2, 4, 6
  and 9, which at one request a second is the seconds the first picture takes. After that only the
  window still filling is asked again (once a minute at five minutes, every five at hours, every half
  hour at days): about one request a refresh, and the listing once in five minutes for all charts
  together. The five-minute window the measuring reads is the one the open candles read anyway. A chart's windows are kept per window, so a second
  chart of another index or length shares most of them.
- **A site out of reach is not asked for every window** (`rest::Site`): after three requests in a
  row get no answer, a 403 or a server's error, each tried twice, none is made for ten seconds, and
  after a single rate limit none for a minute; what is kept serves. It judges the parsed answer, so
  a 429 in the body of an HTTP 200 counts. An `OTHERS` round is up to a hundred windows; offline,
  trying each in turn left a watchlist blank for three minutes (2026-12-28).
- **A quote's price is the listing's** (`crypto_cap/quotes.rs`). For an index made of coins
  (`USDT.D`, `OTHERS`, `OTHERS.D`) the round reads only what is kept of their histories, for the
  reference a day back, and returns a `Background` job that renews them; a coin that cannot be read
  costs the change, never the price. Only where the listing cannot price the index does the round
  wait for the histories.
- **A price is as old as its oldest input.** `completed` also says up to when every coin it read
  has been heard from; a quote drops the readings more than a point's spacing (an hour) past that,
  since they hold older figures. So a failed refresh shows up as an old time, which the watchlist
  marks stale and alerts do not judge: no flag is needed beside it.
- **The first round after a start shows what is kept** (`CryptoCap::kept_only`): no request, where
  that prices every market asked for. It is marked `Outcome::provisional`, so the watchlist asks
  again at its next round, not after the venue's 60 s.
- **A kept reading is as old as its own time.** Offline, or refused, the venue answers every round from
  what it kept (windows, composition), so a round never fails and arrival says nothing of the price's age.
  A quote's age is therefore **the price's own time** (`SourceQuote::timestamp_ms`: the newest reading's),
  as for Tiingo's archive, and not when it was received: `DataSource::answers_with_kept_readings` (Tiingo
  and `CryptoCap`) switches `watchlist::quote::confirmed_ms` to it, for the first round
  (`WatchlistQuote::from_source`) and for ageing (`Engine::age_quotes`). The forex rules of a kept price (the
  five-minute window, the weekend) stay on `answers_from_kept_prices`, Tiingo alone. A cap's window is
  `maximum_age_secs(CryptoCap)` (ten minutes: two spacings of the readings, which the website publishes a
  few minutes late and a snapshot of the listing is up to two and a half minutes old): after it the row
  reads Stale, the tab title dims, and a price alert does not judge the price
  (`maximum_price_age_secs`, against `source_timestamp_ms`). A cold profile offline is an error as before.
- **A passing failure is asked again once** (`crypto_cap/rest.rs`, `ask`), a pace later: "the system
  is busy" comes in the body of an HTTP 200, and one failed request out of the dozens `OTHERS` makes
  would fail its chart. A rate limit is not asked again.
- **One request a second** (`Pace::CryptoCap`, `rate_limit::crypto_cap`) on a lane of its own
  (`work_queue`), so charts of these markets refresh slowly like CoinGecko's. Prices for a watchlist
  come from the same kept readings (`QuoteSource`: the newest reading and the one a day before it,
  `ChangeBasis::Rolling24h`), one round pricing every index.
- **Close to TradingView's, not the same.** Ours count TradingView's 125 coins (above), from
  CoinMarketCap's unofficial data: the newest figures agree within about a tenth of a percent, month ends of the
  past since July 2017 are TradingView's own and between them the figures are within fractions of a point (errors
  in `crypto_cap/history.rs`). A TradingView import therefore matches them as a substitute, not
  exactly ([TradingView import](../tradingview-import.md)).
- **Not fixed:** inside `request.security`, `syminfo.*` still describes the chart's symbol, as for every
  market ([Pine](pine.md#symbols-a-script-names)).
- Live check: `cargo test -p degenview --lib service::wiring::live_tests::live_crypto_cap -- --ignored --nocapture`
  (2026-12-08: `TOTAL` 1.6905e12, equal to the listing's top 125 which the test sums by hand and must be
  within 1 % of, `TOTAL2` 7.49e11, `TOTAL3` 5.76e11, `BTC.D` 55.67, `USDT.D` 10.16).

## Prices carry the market's currency

Never write `$` in front of a market's price or turnover. Ask `DataSource::price_currency(symbol)`
(the pair's `quote_asset`, else the exchange's own for a listing or an index abroad on Yahoo
(`DataSource::abroad`: euros, Swiss francs, Canadian dollars, riyals, Colombian pesos, rupees, Taiwan dollars, yen, Hong Kong dollars), else US dollars: stocks, CoinGecko coins, DEX pools
and prediction markets; a portfolio asset takes it too, `asset_from_search_result`) and write the sum with `crate::format::headline` or `in_currency`: `$` for a dollar or a
coin pegged to one (`market::currency::is_dollar_quote`), `€`, `£`, otherwise the code after the
number (`152.345 JPY`). A DEX search hit's own quote (`WETH`) names the pool, not what its prices
are in, so use the source's rule, not `SearchResult::quote_asset`. Figures that are dollars by
their source (liquidations, taker flow, CoinMarketCap, prediction-market statistics) stay `$`.

Price alerts follow the same rule through `model::alert::PriceUnit`
([Alerts and webhooks](alerts-webhooks.md)).

## Timeframes

- `model::Timeframe` is a value, `{ count: u16, unit: TimeUnit }` (`Second`, `Minute`, `Hour`, `Day`,
  `Week`, `Month`), not a list. Limits: seconds 1-59 (a minute is `1m`), minutes 1-1440, hours 1-24, days 1-365, weeks 1-52, months 1-12;
  `Timeframe::new` refuses the rest (`TimeframeParseError`, whose messages are shown as they are).
  Canonical form: whole hours of minutes are hours (`60m` is `1h`, `1440m` is `24h`), `24h` stays
  apart from `1D`, and `12M` is the year. Equality, hashing and ordering (by nominal length, then
  unit) follow that form.
- Consts: `MINUTE_1` ... `YEAR_1`; `PRESETS` are the lengths providers serve natively, `LEGACY` the
  six (`1h`, `1D`, `1W`, `1M`, `3M`, `1Y`) saved data names with a variant name (see serde below). The toolbar and Pine Studio offer every timeframe through the [timeframe picker](../workspace-toolbar.md#timeframe-picker).
- `Timeframe::parse`: digits, then an optional unit, spaces allowed. No unit is minutes (`22` is
  `22m`); `m` is minutes and `M` months, the rest take either case (`s h d w y`); `1Y` is `12M`, `2Y`
  is refused. It reads the old labels and provider tokens too.
- Three spellings: `Display`/`label()` for the UI (`30s`, `22m`, `3h`, `2D`, `1W`, `3M`, `1Y`), `interval()`
  for the token every provider is asked for (`30s`, `22m`, `3h`, `2d`, `1w`, `3M`, `1Y`: the legacy six are
  byte-identical to what providers always got) and, for saved data, serde: the six `LEGACY` values
  serialize as `"Hour"`, `"Day"`, `"Week"`, `"Month"`, `"Quarter"`, `"Year"` so older builds and
  synced layouts decode them; anything else is its label (`"22m"`). Decoding takes both.
  `nominal_ms()` is exact to weeks; months are 30 days, a quarter 91 and a year 365.
- Buckets are `degenview_market_core::market::bucket` and nothing else cuts them (providers, chart and Pine), on the
  market's `bucket::Grid` (`DataSource::grid`). `Grid::Utc` is every crypto source: seconds, minutes
  and hours restart at midnight (a `22m` day ends in a shorter bucket), days count from 1970-01-01,
  weeks start on Monday and count from the first Monday of each year (a year's last multi-week
  bucket can be short; the days before that Monday belong to the previous year's), months count
  from January each year (so `3M` is the calendar quarter, `12M` the year), both as TradingView
  anchors them (2026-11-26, `time("2W" | "3W" | "4W" | "2M" | "5M")` on `BINANCE:BTCUSDT`). A bucket
  closes 1 ms before the next opens. Pine's `time_close` of a several-week bar on a 24/7 market is its bucket's end, the short one
  included (`time::bucket::close_time`). Multi-**day** buckets are known to differ: TradingView counts
  them from 1 January (a stock's in trading days), which providers' own multi-day candles and gap
  filling do not yet follow.
  `Grid::UsEquities` is a US stock (Alpaca): its **intraday** buckets anchor at the session open,
  09:30 New York (`degenview_market_core::market::session`, which holds the clock changes), every session restarts
  them, the last one is cut at the close (1h is `09:30 10:30 … 15:30`, 4h `09:30 13:30`, as
  TradingView cuts `NASDAQ:AAPL`; measured 2026-11-25), and a candle that opens outside the session
  (pre and post market) is left out, in native series too. Days, weeks and months are as on the UTC
  grid. The close is 16:00, and 13:00 on a half day (`session::is_early_close`: the day after
  Thanksgiving, 3 July and 24 December when Monday to Thursday). A half day's close must be known,
  not left to the data: trades go on being reported after it, and they would draw candles and set
  the last bar's close. Holidays are not modelled (they hold no bar).
  `Grid::Forex` is a currency pair's (Tiingo; Yahoo's futures keep its days on `Grid::Globex` and
  `Grid::Grains`, see Yahoo below): its day rolls over at 17:00 New York
  (`degenview_market_core::market::session::forex`, the same clock changes) and is named after the
  date it closes on, so Sunday evening is Monday's. Intraday buckets anchor at the rollover (4h is
  `17 21 01 05 09 13` New York; half hours and hours stay on the clock), the last one of a day ends
  there, and days, weeks (from Monday's trading day, Sunday 17:00) and months (the trading days that
  close in them) are whole trading days that open when their first does. The two trading days that
  close on a weekend hold no candles (`is_traded`), so a daily chart has no Sunday candle; a week
  stops trading on Friday 17:00 (`session_end_ms`). Only a base that divides the hour folds on it:
  the rollover is 21:00 or 22:00 UTC, so a provider's longer bars (cut on the UTC day) straddle its
  buckets. Bank holidays are not modelled. Live folding (`LiveFold::apply`, `merge_fetched`) takes the
  source's grid too. Oanda is on this grid as well: its requests ask for its own 5pm New York
  alignment, so its 2h to 12h bars are native (`session_cut_natives`).
- Missing interval: fold finer bars with `Grid::fold(candles, timeframe, truncated)` (a plan does,
  `FoldPlan::fold`). Never substitute a nearby interval. `Grid::fold_base(target, natives)` is the
  coarsest native whose buckets nest exactly in the target's (an intraday base must divide the day,
  and the target when that is intraday; on the session grid also the open's offset into the day and
  the session's length, so Alpaca's clock-hour bars never serve a stock's hour; days nest in
  multiples of days and, as single days, in weeks and months; weeks in weeks, months in months), or
  `None`. `3M`/`1Y` are real quarters/years everywhere. Pass `truncated` when the series starts
  where a request stopped, to drop the partial first bucket. A grid that leaves candles out asks the
  provider for more (`Grid::fetch_slack`, three times as many on the session grid): the newest `n`
  base candles can be all pre or post market.
- **Every source serves any timeframe, or says it cannot.** `CandleSource::fetch_candles` (`NewestCandles::fetch_newest` takes the
  symbol, timeframe and count) takes a
  `CandleRequest { symbol: &VenueSymbol, timeframe, span: Span }`, with a `Timeframe` (never a token string) and answer
  `ErrorKind::Unsupported { timeframe }` (`ProviderError::unsupported(venue, timeframe)`), "Polymarket
  has no 1m history" (`is_unsupported_interval()`; decide on the kind, never the text). The timeframe picker offers the
  presets and any timeframe typed or pinned (`1m`, `22m`, `3h`, `2D`, `2W`, `6M`), and warns before a
  chart whose source `serves` says no.
- **Natives live in `degenview_market_core::market::natives`**, one list per candle source
  (`DataSource::natives()`), so the planner a provider fetches by (`DataSource::plan`, a
  `bucket::FoldPlan`: target, base, `base_count(limit)`, `shape`) and the capability check the UI asks
  (`DataSource::serves`) read one source of truth; `model` cannot import `service`. A plan asks for
  `(limit + 1) × per_target` base candles (the extra bucket is the fragment the request's start cuts),
  capped by the provider's own limit and paging, folds with `truncated` set when the answer filled
  the request, and trims to `limit`. A cap gives fewer bars, never other ones.

  | Source | Natives | Notes |
  | --- | --- | --- |
  | Binance | 1s 1m 3m 5m 15m 30m 1h 2h 4h 6h 8h 12h 1D 1W 1M | Spot and USDⓈ-M perpetuals (below; perpetuals have no `1s`). `1s` klines are dense (a second with no trade is a flat zero-volume bar) and reach back at least a year (checked); a `45s` chart of 500 candles is about 23 requests. 1000 per request, paged in parallel (`fetch_klines` pages when a fold needs more). Its `3d` is left out: Binance's 3d bars start on a day that is not a multiple of three since 1970-01-01 (checked against the API), so 3D folds from 1D. Weeks start Monday, as here. Folded series are cached (`cache::policy(source, timeframe)`) and refreshed by their tail |
  | OKX | 1s 1m 3m 5m 15m 30m 1H 2H 4H 6H 12H 1D 1W 1M 3M | Public API, no key. `1s` is asked as `1s` and is dense, with history months deep (checked 100 days) through `/market/history-candles`; live is the `candle1s` channel. Asked as `…utc` bars from 6H up (its plain ones are cut at UTC+8). Left out: `8H` (no such bar), `2D`/`3D` (counted from a day that is not a multiple of the length since 1970-01-01, like Binance's `3d`: fold from 1D) and the year (folds from `3Mutc`). 300 per request: `/market/candles` for the newest, `/market/history-candles` with an `after` cursor for older (20 requests per 2 s, so pages are spaced 100 ms). Spot only. A request pages back at most 120 pages (36,000 base candles, `MAX_CANDLES`), capped before the fold (`base_candles`) so a cut-short answer drops its partial first bucket instead of keeping it. Held and tail-refreshed (`cache::policy`) |
  | MEXC | 1m 5m 15m 30m 1h 4h 8h 1D 1W 1M | Public v3 API, no key, spot only; Binance-style ids (`BTCUSDT`), but split by MEXC's own quotes (`degenview_market_core::market::grammar::joined::split_mexc_pair`: `USDT`, `USDC`, `USD1`, `USDE`, `USDF`, `EUR`, `BRL`, `ETH`, `BTC`), so `BTCUSD1` and `SUSDT` are listed ids and not a bare asset to quote in USDT (a one-letter base counts only before a stablecoin or fiat quote, so `WBTC` is still an asset, as are the names in `ASSETS_READING_AS_PAIRS`). Its `/klines` takes a `limit` (newest rows) **or** a `startTime` + `endTime` window and ignores an `endTime` alone, 500 rows at most: every page is a window (`window_before`, a month taken at its shortest), and a short one says nothing (the newest row is written late, `HistoryStart::EmptyPage`), 20,000 base candles a request (`Paging::max_candles`, capped before the fold). **Its oldest days, weeks and months (before about 2018-12) are cut at UTC+8 midnight**: parsing drops every candle that is not on `bucket_start_ms`, so history starts where it is on the grid. Its tokenised stocks and commodities (`GOLD(XAUT)USDC`) are not letters and digits and are left out of search. Watchlists use the REST `/ticker/24hr` (all markets in one 670 KB answer; `openPrice` is a real 24 h reference). No ticker socket on purpose: its mini ticker's change is for a time-zone day, not rolling 24 h. Held and tail-refreshed when folded (`cache::policy`) |
  | Bitvavo | 1m 5m 15m 30m 1h 2h 4h 6h 8h 12h 1D | Public v2 API, no key, spot only; ids are `BTC-EUR` (a bare asset is quoted in EUR; a few markets are in USDC). `/{market}/candles` answers up to 1,440 rows newest first; an untraded bucket has none. **A short page is not the start of history**: a request often reads only a window before `end` that grows with `limit` (`limit + 50` candle lengths), so it can hold fewer rows, or none for a small `limit`, with years behind it (measured 2026-12-05, `ETH-EUR` 1m and `QKC-EUR` 1h; other requests read further back). So `HistoryStart::EmptyPage`: after a short page the pager asks at 1,440, and only a page of 1,440 that holds nothing older ends the history. Left over: a market silent for longer than that window (a day of 1m, two months of 1h) would be read as starting there; no such empty page was seen. Its own `1W` and `1M` are left unused, so weeks and months fold from days: such a candle is built from the days closed by `end`, or for an old `end` by `end` less a week or 30 days, so paging lost the candle before the cursor or cut it short (measured 2026-12-10). Its `end` is the moment by which a candle must have **closed**; the newest page names `now + one candle`, which includes the forming one and, being a new address each time, gets past the CDN's cache (about 30 s, measured 2026-12-01). An `end` long before its first candle is a 400, so none before 2017 is asked. Prices run to 11 decimals and some numbers are written `5.31E+4`. 1,000 weight a minute per address, and passing it blocks the address for 15 minutes: pages are spaced 100 ms, and the watchlist asks every ticker (weight 25) every 10 s. A 400 to a request naming a market is an unknown market. Held and tail-refreshed when folded (`cache::policy`) |
  | Hyperliquid | 1m 3m 5m 15m 30m 1h 2h 4h 8h 12h 1D 3D | Perpetuals (main dex and the HIP-3 dexes others deploy, `xyz:SP500`) and spot pairs. Every public query is a POST to `/info` (`Http::post_json`), no key. Names are the ids and are case-sensitive: `BTC`, `kPEPE`, `xyz:SP500`, `PURR/USDC`, and `@107` for most spot pairs, which says nothing to a reader (`DataSource::is_opaque`: the search's label is the title). A name with `/` or `@` is spot, any other a perpetual. A HIP-3 ticker may be a share's or a commodity's, so no coin's name or artwork is looked up for it (`is_builder_market`). `candleSnapshot` answers a window of time and keeps only the newest ~5,000 candles of an interval (1m: about 3.5 days). Its `1w` opens on Thursdays and `1M` is 30 days, so weeks and months fold from days. An unknown market is HTTP 500 with the body `null` (verified 2026-12-04). 1,200 weight a minute per address, a candle request about 20. Prices are read as dollars (spot quotes are all dollar stablecoins) `endTime` takes candles that open by it, but those older than 2023 only once it is past their close, so a page asks one candle further and drops what opens at its cursor (measured 2026-12-10). |
  | Bitstamp | 1m 3m 5m 15m 30m 1h 2h 4h 6h 12h 1D 3D | Public v2 API, no key, spot only (its perpetuals share the market and ticker lists and are filtered out); ids are `BTCUSD`, lower case on the candle address and the socket, and split by its own quotes (`grammar::joined::split_bitstamp_pair`; `SUSD` is S/USD). Weeks, months and years fold from days. `/ohlc/{market}/` answers up to 1,000 rows, oldest first, and pages back with `end`, the latest second a candle may open at; **an `end` past now answers only the forming candle**, so the newest page names none. An untraded bucket has a flat row, but a page is a window of `limit` buckets and the newest rows are written late, so the newest page can be a row short: a short page says nothing and the history starts at an empty one (`HistoryStart::EmptyPage`; BTC/USD: 2011, minutes too). An unknown market is a 404; one asked of `/ticker/{market}/` answers every market, so `/ticker/` is asked whole (`open_24` is the price a day ago, `open` the UTC day's). The socket has **no candle or ticker channel**, only `live_trades_<market>`: the chart's feed is `partial` (trades extend the REST candle; volume and new bars come with the refresh), and a watchlist is polled beside the socket (`polls_beside_its_stream`), each trade taking the day from the last poll as it is published (`ticks_are_bare_trades`); a trade older than that poll's answer was queued while it ran and is dropped. A ticker row's `timestamp` is the answer's, and `last` may be days old (`SourceQuote::trade_time_unknown`): the row shows it, but has a trade time, which a price alert needs, only from a trade or from the price having moved between two polls. `EURUSD` and `GBPUSD` are `crypto` and under Crypto, as on TradingView. Held and tail-refreshed when folded (`cache::policy`) |
  | KuCoin | 1m 3m 5m 15m 30m 1h 2h 4h 6h 8h 12h 1D 1M | Public API, no key, spot only; ids are `BTC-USDT`. Its `1week` starts on a Thursday, so weeks fold from days. `/v1/market/candles` answers 100 rows without a `startAt` (or with 0) and the newest 1,500 before `endAt` (exclusive, seconds) with `startAt=1`, which is how every page is asked; rows are `[open, o, c, h, l, volume, turnover]`, newest first, and only traded buckets, so a short page is the start of history. 36,000 base candles a request. 2,000 weight per 30 s per address (a page is 3, the ticker list 15): no lane. Refusals are HTTP 200 with a `code` (`429000` rate limit; `400100` is any bad parameter, an unknown market only by its message) and some countries get 403. Held and tail-refreshed when folded (`cache::policy`) |
  | Bitpanda | 1m 5m 10m 15m 30m 1h 4h 1D | Bitpanda Fusion (`api.fusion.bitpanda.com/v1`), a **key on every request** (`x-api-key`, Settings ▸ Market Data ▸ Bitpanda, its own Keychain item apart from the broker's), no socket; ids are `BTC-EUR`. `/candles/{pair}?interval=&to=&limit=` answers up to 1440 bars counted back from `to`, oldest history unlimited, volume in the base asset and market-wide, untraded bars listed with none. `/tickers` states a mid price and no price of a day ago (read from the hourly candle of then, in the background) and a volume of unstated unit (not shown). 240 market data requests a minute per account. Built from the published specification; **not yet run with a key**. |
  | Twelve Data | 1m 5m 15m 30m 1h 4h 1D 1W 1M | `api.twelvedata.com`, a **key on every request** as the header `Authorization: apikey KEY` (never in the URL; Settings ▸ Market Data ▸ Twelve Data, its own Keychain item, `DEGENVIEW_TWELVEDATA_API_KEY`; with none every call is `ErrorKind::MissingKey`, there is **no `demo` fallback**), polled, no socket (its WebSocket is Pro-only and not built). One class-aware source: shares and funds (US only, `Class::Stock`), forex pairs and metals (`Class::Forex`), coins (`Class::Crypto`); `DataSource::market_class` is the one rule the picker tabs, icons, ranking, volume, hours and grid read, and TwelveData never has an index. Ids are `AAPL`, `EUR/USD`, `XAU/USD`, `BTC/USD` (`grammar::twelvedata`). Candles: `/time_series?interval=&timezone=UTC&order=asc&outputsize=5000&end_date=`, newest N up to `end_date` (inclusive to the second intraday; a daily `datetime` is the exchange's date, so an `end_date` of `D 23:59:59` includes D), history to 2007 for AAPL in one page; `timezone=UTC` is required or intraday bars come in the exchange's zone. **Forex, metals and coins state no volume** (`provides_volume` only for shares). Shares are cut on the New York session (`Grid::UsEquities`, folds from 30m) and count down to the session's close; the rest on UTC (forex rests on the weekend via `open_week`). Errors: HTTP 401 (key or plan), 400 unknown symbol, 429; also `{"status":"error","code":…}` in a 200. **Credits, not requests**: free plan 8 a minute and 800 a day, a batch `/quote?symbol=A,B` costs one per symbol (batches of 30). `Pace::TwelveData { per_minute }` keeps three quarters of the plan's per-minute limit, read once a process from `/api_usage` (default 6) by a limiter that is held only where the thread may wait (`net::rate_limit::twelvedata`) and a work lane of two. Search is local: five lists (`/stocks?country=United States`, `/etfs?country=United States`, `/forex_pairs`, `/commodities`, `/cryptocurrencies`: with the plan read, 6 requests, which the free plan's budget of 6 a minute takes at once) are downloaded once a day into `Catalog<Listed>` (`catalog_twelvedata`), and searched on the keystroke; no `symbol_search` per keystroke. The two US lists hold 26,886 shares and 17,457 funds (7 MB and 4.6 MB, measured 2026-12-22), of which only Nasdaq, NYSE (Arca and American boards read `AMEX`) and Cboe are kept: not the over the counter markets nor Blue Ocean's night session. Watchlist quotes: 60 s refresh, change from the previous close. Held and tail-refreshed when folded (`cache::policy`) |
  | dxFeed | 1m 2m 3m 5m 10m 15m 30m 1h 2h 4h 1D | dxLink over a WebSocket, off until turned on; public demo or the user's account. [dxFeed](../dxfeed.md) |
  | Robinhood | 1m 5m 30m 1h 1D | **Unpublished endpoints of Robinhood's own apps** (`api.robinhood.com/marketdata/forex`, market list on `nummus.robinhood.com`), no key, US dollar crypto only; ids are `BTC-USD`, asked as `BTCUSD`. Measured 2026-12-18: a candle request takes an interval and either a named span (a fixed short time: a day of 1m, a week of 5m, a month of 30m, three months of 1h, five years of 1D) or `span=all` with `start` and `end`, any window of at most 500 candles. History is paged with the second (`HistoryStart::RollingWindow`): about a month of 1m, a year of 5m, 30m and 1h, days from 2018 (a day page short of rows walks back to 2018-01-01, because a coin Robinhood delisted and listed again, SOL or ADA, has older days behind a hole longer than a window). Rows marked `interpolated` are flat filler (also in the future) and are dropped; 2018 and 2019 days have many. **The named spans answer only finished candles**: the newest page is the history plus finer rows the forming candle is folded from (15s over an hour for 1m, 1m over an hour for 5m, 30m and 1h, 1m over a day for 1D; answers come gzipped, about 2 KB for an hour of minutes and 36 KB for a day), so the forming candle is up to 15 s (1m) or a minute behind, and in the first minute of a longer one not there yet. A window with `start` and `end` was seen to hold the forming candle (2026-12-19, not for days); nothing relies on that. A young market's first day is remembered once walked to. Robinhood's own 30m and 1h candles sometimes miss trades its 5m ones have (BTC, five days to 2026-12-19: 13% of 1h bars off by more than 0.1%, worst 1.6%, one covering 10 minutes of its hour; 30m about half as often; 5m against 1m and 1D against 5m agreed or nearly so). They are shown as Robinhood states them: folding from 5m would cost up to 12 times the requests. Volume is always 0 (`reports_volume` false). Quotes are batched; `mark_price` is mid; `open/high/low` there are New York days, so the 24 h change is measured from the first hour of a batched one-day `historicals`, kept five minutes (its `previous_close_price` is a New York day older, not used). An unknown market is a 404 for candles and `null` in a batch. Rate limit unknown. Held and tail-refreshed (`Caching::Always(0)`). No socket |
  | Gate.io | 10s 1m 5m 15m 30m 1h 4h 8h 1D 1W 1M | Seconds: only `10s`, so 30s folds from it and 1s, 5s, 15s and 45s are not served. Public v4 API, no key, spot only; ids are `BTC_USDT`. Natives are its documented intervals `1m … 8h`, `1d`, `7d` (weeks from Monday) and `30d` (the calendar month): all cut where this app cuts, so 3M and 1Y fold from months (it also answers `3m`, `2h`, `6h` and `12h`, undocumented, so they fold). 1,000 per request, paged back with a `to` cursor through `crates/market/src/kline_endpoint.rs`. **A request may not reach 10,000 points back** in the interval asked for (HTTP 400 "Candlestick too long ago"): the cap is 8,900 base candles (`Paging::max_candles`, capped before the fold) and its endpoint's `reach` (`reach_left`) answers an older page past it as empty, so a chart does not retry. 200 requests per 10 s per IP: no lane. A 400 is an unknown market, a 403 a country it does not serve. Held and tail-refreshed when folded (`cache::policy`) |
  | Bybit | 1m 3m 5m 15m 30m 1h 2h 4h 6h 12h 1D 1W 1M | Public v5 API, no key, spot and linear perpetuals (below); symbols are Binance-style `BTCUSDT`. Every bar is cut where this app cuts (weeks Monday, months calendar), so 3M and 1Y fold from months. 1,000 per request, paged back with an `end` cursor through `crates/market/src/kline_endpoint.rs` (60 pages, capped before the fold). Refusals are HTTP 200 with a `retCode` (`10006`/`10018` are rate limits) and some countries get HTTP 403. 600 requests per 5 s per IP: no lane. Held and tail-refreshed when folded (`cache::policy`) |
  | BingX | 1m 3m 5m 15m 30m 1h 2h 4h 8h (+ folded 6h 12h 1D 1W 1M) | Public API, no key, spot and USDT/USDC perpetuals (below); ids are `BTC-USDT` on the wire, `BTCUSDT` / `BTCUSDT.P` in the app. Errors are HTTP 200 with a `code` (`100410` rate limit, `109425` unknown swap symbol, `100204` spot, which is also how the end of history answers). Swap klines `swap/v3/quote/klines` are objects, newest first, 1,440 rows for 1m and 1,000 otherwise, and `endTime` alone also returns the next bar, so every page sends `startTime=1&endTime=<before-1>`. Spot klines `spot/v2/market/kline` are arrays `[open, o, h, l, c, volume, close, quoteVolume]`, newest first, and refuse an `endTime` older than the length's retention (1m 7 days, 5m 105, 1h 1,260, 1D 380) with `100204`. No `startTime` cursor, so `HistoryStart::EmptyPage`: the pager stops on an empty page or that code. **Swap candles are UTC-aligned; spot candles from 6h up are cut at UTC+8** (a spot day opens at 16:00 UTC), so only the lengths both agree on are native and the rest fold from them |
  | Bitget | 1m 3m 5m 15m 30m 1h 4h 6h 12h 1D 1W 1M | Public v2 API, no key, spot and USDT-margined perpetuals (below); symbols are Binance-style `BTCUSDT`. From 6h up the `…utc` bars are asked (the plain ones are cut at UTC+8). Spot has no 2h, so it folds. `candles` holds the forming candle but only recent history (about a month of 1m and 1h); older pages come from `history-candles`: 200 rows, only candles **closed** by `endTime`, and for a perpetual no more than 90 days a request, so a short page is filled from further back and only an empty one ends the history (`crates/market/src/bitget/klines.rs`). A request is capped at 24,000 base candles, before the fold. HTTP 400 to a request naming a market is an unknown market, 403 a refused region; 20 requests a second per IP: no lane. A spot id the app would read as another pair (`USDTUSD`) or whose quote it does not know (`VND`) is not listed. Held and tail-refreshed when folded (`cache::policy`) |
  | Kraken | 1m 5m 15m 30m 1h 4h 1D | Public API, no key. `OHLC` answers only the newest 720 candles and cannot page back past them (`KRAKEN_BARS`): 12 hours of 1m, 30 days of 1h, 2 years of 1D. The chart's first 500 leave the rest for its first older page (`pages_back` is true, `window`), and the next page is empty; a full window drops the fragment a fold of it would start with. Its week (`10080`) starts on a Thursday and its `21600` is 15 days counted from 1970, so 1W, 1M and 1Y fold from days. Ids are `BTC/USD` on REST and websocket alike (`XBT`/`XDG` are refused, and so are `XNO`, which Kraken lists as `NANO`, and `LUNC`, which it lists as `LUNA`: `degenview_market_core::market::grammar::kraken`). One request every six seconds (`net::rate_limit::kraken`: measured, a burst of about nine gets through and then only about one in six seconds; faster is `EGeneral:Too many requests`), so charts and overlays refresh on the slow schedule (the socket keeps them live) on a worker lane of its own (`work_queue`: the sleep must not hold the general workers; the quote adapter does not wait, since a round joins every source); refusals are HTTP 200 with an `error` code (`is_rate_limit`) |
  | Coinbase | 1m 5m 15m 1h 6h 1D | `MAX_PAGES` x 290 candles caps a request (a 5m series reaches back ~60 days). Paging is by time window, so an answer that stops at the cap with fewer candles than asked (an illiquid product) begins at the window's start, and a first bucket that opened before it is a fragment (`FoldPlan::shape_since`); an empty page is the start of the product's history, and the count rule alone applies. **Coinbase answers one candle address from its cache for 300 s** (`max-age=300`, `no-cache` ignored; measured 2026-11-27), so the newest page is asked for with `&end=<now>`: the API ignores a bound given alone, and the answer is current. An `end` after now with a `start` pads flat zero-volume rows for periods not begun |
  | Alpaca | 1m 5m 15m 30m 1h 1D 1W 1M | Alpaca also has `3Hour`, `4Min`, `2Month` and so on, but it does not say where those start; only lengths that divide the hour are used, the rest fold. Its `1Hour` is cut on the clock hour (09:00 to 10:00 New York), not where a stock's session grid cuts (09:30), so a stock's hours, `2h`, `4h` and the rest fold from its `30Min` bars (`Grid::UsEquities`) and the native hour is never the base. Intraday answers hold pre and post market bars; the session grid drops them, so a request asks for three times the base bars it shows. Days, weeks and months keep Alpaca's New York-midnight stamps; a fold re-anchors them on UTC. 10,000 bars per request at most, **but a page often ends far short of that**, with a `next_page_token` (measured 2026-12-05, IEX, AAPL: `30Min` with `limit=10000` gave 402 bars, `1Hour` with `limit=500` gave 212). The token is followed until the count is there or none comes back, so a long intraday request is many requests (a 500-candle hourly chart: 8; an older page of it: 17), against 200 a minute on Basic. **Pacing** (`rate_limit::alpaca`, `Pace::Alpaca`): a candle request's first page never waits and is counted; every later page, on Alpaca's own workers, waits while 150 candle requests were made in the last minute. Elsewhere (Pine scripts, alerts, portfolio history, the alert agent) nothing waits, and past 200 a minute Alpaca refuses. So a refresh (one page) is never held up, and many long histories at once fill in slowly instead of being refused. Waits are on Alpaca's own workers (`work_queue`), so under a spent budget its other charts' refreshes can queue behind them for up to a minute. Quotes, the asset list and another process's requests are not counted; 50 a minute are left for what does not wait. Its `end` includes the bar that opens on it, so a range sends the second before its own end: otherwise that bar takes one of `limit` and one fewer candle comes back (measured 2026-12-05, `AAPL` `1D`). |
  | Interactive Brokers | 1m 5m 15m 30m 1D | US shares and ETFs from the person's own Trader Workstation or IB Gateway, regular session, through `ports::gateway`; no key. [Interactive Brokers](../interactive-brokers.md). |
  | Yahoo Finance | 1m 5m 15m 30m 1D (and 1h for a share on its regular session, a future on `Grid::Globex` and a currency pair) | Keyless US stocks, ETFs and stock indices (below the table), plus the listings abroad on supported suffixes. US stocks and ETFs: search keeps `EQUITY`/`ETF` on NMS, NGM, NCM, NYQ, ASE, PCX and BTS, and on NAS and NYSE, which some of Yahoo's search servers write for Nasdaq and the NYSE: `COST` came back as `NAS` in about one answer in ten when four searches ran at once, measured 2026-12-07), on `Grid::UsEquities` like Alpaca; European shares and ETFs use `Grid::WeekdayUtc`, normalize Yahoo's daily stamps (the exchange's open) to UTC trading dates, and fold intraday bars on UTC (their exchange hours and holidays are not modeled; see **European listings** below). A European listing is a stock (`is_stock`) but not a US one (`DataSource::is_us_stock`: the grid is a New York session): it has no pre or post market, fundamentals, corporate events or options, and the weekend reads as shut. Search names no currency, so its European hits are confirmed with one `v7` quote (`keep_confirmed_listings`) and dropped when Yahoo prices them in another currency than its suffix's (an answer that does not come leaves them all in: the chart checks again). A European listing is open 09:00 to 17:30 Central European time (`schedule::CENTRAL_EUROPE`, weekdays, holidays not modeled), which is what its quote's Live or Market closed reads from; its intraday candles are still cut on UTC. Hours and 2h/4h fold from 30m (a US share's on its regular session from Yahoo's own `1h`, below) and weeks, months, quarters and years from days (Yahoo's own `60m`, `90m`, `1wk`, `1mo` are not used). `v8/finance/chart` is always asked with `period1`/`period2` (`range=max` is silently coarsened), `includePrePost=false` and the `quote` arrays: split-adjusted only, never `adjclose`, as Alpaca's `split`. Reach (`earliest_start_ms`): 1m 29 days and only **8 days per request** (a longer window is refused, so older pages are several windows), 5m–30m 59 days, 1h 720 days (Yahoo's limit is 730: a `period1` older is a 422 "The requested range must be within the last 730 days"); a range wholly before the reach is empty with no request. The first candle of an intraday answer is unreliable (volume 0 or part of it, even with `period1` a quarter hour before a `SPY` open, or hours before a thin share's next trade; any candle with one before it is whole; days are whole; measured 2026-12-05 on `AAPL`, `SPY`, `BRK-B`, `^VIX` and thin shares). So an intraday request starts 4 days before the first candle wanted and drops what opens before it (`lead_ms`), asks for a candle again from a week (1m) or 30 days further back when nothing preceded it (a thin share over Thanksgiving: days of lead alone do not make the first candle whole), drops the answer's first candle where the reach leaves no room for that, 1m windows hold 3 days of wanted candles (8 with the lead is Yahoo's limit) and meet between candles, only the oldest window may start at the end of the reach (it takes what is left), a longer candle that holds a dropped one is left out with it, and each window's rows past its end (Yahoo appends the latest price) are dropped before they are counted, as are the rows the market's grid leaves out (`^VIX`'s on a holiday: 100 five minute rows on Thanksgiving 2026, which once left `Latest(3000)` at 2,900). `^VIX`'s closing value closes the day's last candle only. **An intraday range that ends before a split is answered unadjusted** (measured 2026-12-05, `SENEB`, 5:1 on 11-17: a bar of 11-12 is 172.8 or 34.56 by where the range ends; days are always adjusted), so the source states no `request_reach`. An intraday range that ends before a share's next trade can end in a flat candle of no volume that a longer range does not hold (1m and 5m, measured 2026-12-05 on `NEN`, `SEB` and `CKX`; real quiet minutes look the same, and indices and shares have many). So flat, volumeless candles ending a window are asked about again with a later `period2` (`confirm_end`) and dropped only if missing there while a later trade is held (the appended price is no trade); a range ending now (within a bar of the fetch's clock reading) has nothing later to ask, and a refused or failed second request leaves the candles as served, as does a quiet one further before the newest than a request reaches (3 days at 1m, 26 days above). A `period1` in a weekend (UTC) is moved to the Monday (`skip_weekend`; a range holding only the weekend is empty with no request): Yahoo answers `^VIX`'s days with a 500 `Server caught an exception` for one on the Sunday US daylight saving time begins (measured 2026-12-05 for 2023 to 2026; other markets and the autumn switch are fine). A day is stamped 09:30 New York and is put on the UTC midnight of its trading date. **A US share's or ETF's hour on the regular session is Yahoo's own too** (`DataSource::session_cut_natives`, `Grid::fold_base_cut`): its `1h`, `2h`, `3h` and `4h` charts reach back 720 days where the half hours reach 59. Measured 2026-12-14 on `AAPL`, `SPY`, `BRK-B`, `GLDM`, `TSLA`, `PLUG` and the thin `NEN`, `ESP`, `RMCF` and `CRMT` (with `includePrePost` false and true, the hours against the half hours that make them and against the day's own volume; 720 days of `AAPL` and `SPY` against their days): the hour is stamped 09:30, 10:30 … 15:30 New York in every DST week, the last a half hour, which are the buckets of `Grid::UsEquities`, and its open, high, low and close equal those of its half hours (`AAPL` whole in 129 of 131 hours, the two being the half day's and a print after the close). So `open_ms` does not floor a share's stamp to the hour (10:30 would read 10:00) but takes the bucket the grid says (`Grid::bucket_start_ms`), `close_ms` ends the last hour at the close, and the plan names the hour a native cut from the open (`fold_base_cut`: it nests wherever it divides the target, which `Grid::aligns` cannot say of a clock-cut hour; Alpaca's, cut on the clock, is still never a base on this grid). Defects, all in the stamp or the volume: (1) **a half day's last hour** is Yahoo's hour from 12:30 to 13:30 stamped at the close, 13:00, with volume 0: it holds the trading after the close (`SPY` 2026-11-27: high 728.66 and close 728.255 where the half hour from 12:30 has 727.19 and 725.92, `AAPL` and `MSFT` likewise; a regular day's last hour is trimmed at 16:00 and whole; five half days in two years). It falls in the bucket of 12:30 by the rule above, and where Yahoo's half hours reach (59 days) `rebuild_early_close_hours` makes it from the half hours the session keeps (open, high, low, close and volume, exactly what a fold gives, so its 2h and 4h folds are right). **A half day older than the half hours keeps Yahoo's hour as it came, and that is a known error, not a tick**: its open is right, but its high, low and close carry the prints after the 13:00 close (measured 2026-11-27: `SPY` close 728.255 against the 12:30 half hour's 725.92, +2.3, and high +1.5; `MSFT` high and close +1.1; `AAPL` close +0.05 and high +0.07), and so do the 2h, 3h and 4h candles that hold it (the 4h close of that day is the 13:00 hour's). Nothing in Yahoo's answers separates the after-close trading from the session's for those days: the daily bar's close is the closing auction's, which is not the 12:30 half hour's either (`SPY` 728.32, the 13:00 half hour's open), and clamping to the day's high and low cannot say which side of a wide print is the session's. Leaving the hour out would show a candle short of its last half hour with nothing to say so. So it stays, for the half days in the 720 days but out of the 59 (three or four, 2025-07-03, 11-28 and 12-24 at the time of writing, each one 1h candle and the 2h, 3h and 4h candles that hold it); the reach trails the clock, so a half day only gets older; (2) **a thinly traded share's hour is short of its half hours' volume**, at 0 in most such hours (`NEN` 11 of 59 hours, `ESP` 9 of 182, `RMCF` 5 of 165; a day's own volume is at or above the half hours' sum, which is at or above the hours', so the half hours are the better figure): `replace_missing_volume` gives the hours from the first that says 0 to the last the half hours' volume where it is greater, for the 59 days Yahoo serves them, with no second request where none says 0, and an older hour stays as it came. A liquid share's hour is now and then 8 to 14 % short with none at 0 (`SPY` 2 of 269 hours, `AAPL` 1 of 269, none for `BRK-B`, `GLDM`, `TSLA`) and it is **Yahoo's own volume disagreeing with itself, not an hour built wrongly** (measured 2026-12-14 with `interval` 1m, 30m and 1h over the same trading, `SPY` 2026-12-04, the hour from 18:30 UTC, 13:30 New York: 1h 3,337,773, the 30m bars 3,611,839, the 1m bars 3,817,652; the first half hour 1,983,578 in the 30m answer and 2,189,391 in the 1m, the second equal in both; 2026-11-19 likewise 4,957,374, 5,486,102 and 5,818,099; `AAPL` 2026-10-23 the same hour from 18:30 UTC, 14:30 in New York). Its prices equal the half hours'. The finer the interval, the higher the volume, so the true figure is the 1m's, which reaches 29 days at 8 per request; nothing is repaired (a request of half hours for every fetch would double Yahoo's traffic to fix an hour in 200, and the half hours are short too). The live test names the exception: an hour short of its half hours is from 18:30 UTC, under 15 % short, and none is ever above them; (3) the answer's first bar is as unreliable as any (`lead_ms`). **Not Yahoo's hour**, still folded from half hours: the extended hours (its hour there is the clock's before 09:00 and after 16:00 and the 09:30 one between, 09:00 is a half hour, and about 60 % of the hours outside the session differ from their half hours in an open, high or low), an index (`^GSPC`: 25 of 186 hours say 0 volume where the half hours have it), a Toronto listing (`RY.TO`: stamped 09:30, but the first hour of 27 of 28 days says 0 volume, the hours about a fifth short in all), a European ETF (`VWCE.DE`, `IWDA.AS`: the first hour of all 28 days says 0 volume) and an option contract (no row). `v7/finance/quote` (batch of 50) and `v1/finance/search` need a cookie and crumb: a request goes bare and, on a 401/403 or a short 200 saying "Invalid Crumb", is repeated once after a handshake (`fc.yahoo.com/consent` answers a **404 whose `Set-Cookie` is the cookie**, which is why `Http::get_raw` exists; `getcrumb` answers the crumb, sent as `&crumb=`). A session that is refused twice is dropped. Quotes carry the pre and post market price in the same answer (`preMarketPrice`, `postMarketPrice`; no second request, unlike Alpaca) while `session::is_trading` is false. Browser `User-Agent` on every request (a bare client is answered 429). No pace is set: Yahoo's limit is not measured (it answered `Too Many Requests` to a burst of curl probes on 2026-12-01 while the app's own transport was fine). Every answer says what market it is: US listings are checked by `wire::is_us_stock`; European ETFs by `wire::is_international_etf` (supported suffix and matching currency), on chart metadata and each v7 quote, because a symbol can reach the venue from a watchlist, MCP or Pine without search. Other foreign listings remain rejected (`VOD.L` is a London share in pence): a chart answers `UnknownSymbol`, a quote is listed as rejected. A 400 `Data doesn't exist for startDate = …` (a window older than the listing, checked with `RDDT`) is an empty range, not a failure (`wire::is_empty_range`). Requests refused at the same time share one new session (`Yahoo::refreshed`, `refresh` lock) and a refused one is dropped only while it is still the one held (`forget`). Stock shortcuts (the picker's popular rows, the new tab's starter tiles) open on `api_keys::stock_source()`: Alpaca once its keys are known to be saved, else Yahoo. Bars are not held (`cache::policy`). Adapted from yfinance-rs (MIT): `crates/market/src/yahoo/NOTICE.md`. Beside stocks, ETFs and the indices (`market::index`) it charts the futures and currency pairs of `market::contract` (a fixed list, measured 2026-12-06 and 12-07: the metals and energy `GC=F`, `SI=F`, `CL=F`, `BZ=F`, `NG=F`, `HG=F`, `PL=F`, `PA=F`, the equity indices `ES=F`, `NQ=F`, `YM=F`, `RTY=F`, the Treasuries `ZT=F`, `ZF=F`, `ZN=F`, `ZB=F` (stepping in thirty-seconds of a point and parts of one; Yahoo cuts their quotes short, so `wire::price` puts each price on its step, `Contract::on_step`, and writes five places), the grains `ZC=F`, `ZW=F`, `KE=F`, `ZS=F`, `ZM=F`, `ZL=F`, and the 28 pairs of the eight major currencies (`EURUSD=X`, `GBPJPY=X`, …); `ZO=F` and `ZR=F` answer with a gap in most half hours and are left out). Yahoo sometimes answers a pair quoted per dollar by its short name, `JPY=X` for `USDJPY=X` (`CHF=X` and `CAD=X` likewise, measured 2026-12-31); `wire::listed_name` takes it for the pair. Yahoo says `FUTURE` (`CL=F`: `ALTSYMBOL`) or `CURRENCY` and the market's own currency, which `wire::is_charted` checks against the list as it does an index. Their days, weeks and months are the forex trading day's (named by the date it closes on), but each is on the grid of its session (`Contract::grid`, `DataSource::market_grid`), whose intraday buckets count from the session's open, as TradingView cuts them (read from its chart 2026-12-07): `Grid::Forex` for a pair (17:00 New York, Sunday 17:00 to Friday 17:00), `Grid::Globex` for metals, energy, equity indices and Treasuries (18:00, shut 17:00 to 18:00; 4h is `18 22 02 06 10 14`; Yahoo sends empty rows for the break) and `Grid::Grains` (20:00; shut 08:45 to 09:30 and 14:20 to 20:00; 4h is `20 00 04 08 12`; Globex's 19:00 to 07:45 and 08:30 to 13:20 in Chicago, whose clocks change on New York's days). An hour bar that begins at 14:00 ends at 14:20 (`Contract::bar_end_ms`). A latest-N request sizes its look back by the hours the market trades in a week (`Grid::open_week_ms`, `klines::gap_factor`: a pair 1.5 times the span of its candles, gold 1.56, a grain 2.04; one factor for all of them returned 210 of 300 hour candles for `ZC=F`), and the bars a chart projects past its data skip the hours it is shut (`Calendar`, from the grid: corn's hour after 14:00 is 20:00). **The daily repairs live in `yahoo/daily.rs`** (`repair_days`): the evening split, the price-only rows and the copied volume share one half-hour request a fetch (`HalfHours`), made only where one of them needs it. A daily fetch of a future or pair asks for a week before its range (`DAILY_CONTEXT_MS`), since an evening's row shows which day it is only beside the days before it, and cuts to the range afterwards. A short name asked for (`JPY=X`) is refused. **Yahoo copies a future's volume**: once the next session has opened, the last finished day carries the day before's (seen 2026-12-07 on `ES=F`, `NQ=F`, `GC=F`, `CL=F`; corrected later, a holiday's can stay), so a day equal to the one before is added up from its half hours (`replace_copied_volume`, about 5 % under a day's own figure), or left as it came past Yahoo's 59 days of them. A grain is priced in cents (`currency` `USX`; `ZM=F`, meal, in dollars `USD`) and `wire::is_charted` checks that. **Yahoo's daily volume is no day's for the grains** (measured 2026-12-07, `ZC=F`: 6,630, 3,313, 2,051 and 619 on four days whose half hours add up to 147,000 to 187,000), so their days, weeks and months have no volume (`Contract::has_daily_volume`, `provides_volume`); the half hours are right. Index futures have a daily volume of their own (`ES=F` 1.3 to 1.8 million, close to its half hours' sum). **For the first hours after the evening session opens, Yahoo's days can have one row for two days** (`part_the_evening_session`, 17:00 to midnight New York, only when the row of the finished or of the new day is missing). A future's row starts over with the new session (measured 2026-12-23: 22:50 UTC the whole day, 23:40 the new session, 01:30 both). The row's stamp does not say which day it holds (the finished day's midnight or the last trade's time, either way round), so its prices are held against the half hours of both days (`day_held`: the new session's where high and low are its, to within an eighth of the finished day's range; else, for a pair, a part of the new session, both days then made from half hours, where it lies inside that session's prices away from the finished day's and either spans under half that day's range or has the high and low of the half hours from some start in the session's first three hours: its row starts over at 23:00 UTC, an hour or two after its day opened, measured 2026-12-30; else the finished day's where high and low are that day's or the row spans half its range; else nothing is changed; around a roll the daily rows are the expiring contract's and the half hours the next one's, so the difference on the day before is taken out first, `contracts_apart`): the row gets that day's date and the other day is made from its half hours (measured 2026-12-30 on ES=F, GC=F and ZC=F: open, high and low as Yahoo's day on most days, volume about 5 % short, the close the last trade and not the settlement; a grain's made day has no volume, like its others; a day made around a contract roll is the next contract's, see the gap below). Yahoo has no daily row for a future on a US holiday, such as Thanksgiving: the next day's row holds it, so the New York stock exchanges' holidays are no days here either. A pair's Yahoo day is London's (00:00 to 24:00 there), not the forex trading day, so its row after 17:00 New York is still the finished day's; that window was measured 2026-12-30: the London day until 23:00 UTC, then only what trades from there. **Yahoo's daily row for a future's day in progress can carry a price and nothing else**, open, high and low 0 (measured 2026-12-30: all 22 futures from 16:30 New York to past the evening's 18:00 open, still stamped with the finished day, its close the new session's last trade; a few also during the session; 30 minute and hour rows never, pairs never). Such a row is no candle: its day, and one that went missing beside it, is made from its half hours (`price_the_latest_days`), while a day Yahoo has prices for stays as it came. Beside an evening row that cannot be told (above), only price-only days dated after it are made: one dated with it or earlier could show one session twice. Where no half hour can be had, as for any other row of that shape on a future or pair, it is a flat candle at its price (other markets' rows are left as they come: none was seen there). **Yahoo answers a future's short stretch with no bar** (measured 2026-12-31 on `ES=F`, `GC=F`, `CL=F`, `NQ=F` and `ZC=F`, days and every intraday length, past stretches too: up to 6 days none, 7 days bars or none, more than 7 bars; pairs, shares and `BTC-USD` answer any) and refuses 1 minute bars over more than 8 days, to the second, so every `=F` request spans at least 7.5 days and is cut to what was asked (`FUTURE_SPAN_MS` in `ask`). Intraday bars fold from 30 minutes as stock hours do, **except the hour of a Globex future or a currency pair, which is Yahoo's own** (a share's regular-session hour is too, below) (`natives::YAHOO_HOURLY`, chosen by `DataSource::own_natives`): it is stamped on the whole hour, which nests in those grids (4h is `18 22 02 06 10 14` for Globex), and reaches back about two years (`reach_ms`, 720 days) where the half hours reach 59 days, so `1h`, `2h`, `3h`, `4h`, `6h` and `12h` charts of them are twelve times as deep. Measured 2026-12-14 on `NQ=F`, `ES=F`, `GC=F`, `CL=F`, `EURUSD=X` and `GBPJPY=X`: its prices equal those of the half hours they hold, 719 days are served, and the one defect is a future's hour after the daily break (18:00 New York, Monday to Thursday), whose volume says 0 where its half hours have it: `replace_missing_volume` adds those up for the 59 days Yahoo serves them, and an older one stays at 0. The grains' hours (shut at 08:45 and 14:20) still fold from half hours; none was measured against Yahoo's own hour. Days are Yahoo's own, stamped at midnight New York of the trading date (a future; 09:30 on a short day) or midnight UTC (a pair, whose trading day opens the evening before), and put on the UTC midnight of their trading date (`Grid::dated_ms`), so `Grid::aligns` takes a 1D native on this grid and a week or month folds from days, with history as far back as Yahoo has it (2000 for gold, 2003 for the euro). A pair's day is cut two hours from OANDA's (19:00 against 17:00 New York). A window that opens on a Sunday is asked for as it is (`skip_weekend` moves it only for a stock or index, whose `^VIX` days Yahoo answers with a 500). A pair has no volume. No pre or post market, no logo, not a stock (`DataSource::is_stock`), not holdable in a portfolio. Futures are 10 minutes late and pairs current (below). Known gap: around a roll Yahoo's daily bars of a future stay on the expiring month while its intraday bars and quote have moved to the next (measured 2026-12-07: `ZC=F` days were `ZCZ26`'s, its half hours `ZCH27`'s, 3.5% apart; silver, copper, palladium, the wheats, meal and the Treasuries likewise). |
  | Tiingo | 30m | Forex pairs, metals, index and oil CFDs (no volume: quotes). It sends mid prices finer than the market is quoted in, so `tiingo::wire` rounds each to TradingView's places as it comes in (5, but 3 for yen and forint pairs, gold, platinum, palladium and oil, 1 for indices, 7 for `jpyusd` and 6 for `mxnusd`). Every length is folded on `Grid::Forex` from half hours kept for good in the archive (`ports::archive`, `candle-archive.sqlite` in the data directory), never charted straight from a request: the free plan allows 50 requests an hour, 1,000 a day and 1 GB a month. A request of `prices?resampleFreq=30min` takes whole dates (a time of day is ignored) and answers at most 10,000 half hours from its start date (208 days, weekends included; measured 2026-11-30), so `tiingo::history` downloads 200-day windows: a pair's newest on its first look; the days since its download ended once the market has traded for a while past what is kept (5 min for a chart, 2 h for a watchlist round, which only needs a price, and 5 min for that too while the market is shut, so the weekend's price is the close; what is kept reaches the download's end, or further where the socket's quotes continued it with no silence over 5 min, `Ticks::followed_to`); for a page that scrolls past what is kept, one older window (more only while it shows the chart nothing older, or to a start the request names) back to 2020-01-01; and in the background, when switched on in Settings ▸ Market Data ▸ Tiingo (`tiingo.backgroundFill`, off until then), for the 30 `CORE_PAIRS` only (`service::archive` steps at most every 90 s; the venue's `fill` leaves 15 of the hour's 45 requests to what a person opens, stops for the month at 7 M candles, and sets aside for 6 h a pair whose answer could not be read). Every attempt is remembered with how it ended: a pair is not asked again within 5 min of a first look or 30 min of a catch-up, one download of a pair runs at a time (the others wait for it), and whoever asks meanwhile (a chart, a watchlist round) is told the failure, while a failure that is Tiingo's as a whole (the key, the network, the budget) pauses every pair's downloads for 5 min, once (`History::pause`, which every download passes, older pages and the fill included; a Test Connection that succeeds ends it), so a wrong key or a dead network costs one request, not one per pair. A failed download still draws what is kept, and is written down (`ports::diagnostics`, the app's `market.log` in the data directory). A glance (a watchlist sparkline, the picker's preview, the new tab's trends) goes through `service::glance_klines`, which asks a venue that keeps its downloads (`Venue::kept`, `KeptCandles`) for what it keeps and never downloads. **The budget is the account's**: every request is recorded in the archive (`record_request`), which the app and its alert agent share and which outlives a relaunch, and one with no room in the hour (45) or the day (950) is refused at once as `RateLimited`, never waited for; `Pace::Tiingo` (`rate_limit::tiingo`) only keeps a second between requests. A watchlist round never downloads: it reads the archive and hands a pair that is due back as `Fetched::background`, claimed so rounds do not stack it. No instrument list exists: `tiingo::catalog` is the list its socket quoted when asked for every ticker. Live: `wss://api.tiingo.com/fx` (top-of-book quotes, `thresholdLevel` 5, the only one it accepts), each quote merged into the archive's half hour (`tiingo::ticks`, which keeps only the unwritten quotes and never replaces a downloaded candle), which is the kline a chart folds; a REST quote is stamped with when its price was downloaded or quoted, not with its half hour, and a row reads as stale by that time, not by when it was read: by the clock while the market trades, and while it is shut by what traded after it (`DataSource::answers_from_kept_prices`, which also keeps paper trading off the chart's bars); watchlist prices are read from the archive (`QuoteSource`) and the socket (`QuoteStream`, with the archive's close a day ago) |
  | biquote | 1m 5m 15m 30m 1h 4h 1D | Public API, no key; see [biquote](#biquote). One request holds all it keeps (`history_outlasts_a_page` is false) |
  | MetaTrader 5 | 1m 2m 3m 4m 5m 6m 10m 12m 15m 20m 30m 1h 2h 3h 4h 6h 8h 12h 1D 1W 1M | The terminal on this computer (Windows), not an API; see [MetaTrader 5](../metatrader.md). Bars are cut on the broker's server clock |
  | Deriv | 1m 2m 3m 5m 10m 15m 30m 1h 2h 4h 8h 1D | Public WebSocket, no key or app id; see [Deriv](#deriv). No volume |
  | Vietcap (VCI) | 1m 1h 1D | Public chart/board APIs, no key, HOSE/HNX/UPCOM listings, the Vietnamese indices and the VN30 and VN100 index futures. Candles are cut on the Ho Chi Minh clock (`Grid::Zoned`, UTC+7 fixed): intraday stamps are true UTC instants, a day's is its trading date at 00:00 UTC put back to ICT midnight, and every other length folds from the minute, hour or day. The lunch break holds no bars, so a bucket straddling it contains only afternoon trades, and holidays are not modeled. One request holds 5,000 bars, paged back by an inclusive `to` cursor (asked one further, the cursor bar dropped; `from` is ignored by the venue); an unknown symbol and a window before the listing both answer an empty chart. Watchlist prices of shares come from the board endpoint, measured from its reference price; the board answers an index with zeros, so an index is priced from the chart's last two daily closes (one request each). The index futures (`VN30F1M`, `F2M`, `F1Q`, `F2Q` and `VN100F...`; rows of `market::contract` with `source: Vci`) are Vietcap's rolling names: candles answer to them, but the board answers one with a reference price and never a trade (`matchPrice: 0`, measured 2026-12-19, a Saturday). The trade is on the contract's own code (`41I1H1000`), whose `mappingSymbol` is the rolling name, so a quote round reads the codes of `getByGroup?group=FU_INDEX` first and asks the board for those; the mapping moves at every expiry and is never kept. A future is no share: points to one place (no currency written, `syminfo.currency` VND), `syminfo.type` `futures`, never holdable, and a paper contract of 100,000 ₫ a point. It keeps Vietcap's schedule, not the forex trading day of Yahoo's (`Contract::keeps_trading_day`). Neither they nor the indices are in the listing: the search adds them to the list as it reads it. Shares are priced in dong: a `Vnd` paper account books them, and a share is `holdable` (dong converts through Frankfurter); an index still is not. A chart header and a watchlist row saved by its ticker alone take the company from the search list (`Vci::stock_listing`, the listing names no exchange), never from Alpaca. Its exchanges trade weekdays 09:00 to 11:30 and 13:00 to 14:45 on the Ho Chi Minh clock (`market::schedule::VIETNAM`, holidays not modeled): outside them a quote reads Market closed and charts poll every 20 s (`bars_are_settled`) like a shut stock market. Search matches Vietnamese letters on their ASCII base (`search_text::normalize`). No price countdown and no live stream (the venue publishes neither): watchlist prices poll like the other REST venues |
  | Moscow Exchange (MOEX) | 1m 10m 1h 1D 1W 1M 3M | Public ISS service (`iss.moex.com`), no key, the shares, depositary receipts and exchange-traded funds of the main board `TQBR` (its open mutual funds, named by ISIN, are left out of search), priced in roubles (not `holdable`: a portfolio cannot convert them). **Its certificate is the Russian Trusted Root CA's, which no system trusts**: the transport asks that host with that one root (`service::net::trust`, [Network proxy](../network-proxy.md)). **Free data is 15 minutes late** (`DataSource::data_delay`, checked 2026-12-15: a price's `TIME` against `SYSTIME`, and the newest candle). Candles are asked board-less (`/engines/stock/markets/shares/securities/{id}/candles`) and are cut on the Moscow clock (`Grid::Zoned`, `MOSCOW_ZONE`: UTC+3 since 2014, UTC+4 all year from 2011, and Europe-style changes from 2007 where its candles begin); `begin` is that clock (a day's is its midnight, weekends included: it trades Saturdays and Sundays), `interval` is 1, 10, 60, 24, 7 (Monday), 31 (calendar month) or 4 (calendar quarter), every other length folds. A request answers the rows between `from` and `till`, oldest first, 500 to a page (`start` is the offset), never "the newest N": a page of candles is a window ending at the cursor that is widened (×3, the older part only) until it holds `limit` rows or the security's `candleborders` say its history begun (intraday from late 2011, days from 2007), at most 120 requests; an unknown ticker answers empty (the borders say there is none: `UnknownSymbol`) and a window before 2007 is empty with no request. The board lists securities with a Latin name (`LATNAME`) and the short and full Russian ones, all searched (`catalog_moex`, Cyrillic matches as typed); the Latin one is shown. Watchlist prices are the board's market data in one request of up to 100 (`LAST`, else `LCLOSEPRICE`, else `PREVPRICE`; change from `PREVPRICE`; `VALTODAY` is the turnover in roubles; `TRADINGSTATUS` `N` is shut). It trades 06:50 to 23:50 on weekdays (morning, day and evening, with short breaks) and 09:50 to 19:00 on Saturdays and Sundays, Moscow time (`market::schedule::MOEX`, holidays not modeled): outside them a quote reads Market closed and charts poll every 20 s. Indices (IMOEX, RTSI) are not covered. No live stream: the service publishes none without a subscription |
  | DEXScreener (GeckoTerminal) | 1m 5m 15m 1h 4h 12h 1D | 1,000 per request; empty buckets are filled flat (`bucket::fill_gaps`) before a fold |
  | CoinGecko | none: prices, `degenview_market_core::market::samples` | `/market_chart` samples are 5 minutes for 1 day, hourly to 90 days, daily to 365; a candle is built from samples so the spacing must divide the candle: `chart_days(timeframe, limit)` is the days to ask for, or `None` (1m, and any length that is not a whole number of five minutes: 7m, 22m). A sample is the price at its instant: the one on a boundary closes the candle that ends there (checked against Binance on 5 minutes, hours and days). A candle opens at the previous close, so an answer's first bucket, which has none, is left out. The last sample is the price now, so the newest candle moves until the next one starts; when that sample has passed a boundary whose own sample is not published yet (seen: over two minutes late), it stands in for it, so no candle is skipped |
  | Polymarket, Kalshi | lines: `degenview_market_core::market::line` | any timeframe: a point per timeframe (a week at most) over 60 candles, between a month and a year, at most 1,000 points (a 1m line reaches back 16 hours). Polymarket: the shortest `interval` of the data API's `/v2/prices-history` (the CLOB `/prices-history` was retired with a 410) that holds the span and allows `bucketSeconds` = the point spacing (`1w` allows 5 minutes, `1m` and `max` 10, `max` is the whole history only from 12 hours; `bucketSeconds` is at most 86400, longer is a 400, so above 1D a line has a point a day; the newest point has `resolution_seconds` 0; where none holds the span and allows the fidelity the line is shorter). Kalshi: the longest of 1, 60 and 1,440 minutes that is no longer than a point, over at most 1,000 of it |
  | Crypto market cap (`CRYPTOCAP`) | none: readings, `market::samples` | See [Crypto market caps](#crypto-market-caps). 5m, 1h and 1d readings, so any length that is a whole number of five minutes |
  | CoinMarketCap | none | ignores the timeframe |

- **An id that names nothing is never written for a person.** A Polymarket token id, a DEX pair
  address and Hyperliquid's `@107` are `DataSource::is_opaque`: show the row's name or the chart's
  title, and where nothing names the market `DataSource::readable_symbol` gives the venue's name.
  Kalshi tickers (`SERIES/MARKET`) name their market and are written. Copy Symbol, export and
  import carry the id.
  An order's unit is never the id either (`model::paper::ticket::base_symbol`), and a question for
  a person takes `ChartSummary::market_name`, not the machine's `display_symbol`.

- **Hours belong to a market, not to its provider.** Ask `DataSource::market_grid(symbol)` where a
  market's buckets are cut, and `VenueSymbol::plan(timeframe)` which candles make a length.
  `DataSource::grid` is private to the core crate; `DataSource::plan` and `Listing::plan` are for
  what concerns a venue's markets as a whole (a venue's own paging, its stream). `Listing` is the
  identity of a feed and carries no hours: it keys maps (`supplies`, live feeds), so two markets of
  one listing may trade at different times. Only `^VIX` has hours of its own (`Grid::CboeFull`).
- **`^VIX`'s day** (`index::IndexHours::CboeFull`, measured 2026-12-04 against TradingView's
  `CBOE:VIX` in full trading hours): 03:15 to 16:15 New York, 13:15 on a half day, intraday buckets
  counted from 03:15 and again from 09:30 (a 09:15 half hour ends at 09:30). Yahoo's daily candle
  covers the same span and equalled TradingView's on 8 days of 8. Yahoo's half hours are cut on the
  clock, so every length folds from 15m, 5m or 1m (the grid's alignment rejects 30m). Holidays hold
  no candle, though Yahoo sends them (so they are not counted toward the bars asked for either). A day is final at 16:15, and "market open" asks
  `Grid::is_open`, as does the slower refresh of settled bars (`bars_are_settled`). Pine reads
  Chicago time and two session windows (`MarketSessions::of`), so the run before 09:30 New York
  and the run from it each have a first and a last bar (`session.isfirstbar`, `islastbar`), as
  TradingView's do (measured 2026-12-04, both runs, a full and a half day). TradingView's second
  window ends at 15:16: it draws the 16:15 closing value as a candle of its own below 30 minutes.
  Here that value closes the last candle, and Yahoo's past full days do not carry it, so the
  window ends at 15:15. Left different: `time_close` of the 09:15 half hour (09:30, TradingView
  09:26) and of the day's last bar (16:15, TradingView 16:16). Session statistics take the bars
  that reach into 09:30 to 16:00, so an hourly or longer last bar runs on to 16:15.
- **Yahoo's indices are a fixed list** (`degenview_market_core::market::index`, ids as Yahoo
  writes them: `^GSPC`, `^NDX`, `^IXIC`, `^DJI`, `^RUT`, `^VIX` and a few more, and those of
  exchanges abroad below: `^N225`, `^HSI`, `^TWII`, `^NSEI` and `^NSEBANK`). All the US ones but `^VIX` are calculated over the regular stock session (probed 2026-12-04), so they sit on
  `Grid::UsEquities`. Others Yahoo lists have other hours (`^VIX9D` to 16:15, `^VXN` daily only,
  `^TNX` 08:20-15:00, `DX-Y.NYB` nearly round the clock) and need hours of their own; a `^` symbol
  outside the list is unknown. **Days reach back before 1970** (`^GSPC` from 1927-12-30): an older page is
  asked "from 0", which Yahoo reads as the start of its history (`EARLIEST_MS`, 1900, `period1` is negative
  seconds), and `candles::normalize` keeps every open time, 0 included (January 1970's month, quarter
  and year open there). Measured 2026-12-16: `^GSPC` days from 1927-12-30 (10,496 before 1970, weekdays
  only: `live_yahoo_serves_an_index_before_1970`). Search is the list
  itself, with the tickers people type (`SPX`, `DJI`, `US100`): Yahoo's own search does not answer
  `SPX` with `^GSPC`, and the list answers even when Yahoo's search is refused. Volume depends on
  the bar length (`index::IndexVolume`, measured 2026-12-04): `^GSPC`, `^IXIC` and `^DJI` have it
  always; `^NDX` (whose daily figure is `^IXIC`'s) and `^SP600` intraday only; the rest never
  (their daily figures are `^GSPC`'s). The venue zeroes what is not the index's, `provides_volume`
  takes the timeframe, and a chart card learns it with each fetch (`ChartCard::set_market_volume`),
  which decides Volume Bars and Volume Candles. An index is no stock
  (`DataSource::is_stock(symbol)`): no logo, company events, extended hours or portfolio holding,
  prices written without a currency sign (`written_currency`; `price_currency` stays USD for
  Pine, or the currency of an index abroad), alerts only in points (MCP says `currency: "points"`), refused by the portfolio ledger as
  perpetuals are (`model::portfolio::holdable`, the picker's and the CSV import's rule too),
  `syminfo.type` `index`. `trades_us_session()` is what stocks and
  indices share. Not done: TradingView's names (`SP:SPX`) are not read as these by the watchlist
  or layout import, and a paper account trades an index as it does a stock.
- **Delayed markets are declared, not detected.** `DataSource::data_delay(symbol)` (beside
  `market_grid`) is the one source of truth: a `Contract::delay`, an index's `StockIndex::delay`
  or a Yahoo listing's `Listing::delay`, else the provider's
  `default_delay` (an exhaustive match, so a new provider has to say). Today `^RUT`, `^NYA`,
  `^OEX`, `^MID` and `^VIX` are 15 minutes late (measured 2026-12-04, quotes 901 to 907 s old; the
  others 1 to 3 s), and every Yahoo future 10 minutes (measured 2026-12-07, quotes and candles
  602 s old at the least; the currency pairs 1 s). The European listings are 15 minutes late, Milan's
  20 and Zurich's 30, Taiwan's 20, `^TWII` 20, `^HSI` 15 and `^N225` 30, as Yahoo states (below), not
  measured. A late market's hours and bar countdown are read
  at `market_time_ms`, so it reads open, and counts down, for as long after the close. Yahoo's `exchangeDataDelayedBy` is not read by
  the app: it says 15 for `AAPL`, which arrives in 2 s. `live_yahoo_quotes_are_as_late_as_declared` (ignored) shows a change. The delay
  widens a price alert's allowed age (`maximum_price_age_secs`), the script alert's settle delay
  and every "has this bar closed" check (`market_time_ms`), but never the runtime's `now_ms`, and
  puts off the slow poll of a shut market (`bars_are_settled`) until its last bars are in. It
  is **not** a `Freshness`: such a quote is `Live` while it arrives, and `Freshness::label_for`
  words it "Delayed". Marked on screen: the chart legend (`fit_title`: the words, else the "D",
  never nothing; hidden in replay), a "D" beside the chart's last price, watchlist rows and the
  details card, the search preview, the tab tooltip, and `delay_minutes` on MCP quotes. Alpaca is
  unmarked by choice (`bars_are_real_time` covers its late daily bars for paper trading). Paper
  orders on a delayed market fill at the late price (degenview/degenview#1067).
- **Option contracts are ordinary markets of Yahoo, Alpaca and Interactive Brokers** (`DataSource::lists_options`;
  Interactive Brokers' specifics are in [its guide](../interactive-brokers.md#options)),
  named by their OCC symbol (`AAPL261218C00200000`). `degenview_market_core::market::option` is the
  one reader of that spelling (`DataSource::option`); `option_price` beside it prices a contract
  (Black–Scholes delta and theoretical price, the implied volatility solved from the bid/ask mid with the source's own as fallback, one assumed rate),
  because neither source sends greeks. A contract is not a share: no pre or post market, fundamentals or
  portfolio; `syminfo.type` is `option` (New York's regular hours), volume counts contracts, prices are in cents, the logo is the underlying's
  (`multiple_of`) and quotes are taken as 15 minutes late (what Alpaca's free feed says; not
  measured on Yahoo; Interactive Brokers' are not marked, as its shares are not). Paper trading counts whole
  contracts of 100 that carry an expiration; the engine does not settle a position that has expired.
  A share class loses its separator in the root (`BRKB`), so such a chart does not reopen its
  chain. ETF options trade to 16:15, but bars past 16:00 are dropped by the stock session grid.
  A watchlist row leads with strike and right (`200 Call`) over stock and expiry, since a narrow row
  would cut the full name before the strike. A venue named beside a market is
  `DataSource::name_beside`, so a contract does not read as a share's feed ("Alpaca (IEX)").
- **Yahoo's contracts.** **Yahoo answers a contract's 5 to 60 minute candles with no row**, so everything intraday folds
  from 1 minute ones (`VenueSymbol::plan`, measured 2026-12-08), which reach back 30 days; days are
  Yahoo's own. Without a bid or an ask its implied volatility is a leftover and is not shown.
  Chains come through `OptionChains` (`crates/market/src/yahoo/options.rs`), one expiry a request,
  always with the cookie and crumb (`Auth::Session`).
- **Alpaca's contracts** need the saved keys. A chain is two requests joined
  (`crates/market/src/alpaca/options.rs`): the trading API's contract list (every date, with open
  interest; held 10 minutes) and the data API's snapshots of one date, `feed=indicative`. That feed
  is on every plan, 15 minutes late with derived quotes; OPRA needs a paid plan and an agreement,
  and the app does not know the plan, so it is never asked for. Contracts adjusted to something
  other than 100 shares are left out. Bars are `v1beta1/options/bars`, every length Alpaca serves a
  share, from February 2024, held to the free plan's delay as SIP bars are (`Series`). Checked live
  2026-12-08: the indicative feed carries implied volatility for only some contracts (none for
  BRK.B or a same-day expiry), and a stock it does not know is a 422.
- **Binance, Bybit and Bitget have two markets under one source.** `BTCUSDT` is the spot pair, `BTCUSDT.P`
  its perpetual: linear (USDⓈ-M on Binance, USDT-margined on Bitget), and inverse for Bybit's `USD` ones
  (`BTCUSD.P`). The suffix is read only by
  `degenview_market_core::market::grammar::perpetual` and `InstrumentId::market()`; a `Listing` (source and market) decides candle lengths, live feeds,
  overlay streams, quote batches and backoff. Never test a symbol for `.P` elsewhere. What differs
  between the two APIs is data in `crates/market/src/binance/endpoints.rs`, not branches. Futures
  facts (checked 2026-11-27): klines have no `1s`; kline sockets answer only under
  `fstream.binance.com/market/` (other paths connect and stay silent); the 24h ticker takes one
  `symbol` or none (`symbols` is ignored), so one watched perpetual is asked by name (HTTP 400
  for a name never listed, HTTP 200 with `{}` for a contract that no longer trades) and more as the whole list; `exchangeInfo` takes no filter. The futures list keeps
  `PERPETUAL` and `TRADIFI_PERPETUAL` contracts whose name the app reads back unchanged. Each
  market has its own catalog; a failed spot list fails the search, a failed futures list only
  costs the perpetuals, and a query ending in `.P` asks the perpetuals' list alone
  (`catalog::search::both_markets`, Bybit and Bitget too). A build without a venue's perpetuals respells
  their flag keys `…PUSDT` and syncs that back; `InstrumentId::rekey` reads it, and a reload does
  not write respelled flags, or two devices would rewrite each other. A perpetual is never offered as
  a portfolio asset. Pine's `syminfo.type` is `crypto` for both (TradingView not checked).
- **BingX** (checked 2026-12-22) has spot and perpetual futures under one source, like Bitget: `BTCUSDT`
  is the spot pair, `BTCUSDT.P` the perpetual (`perpetual::Grammar { requoted: false }`); both are
  `BTC-USDT` on the wire, so `bingx::wire::native` splits the id with the grammar and takes the
  market from the suffix. The perpetuals list (`swap/v2/quote/contracts`, status 1 = trading) holds
  about 760 `NC…` TradFi contracts (`NCSK<TICKER>2USD` stocks, `NCFX` forex, `NCCO` commodities,
  `NCSI` indices): they are listed and flagged traditional (`catalog::TraditionalListings`). The spot list
  (`spot/v1/common/symbols`, status 1) carries junk names (`$RIF`, `PUMP_OLD`), which an alphanumeric
  check leaves out. Quotes are the whole ticker list of each market (`swap/v2/quote/ticker`, about
  476 kB, and `spot/v1/ticker/24hr`), polled beside the stream: the swap socket's `p`/`P`/`o` are
  measured over a few minutes, not 24h, so its ticks are bare trades (`ticks_are_bare_trades`, price
  only) and the reference and volume come from the poll. Spot has no stream for quotes and is polled.
  Sockets: swap `wss://open-api-swap.bingx.com/swap-market`, spot `wss://open-api-ws.bingx.com/market`;
  **every frame is gzip-compressed binary** (`Keepalive::Gzipped`: `service::net::ws` inflates it,
  bounded by `MAX_INFLATED`, answers the server's text `Ping` with `Pong` and does not treat it as
  data). The swap server closes a connection that sent no `Pong` for about 30 s; spot sent no ping in
  70 s. 200 topics at most per connection (`80403`), so the candle stream opens one session per 200
  markets and the quote stream carries the first 200. Swap kline topic `BTC-USDT@kline_1m` pushes
  `data:[{c,o,h,l,v,T}]`; spot names its lengths `1min … 60min, 2hour, 4hour, 8hour, 1day, 1week,
  1mon` and pushes `K:{t,T,o,h,l,c,v}`. BingX has no order book, liquidations or taker flow in this
  app. Candle retention is finite (1m about a year, hourly 2–3 years, daily about 5), so a long
  history ends at an empty page.
- **Bitget's Reality stock tokens are not searched** (`rNKE`, `RNKEUSDT`; about 3,100 of 3,650 spot
  markets on 2026-12-04). Their candles answer `400` (code `48001`) for `3min`, `30min` and every
  `…utc` bar, and the plain `1day`, `1week` and `1M` they do serve open at 16:00 UTC. Charting them
  would take candle lengths per market, folded from `4h`; `catalog::is_reality_token` leaves them
  out. One typed or imported anyway charts on the lengths it answers.
- **Bitget perpetuals** (checked 2026-12-04) are v2's `mix` endpoints with
  `productType=USDT-FUTURES` where spot is `spot` (`crates/market/src/bitget/wire.rs`), and
  `instType` on the one public socket. The USDC perpetuals are named `BTCPERP` and are **not
  offered**. Bitget has no order book, liquidations or taker flow in this app.
- **Bitget's 24h change is read from `change24h`** (a fraction), on REST and the socket, spot and
  perpetuals. The spot socket's `open24h` is not the price 24 hours ago: on 2026-12-04 it was
  51,150 beside a `change24h` and a REST `open` that both put that price at 52,868.
- **Bybit perpetuals** (checked 2026-12-10) are of two categories, v5's `linear` and `inverse`,
  where spot is `spot`; each has its own `category=` on REST and `/v5/public/…` socket, and klines
  have the same intervals. `wire::Category::of` tells them apart by the quote: a perpetual quoted in
  `USD` is inverse (no linear symbol ends in `USD`; spot `BTCUSD` is a pair of its own). Never build
  a category from the `Market` alone. An inverse contract counts in dollars: kline and ticker
  `volume` are USD and `turnover` is the coin, the reverse of linear. Candle volume is kept as sent,
  which is what TradingView shows for `BYBIT:BTCUSD.P` (`Vol · USD`); the 24h volume is `volume24h`
  as quote currency; book and tape sizes are divided by the price into the coin. The `linear` REST
  category answers an inverse symbol's klines too, but its ticker list and sockets do not, so do
  not rely on it. Liquidations follow the linear socket only. The lists also hold dated futures and
  USDC perpetuals named `BTCPERP`: only `LinearPerpetual` and `InversePerpetual` contracts whose name
  the app reads back unchanged are listed, so **USDC perpetuals are not offered**. The linear `tickers` topic sends only the fields that changed, so
  watchlists poll perpetuals (one request answers all of them) and the ticker socket carries spot
  only (`QuoteStream::carries`).
- **A range's end is often still to come**: `request.security()` reads another market up to the end
  of the chart's last bar, which may be forming. An exchange asked for a window counted back from
  its end (Binance, MEXC, BingX's perpetuals) then answers short or empty, which reads as the start
  of history: clamp the end with `paging::no_later_than_forming`. GeckoTerminal's gap filling stops
  at now for the same reason.
- **Oanda has two environments** (`degenview_market_core::market::oanda::OandaEnvironment`), live
  (`api-fxtrade.oanda.com`) and practice (`api-fxpractice.oanda.com`), and a token works only on its
  own: the other answers 401. The choice is saved with the account id and token (items without it are
  live), `DEGENVIEW_OANDA_ENVIRONMENT=practice` goes with the other environment variables, and every
  request is built by `api_request` in `crates/market/src/oanda/`, which takes the host from the login that
  signs it. Its candles refuse a `to` still to come, as the end of a chart's forming bar is, so the page
  leaves it out. Do not build an Oanda URL anywhere else. One answer uses one login: it is looked up once
  and passed down (`klines_range`), never per page, and what is kept between answers (the watchlist's
  day-ago references) is kept per environment.
- **Oanda's `/accounts/{id}/instruments` is what the account may trade**, not what it can be
  charted: a forex-only division lists 68 currency pairs and no gold. Candles come from
  `/v3/instruments/{instrument}/candles`, which needs no account, so
  `market-core`'s `QUOTED_MARKETS` names the metals, index, commodity and crypto CFDs search offers
  beside the account's own (`catalog::with_quoted_markets`, the account's entry standing where both
  name one). Those ids are hand-listed and Oanda renames a CFD now and then: check one with
  `curl -H "Authorization: Bearer $T" "https://api-fxpractice.oanda.com/v3/instruments/XAU_USD/candles?count=1"`
  — a name Oanda no longer knows answers 400, so drop it from the table. The `/pricing` records carry
  `status: tradeable | non-tradeable`, which is how far a quoted-only market goes: prices and candles,
  no order.
- **Tiingo's archive** is the venue's, through the `CandleArchive` port (`degenview_market::ports::archive`,
  implemented by `service::wiring::archive` on `store::candle_archive`; tests use `ports::fakes::MemoryArchive`
  and the app's tests an in-memory database). It stores candles by series (source, symbol, length)
  with the span downloaded of each (`Coverage`): a candle missing inside it is a gap of the market. A
  socket's half hours stand beyond it until a download replaces them. It is market data kept for good,
  not a cache: `cache::control::clear` does not touch it, and it never syncs.
- **Oanda history** uses midpoint candles on Oanda's own 5pm New York alignment (`Grid::Forex`). Range reads feed `to` and `count` into
  the shared backward pager so a market closure consumes no page slots. The adapter requests an
  extra row and drops any candle at the exclusive end cursor. A history request is capped at
  40 pages, before folding. The watchlist publishes batched midpoint quotes independently of
  history. Its background job fetches the UTC hour covering 24 hours ago through the same candle
  service. An empty hour leaves the 24-hour change blank until the cutoff advances.

- <a id="deriv"></a>**Deriv** (`crates/market/src/deriv/`, <https://developers.deriv.com/docs>;
  measured 2026-12-18). Synthetic indices only: the venue's other markets are its own quotes of
  forex, stock indices, commodities and crypto, which other sources already have.
  - A synthetic index is Deriv's random series: nothing outside Deriv trades it. No company, pair,
    currency (prices are points) or volume. Names, decimals and marks are the table
    `market::deriv::SYNTHETIC_INDICES`; one Deriv adds later charts by its code until it is listed.
    Codes are case-sensitive (`stpRNG`).
  - Days, weeks and 4h bars open on UTC, as Deriv's own candles do. TradingView's `DERIV:` symbols
    cut them at 17:00 New York; do not follow it: Bull and Bear (`RDBULL`, `RDBEAR`) restart at
    1000 at 00:00 UTC, which a New York day would put inside its bar. Its prices sit a fixed share
    below Deriv's (0.005-0.021%, none on Step) and it lacks some ticks, so neither matches it
    exactly (compared 2026-12-18).
  - Baskets (`WLD*`) follow currency hours and shut at weekends, so they get no bar countdown; the
    other indices never close (`trading_times`).
  - Market data is WebSocket only. Catalog, candles and quotes are one question and one answer
    through `ports::socket::Socket` (`service::wiring::socket`, proxy, a connection kept 30 s);
    both live feeds are ordinary `venue::socket::Session`s.
  - Candles: `ticks_history`, at most 2,000 an answer; a day's history is about a year. `count` is a
    stretch of time, not a number of rows: a basket answers fewer where it crosses its weekend, and
    so does a hole in any index, so a short page says nothing (`HistoryStart::RollingWindow`).
    `adjust_start_time` is always set, as a stretch wholly within shut hours answers nothing without
    it. `end` before the history answers the newest page again. Candles off the length's grid (the
    edge of what is kept) are dropped.
  - Limits for an address: 220 questions a minute, and 10 a minute for those whose `end` lies more
    than 60 days back (`ticks_history_expensive`; `Pace::Deriv`, `Pace::DerivHistory`). `latest`
    never counts as that, however far the candles reach. A connection takes 50 subscriptions, so
    the candle feed splits its markets over connections and the quote feed pushes the first 50
    rows; the poll covers the rest, one request a market.
  - Baskets shut Friday 20:55 UTC and reopen Monday 00:00, and the gold basket pauses 22:00-23:00
    each day (`trading_times`). A watchlist round with a basket asks `active_symbols` once and
    takes its `exchange_is_open` (at 20:58 UTC on 2026-12-18 it was 0, the last tick 20:55:00);
    only without it does a basket with no candle for half an hour read as closed.
  - A market that shuts is asked over a stretch 3/2 as long as the candles wanted, up to one answer.
  - Older pages (charts, overlays, alerts, Pine preview) have a lane of their own
    (`work_queue::submit_for_older`): one that waits up to a
    minute on the small allowance must not hold the newest candles of another timeframe. A short
    page that starts over a week into its stretch is the start of the history, and nothing further
    back is asked.
  - A connection of shut baskets alone hears nothing all weekend, so it waits 10 minutes of silence
    before it is opened again, any other 30 seconds.

- <a id="biquote"></a>**biquote** (`crates/market/src/biquote/`, <https://biquote.io/docs/>; measured
  2026-12-05) lists currencies, metals, oil, indices, US shares, coins and Turkish bazaar gold in one
  source, so what a market is comes from its id (`grammar::biquote::class`): picker tabs, labels,
  artwork (its shares' and coins' logos; emblems for the rest). Prices are indicative mid prices
  from third parties.
  - Rolling retention, not an archive: 1m 300 bars, 5m 288, 15m and 30m 192, 1h 168, 4h 180,
    1D 500. Weeks and months fold from days, so a 1W chart has about 70 bars. A short answer is
    therefore not the market's start (`HistoryStart::Rolling`): an oldest fold that begins before
    the first bar kept is dropped.
  - `volume` is filled for the `…USDT` markets only, and reads as turnover in USDT (compared with
    Binance's hours, not documented). Every other market charts `tickVolume`, the count of price
    changes, as Oanda's volume is.
  - `/symbols` is mostly dead names: `quotedWithinDays=7` keeps about 730 of 2,100.
  - A quote's `marketState` becomes `SourceQuote::market_closed`, the only thing that says a shut
    market is shut, so paper orders price from the quote book (`bars_are_real_time` is false).
    Tokens close too (`UNHUSDT`, class crypto), so the picker asks the quote of every market.
    Only `"open"` is open. With no hours published, a chart counts down only while its quote
    reads `Live` (`counts_down_only_while_said_open`, `workspace::chart::market_state`).
  - A tick may be minutes old while the market is `open` (Turkish dealers), so paper trading ages
    the quote from its tick (`prices_age_from_their_tick`); the watchlist does not.
  - Search keeps its best hits of each kind (`Cut::First`), so a tab is not emptied by the rest.
  - Paper orders for its shares are of whole units (`DataSource::trades_whole_units`).
  - Daily bars are cut at UTC midnight, with a two-hour bar of its own for Sunday evening; that one
    is joined into Monday's (`join_sunday_openings`), so days and weeks hold what TradingView's do.
  - Against TradingView (2026-12-06, 30 bars each): 15m and 1h of `EURUSD`, `XAUUSD`, `USDJPY`
    within 0.2 bp median, coins within 3 bp, `US500` a steady 9 bp off OANDA's. What differs: days
    of currencies, metals and indices end at UTC midnight, not 17:00 New York, and 4h bars start on
    UTC hours, not 22:00 (biquote keeps too little of its short bars to cut them again); share bars
    include early trading and start on the hour; share daily history has holes (6 trading days between 23 November and 2 December on `AAPL`;
    `MSFT`, `NVDA` and `TSLA` miss as many).
  - The day change is measured from the previous daily close, read once a day per market. `dayDiffPercent` measured against a close two
    days back and is not read.
  - `/latest` leaves unknown symbols out; unknown symbols answer `ohlc` with no bars. 15,000
    requests a minute per address: no pace. Terms allow display and caching, not reselling the feed.
  - Live (`biquote/hub.rs`, measured 2026-12-06): the SignalR hub `wss://biquote.io/hubs/tick`
    over a plain WebSocket (no negotiate; JSON protocol, records end in `0x1E`, several to a
    message; handshake and `Subscribe` can go out together). `ReceiveTick` pushes `mid` and
    `timestamp`, one or two a second for a coin; subscribing answers each market's last quote,
    days old for a shut one. `Subscribe`/`Unsubscribe` change an open connection.
    - **Never send a SignalR ping** (`{"type":6}`): once a client has sent one, the server closes
      the connection after 30 s without another. WebSocket ping frames (`Keepalive::Frame`) do
      not count. The server's own pings, every 15 s, keep a weekend's socket from reading dead.
    - `ReceiveCandle` comes only when a bar closes, so the forming candle is made of ticks. Those
      are only what was seen since connecting (`CandleStream::partial`): they extend the newest
      candle's high, low and close, keep REST's open and volume, set no `LiveMark`, and the next
      refresh replaces the candle (`market::live::extend_live`). They never start a candle, so a
      bar closes only with REST's figures (Pine alerts act on closed bars); a new one shows with
      the next refresh. Daily Sunday ticks go to Monday's candle where `join_sunday_openings`
      would put them. Weeks and longer extend from the same daily ticks.
    - A tick has no market state and no previous close. Watchlists poll beside the socket
      (`DataSource::polls_beside_its_stream`): provider health and backoff follow the polls
      alone, and the finisher gives each tick the close they last read. Market state is put on a
      tick where it is consumed (`ticks_lack_market_state`, `watchlist_quotes::engine`): from a
      poll answered in the last 30 s, else the tick is not shown, so paper trading never fills
      on a market nothing has called open.
  - Not used: calendar, news and demo trading.
- **Alpaca's plan** (`crates/market/src/alpaca/plan.rs`). No Alpaca answer names the account's
  market data plan, so the venue asks for one SIP snapshot: Basic refuses it (403), Algo Trader Plus
  answers. It asks before the first candles, quotes or chain of a login, keeps the answer an hour (a
  minute when the request told nothing, keeping what was known), and drops it when a paid plan's SIP
  request is refused. An answer is held and published only while the login it was asked with is
  still the one in use (`Alpaca::signed_in` notes the credentials' stamp). The answer is published as
  `AlpacaPlan::current()`, which feeds, chart labels, `bars_are_real_time` and `bars_delay` read.
  There is no setting.
- **Feed revision** (`DataSource::feed_revision`). It moves whenever the published plan changes,
  for Alpaca's shares and formulas with such a leg; the first plan found moves nothing, as every
  request for bars finds the plan before it asks. Whatever holds candles and extends them (the
  series cache, charts, compared markets, Pine alert datasets, `request.security`, Script Preview)
  notes it *before* asking, and never joins candles of two revisions, newer or older. A new holder
  does the same.
- **Alpaca feeds** (`degenview_market_core::market::feed`). On Algo Trader Plus every bar, quote and
  trade comes from SIP (consolidated, real time): the socket is `v2/sip`, without a symbol limit, and
  one `snapshots?feed=sip` round holds the extended-hours price too. On Basic, bars of a day and
  longer and all hours outside the regular session come from SIP (15 minutes late), the regular
  session's intraday bars from both: SIP for every bar it has whole, real-time IEX (a single venue: 2-4% of the volume) for
  the newer ones (`joined` in `alpaca/klines.rs`), so their volume is small until a later answer
  brings SIP's. A request for a few newest candles is widened to `REPLACE_MS` so that it does, a
  refresh costs two requests, and the chart names the feed `Alpaca (SIP · live IEX)`. A share's
  regular-session intraday request counts only bars inside the session towards what it asks
  (SIP holds extended and overnight ones, so the newest few of an evening are all outside it). Blue Ocean (the 24 hour
  session's night) counts as late on every plan, as Alpaca's docs do not say which has it in real
  time; options stay on the indicative feed. A SIP request whose `end` falls inside the delay is
  refused on Basic, so `end` is left out there (`bars_window`): Alpaca then applies the account's
  entitlement, and a caller's range is trimmed by the provider. A SIP `start` inside the delay is
  refused on Basic too (403, with or without `end`, measured on `1Day`), so `bars_window` makes no
  request. Charts name their feed (`DataSource::chart_feed_label`); `display_name()` stays
  `Alpaca (IEX)` because portfolio and paper keys are built from it. Beside its bars, the shared trade socket
  (below) extends a real-time intraday chart's forming candle.
- **Pre market, post market and overnight price** (as TradingView shows it beside a stock's own; observed on
  `NASDAQ:AAPL`, 2026-12-01 05:30 New York). While the regular session is shut
  (`session::is_trading` false), the Basic plan's Alpaca quote round also asks
  `snapshots?feed=delayed_sip` (a paid plan's `feed=sip` answer is already the tape): the
  consolidated tape 15 minutes late, served on the Basic plan (`feed=sip` is 403 there; IEX has
  almost no extended trade and its daily close is not the official one). Its latest trade, when
  made outside the regular session of a trade date (`session::extended_session`), becomes
  `SourceQuote::extended` with the official closes from `dailyBar`/`prevDailyBar`. While the tape
  names none (for a quarter of an hour after the close it has no trade past it, or it cannot be
  asked), IEX's own latest trade stands in where it was made outside the session, beside IEX's
  daily close. Without that the trade reads as the regular price (seen 2026-12-10 16:03 New York).
  Since 2026-12-06 the exchanges trade at night (23/5: Sunday 21:00 to Friday 20:00 New York, a
  pause 20:00–21:00; overnight ATSs trade through it). `session::trade_date` counts anything after
  20:00 for the next day, so `Overnight` is after 20:00 and before 04:00 of a date that trades.
  The tape has nothing from the pause, so a symbol with no trade of this night there is priced from
  `bars?feed=boats` (Blue Ocean, 10-minute bars so the price's time is close, asked once the night
  is 16 minutes old); a plan refused that feed has the exchanges' night alone, and a round never
  takes a price back to an older trade, or to none while it still holds. Where no night follows
  (a Friday), the minute after 20:00 is still the post market's.
  TradingView's night session is the same 20:00–04:00, tag `Overnight`, colour `#8e24aa` (read from
  its web app, 2026-12-07; its night change baseline is not seen). A night price moves from the newest bar before its trade date. The tape had
  started no bar of that date by 02:40 New York (2026-12-11), so the day change stays; a tape that
  did would leave the previous close, and with it that change, missing. Staleness is `holds_at` alone, never the bars' dates. Yahoo
  gives no night price (its post price stays). Answers are held per symbol for 30 s
  (`EXTENDED_HOLD_MS`), so the account's 200 requests a minute are not spent on them and two
  pages of symbols do not ask again for each other. A refused round is not repeated sooner and
  keeps the prices, up to 5 minutes without an answer (`EXTENDED_KEPT_MS`). `WatchlistQuote::last` stays the latest trade of the plan's live feed (alerts and paper pricing are
  unchanged); what a watchlist shows is `WatchlistQuote::shown()`, the regular session's close
  and change, with the extended price in the details card, on the row (below), a dot by the name, and on a chart a
  `Pre`/`Post`/`Overnight` price tag and a badge (`ChartWorkspace::sync_extended_quotes`, which asks only
  while the session is shut). Post market is TradingView's blue (a data colour, so an exception to "never blue"). The picker's detail pane and the Financials window show
  `shown()` too; alerts, paper pricing, portfolio valuation and MCP quotes stay on `last`. The
  chart's automatic range fits the extended price while the newest bar is on screen (not compared
  with TradingView), and a price is dropped once the next session opens
  (`ExtendedQuote::holds_at`).
- **Extended price in watchlist rows** (issue #1269). A two-line row with the Last column is taller
  while its stock has an extended price, and writes it as one more line of the columns: the session
  icon (`Icon::of_session`, as in the details card, naming the session on hover) and price (the market's own format) under Last, the amount under Change, the percent under
  Change percent. Without either change column the percent follows the price. Compact rows keep to
  the dot. This follows the issue's description of TradingView's phone app, **not seen here**;
  TradingView's web list view shows only the dot.
- **Extended hours column** (TradingView's `Ext`, web watchlist, observed 2026-12-10 in the pre
  market). Off by default, after Volume: the extended price's percent from the regular close, signed
  and coloured, with no price. A market without an extended price has an empty cell, not a dash, and
  sorts last either way (`WatchlistColumn::ExtendedHours`). With it on, a row's extended line leaves
  the percent to the column. How it is stored:
  [iCloud Sync, newer versions](../icloud-sync.md#newer-versions).
- **Session candles** (TradingView's session menu, measured on `NASDAQ:AAPL` 2026-12-07). An
  intraday stock chart shows the hours chosen with the corner's `RTH`/`ETH` button or the
  right-click `Trading session` menu (`SessionMode`, saved per chart; days and longer are always
  the regular session's, and the choice waits):

  | Mode | New York hours | Grid | Providers |
  | --- | --- | --- | --- |
  | Regular | 09:30–16:00 | `UsEquities` | all |
  | Extended | 04:00–20:00 (17:00 on a half day) | `UsExtended` | Alpaca, Yahoo |
  | 24 hours | 20:00–20:00 | `Us24h` | Alpaca |
  | 23 hours | 21:00–20:00 | `Us23h` | Alpaca |

  Buckets count from the mode's own open and are cut at its close (4h extended: 04, 08, 12, 16).
  The menus list all four for any stock with a choice (`DataSource::session_choices`), as
  TradingView does. One the chart's provider lacks is marked `Alpaca`, and picking it moves the
  chart to Alpaca in one undo step (`session_market`), or opens Settings ▸ Market Data ▸ Alpaca without a key.
  Drawings are filed per provider, so they stay with the market the chart left.
  A market that only comes to hold a choice it cannot show (a symbol swapped on the chart, a
  compared market, a script's other symbol) shows the most of it that it has
  (`DataSource::session_held`): Yahoo draws its pre-market and after-hours on a 24-hour chart.
  `DataSource::sessions` lists what a market's own provider has, `session_grid` and `VenueSymbol::in_session`
  carry the choice to the fetch, the cache key, older pages, compared markets, replay and Pine.
  Outside regular hours the bars are tinted (`ui/chart/card/session_shade.rs`) and there is no
  separate `Pre`/`Post` price tag, the candles being the price.
  - *Alpaca* uses `feed=sip` for every non-regular mode (IEX has almost no trade there), 15 minutes
    late on Basic and real time on Algo Trader Plus. 24 hours takes its night from `feed=boats` (Blue Ocean ATS, 20:00–04:00), which
    SIP's exchange night (from 21:00, since 2026-12-06) does not hold. Where both have a bar of a
    time, Blue Ocean's stands whole: bars do not say which venue traded first or last, so an open
    and close are never taken across the two, and the exchanges' night volume is not in them. 23
    hours is the exchanges' alone. A plan refused Blue Ocean (403) still shows the exchanges'
    bars. Extended asks twice the bars, the tape's night being left out.
  - *Yahoo* (`includePrePost=true`) reports zero volume outside regular hours and has no night. Its own `1h` is asked only on the regular session; extended hours fold from half hours (the row above). Its
    after hours can end at 19:00 New York: AAPL's last 30m bar was 18:30 on 3 and 4 December 2026.
  - Session statistics keep to 09:30–16:00 whatever the chart shows
    (`session_stats::compute_shown`): outside bars are left out, and where a bar holds both sides
    of the open or close (an hourly bar from 09:00) they are refused. Paper trading prices a
    non-regular chart from the quote, not the candle. Every "has this bar closed" check
    (`market_time_ms`: MCP candles, script alerts, `request.*`) takes Alpaca's non-regular
    candles, on Basic or in the 24 hour session, as up to 15 minutes late (`DataSource::bars_delay`). A US or Toronto stock's chart
    counts down to its bar's close on the session it shows (`DataSource::counts_down_bars_of`,
    `trades_at`, `bar_end_ms`; [chart canvas](../chart-canvas.md#countdown-to-bar-close)).
  - A day on these grids is the session's, not the UTC date (`Grid::dated_ms`): a 24 hour day
    begins with its night. Pine's periods, `ta.vwap` and event markers count it so, and a release
    is marked on the pre, post or night bar it happened in.
- **Daily change of a crypto or forex market** is the exchange's or broker's rolling 24 hours
  (`ChangeBasis::Rolling24h`) unless Settings ▸ Appearance ▸ Watchlist says
  `DailyChange::PreviousClose`, TradingView's measure: the change since the previous daily close, on
  the market's own day (`DailyChange::day_grid`). The engine keeps the source's own figures in `known`
  and the book gets them re-based (`Engine::measured`, `WatchlistQuote::since_previous_close`, basis
  `PreviousClose`), so a switch needs no new request for prices. The reference is looked up through
  `QuoteProvider::day_reference` (`service::glance_klines`, so Tiingo's kept candles are read, never
  downloaded). The coordinator claims a few markets a round (`Engine::claim_references`,
  `Config::reference_lookups_per_round`; a claim lapses after two minutes) and reads each on its source's
  own lane (`work_queue::submit_for`, `engine::look_up_reference`), never in the polling round: a slow
  candle endpoint holds back no price, tick or repaint.
  - **Crypto exchanges and `CRYPTOCAP`** (`Grid::Utc`): the previous UTC day's close from the two
    newest daily candles, or the day's own open when none precedes it.
  - **Oanda and Tiingo** (`Grid::Forex`): the close of the 1h candle that ends at the rollover, 17:00
    New York (`daily_change::close_before_rollover`): one rule for both, from hours, so an archive that
    is behind shows. Monday, and the weekend, are measured against Friday's last hour and Thursday's. It is
    only taken once the candles reach past the rollover (a candle that opens at or after it): an
    archive an hour behind, or an hour folded from its first half alone, would give 16:00's or
    16:30's price, which would stand for the whole day, so there is no reference yet and the look-up
    is asked again after `Config::reference_retry_ms`.
  It is kept for one day of the market's grid (`day_of`); at the turn (`Engine::turn_days`, each
  planning round) every quote of the source is shown again against the source's figure until today's
  reference arrives, never yesterday's, with or without a new price. A market that has not traded today, or
  whose look-up failed, is asked again after `Config::reference_retry_ms`. Not reached: stocks (already
  from the previous close), Biquote, CoinGecko, DexScreener and the prediction markets (TradingView has
  no day for them). Checked against TradingView on 2026-12-09: `BINANCE:BTCUSDT` +1.88% is the price
  against the previous close, 47,328.08, the 1d candle's close (the exchange's rolling 24 hours said
  +1.43%); `OANDA:EURUSD` +0.00234 on 1.08875 implies a previous close of 1.08641, the close of the
  hour ending 17:00 New York (22:00 UTC) in Biquote's hourly candles, 1.086415 (Biquote's own daily
  candle, 1.086525, is cut at UTC midnight); `CRYPTOCAP:BTC.D` +1.41% against 55.84, the app's UTC
  daily close 55.82. Oanda and Tiingo not run live (no credentials here). The setting is the
  `watchlist.dailyChange` key, local to a Mac, and the quote loop reads it through
  `daily_change::active()` like the chart time zone.
- **A US stock differs from TradingView in these ways** (as of 2026-11-25; `Grid::UsEquities`, probe A8 in
  `report-dont-commit/verify/README.md`, TradingView `NASDAQ:AAPL` on its default regular trading hours,
  `RTH` in its status bar):
  - *Extended hours are off until chosen*, as on TradingView (see Session candles).
  - *Half days are a rule, not a calendar*: a close the exchanges call once (and 23 December 2027,
    which TradingView lists as one and NYSE does not) is not in it.
  - *Holidays are not modelled.* They hold no bar, so nothing is built for them; a week or month
    whose last weekday is a holiday closes one bar later than TradingView's (the next bucket's first
    bar completes it).
  - *A daily, weekly or monthly candle keeps its provider's date stamp* (New York midnight from
    Alpaca, UTC midnight from Yahoo); TradingView stamps a stock's `09:30`. Scripts are told when the
    bar trades instead (see [Pine](pine.md), "A stock's day or longer bar"); the chart and every
    other reader keep the date.
  - *The feed.* Alpaca's intraday bars are IEX on Basic (2 to 4% of the consolidated volume), TradingView
    without an exchange subscription shows Cboe One: candle times and structure agree, prices differ
    by cents and volumes by about 1.5 to 4 times (AAPL and MU 15m, 2026-11-30). Daily bars agree.
- Alpaca bars are asked for with `adjustment=split`, as TradingView shows a stock by default
  (dividends not taken out; compared on AAPL and MU daily bars, 2026-11-30). Never `all`.
- Alpaca bars close 1 ms before the next opens (days, weeks and months keep the New York midnight
  offset, so an hour off across a clock change). Intraday fetches look back at least 7 days, so a
  tail refresh (4 bars) finds the last session over a weekend; every start is clamped to
  `EARLIEST_MS`. A request is at most 10,000 bars, so a `22m` series from 1-minute bars is shorter
  than 500. Alpaca answers a time window, not a count, and its bars are sparse (IEX trades, holidays):
  a short answer is not the start of history. `shape_since` takes the window's start (the lookback, or
  the clamped range start) and drops a first bucket that opened before it. A bucket's first base slot
  is its UTC start plus the offset the provider stamps its bars with (New York midnight for days and
  months), so a window that began at the first of those bars keeps its first bucket; an answer that is
  only a fragment of one bucket is empty.
- **Older history** (`service::pages_back`, from the venue's `Candles::serves_ranges` and `DataSource::history_outlasts_a_page`): Binance, Coinbase, OKX, Bitstamp, Bybit, Bitget, Gate.io (to its 8,900-candle reach), MEXC, Bitvavo, Hyperliquid (to its 5,000-candle reach), Alpaca and Oanda page back at
  any length. Kraken pages back once: its OHLC answers the newest 720 candles whatever is asked, so the first
  older page holds what the chart's first 500 left over and a second is empty. GeckoTerminal's free API reaches back 180 days, so it pages (one page of base candles,
  folded) only while a page of the base candle (1,000 of them) is shorter than that: bases up to 4h
  (1h, 3h and 4h charts yes; 12h, 1D, 1W and 1M, whose first fetch already reaches the cap, no). A
  401 on `before_timestamp` is the end of history.
- The chart offers 1h+, but Pine's `request.security` may ask any timeframe (5m intrabars, 4h):
  `timeframe_of` turns Pine's seconds into a `Timeframe` and the provider folds it, so an odd length
  no longer fails with `PINE4021`/`PINE4022`; a length that is no timeframe (90.5 seconds) still
  does, and one under a minute (`30S`) needs a source with second candles (Binance, OKX, Gate.io). Pine states lengths in seconds with a 30-day month; `pine::time::bucket` cuts
  the buckets the same way as everything else, a length that is no timeframe flooring onto the epoch.
  `request.security_lower_tf` intrabars are fetched in the base candle of the chart's own source
  (`DataSource::plan(length).base()`, so 30 s is 10 s candles on Gate.io and 1 s on Binance) and folded
  with that plan in the Pine host, bounded by `MAX_INTRABAR_CANDLES` base candles. The fetch starts at
  the opening of the target bucket that holds the window's start, and a first bucket the history
  still starts inside of (a history cap) is dropped, not shown as a whole candle with its first seconds
  missing (`fold_intrabars`). A source with no
  plan for the length falls back to its own series of that length. A fetch that fails with a
  transient error (`ProviderError::is_transient`: a dropped connection, 408/425/429/5xx) is asked
  again twice (`degenview_market::retry::while_transient`, 0.5 s and 1.5 s); one that still fails
  gives no intrabars (`request.security_lower_tf` returns empty arrays, `request.security` to a finer
  timeframe raises PINE4021) and the session asks again after 15 s or at the next rebuild, rather than
  answering with the newest candles of that length, which would leave older bars empty without a word.
- A `request.security` series (another symbol, or the chart's own symbol at a timeframe the chart's
  bars do not fold into) is asked of the source by **count**, never by elapsed time (a month, a
  weekend or a holiday makes time a poor measure of candles): `host::pine::newest_before` takes the
  newest `count` candles that open before the chart's end as a range from 0
  (`CandleRequest::between(.., 0, end, count)`). Only a source that has no time range
  (`ErrorKind::NoTimeRange`), or that holds nothing in it, is asked for its newest `count`; a fetch
  that failed gives no series (transient errors are retried first), so a script is never silently
  short of its older bars. `series_count` is `calc_bars_count` (`SeriesDepth::Newest`, clamped to
  `MAX_SERIES_CANDLES` where the script's count is read), or the chart's span divided by
  `Timeframe::shortest_ms` (a month counts as 28 days, so the count is an upper bound), plus one and
  `WARM_UP_CANDLES` (300), and at least `DEFAULT_SERIES_CANDLES` (500). A short answer is the start
  of the market's history or a source's cap; older chart bars then read `na`. Intrabars with
  `calc_bars_count` are counted the same way, in base candles. Not changed here: Binance's range
  request still turns the count into a start time.
- A series is fetched whole **once**. `host::pine::security_cache::SeriesCache` holds it per series,
  chart start and chart bar length, and every later ask (the 30 s live refresh, a new chart bar, a
  rebuilt session) fetches from the newest held candle on, or from the first that may have changed if
  that is older, and splices that in, so the older candles keep their places. A history of tens of thousands of candles is many pages (20,000 one-minute
  candles of OKX: 25 s), and the script waits for every one of them.
- The chart's start only says how far back its answer reaches, never which series it is. A start
  nothing is held for (older history paged in, another chart timeframe) is answered from a series
  held for another one (`KlineSecurityDataProvider::reach`). That one is first brought up to this
  chart's end, so how far back it reaches is counted from there: one held for a bar replay would
  otherwise keep its old start and grow by everything since. It is then cut where this one begins (the newest
  `series_count`, or for intrabars of the chart's span, from `chart_intrabar_start`), or with only
  the older candles fetched and put before it. That request reaches over the held series' first
  candle and its copy is kept: a venue can shape the first candle of an answer by where the request
  began (Yahoo gives it less than its volume). Not a candle the chart ends inside of: the older
  request would bring it whole. It must give what a fresh fetch would, so the whole series is
  fetched instead for: intrabars from a series of its own length or the reverse;
  intrabars by `calc_bars_count` (the fetch's extra base candles seed a ticker construction); more
  than one request of the venue reaches (`CandleSource::request_reach`, in its base candles), and
  older candles at all where that is not one number (None: Kraken's newest 720, Tiingo, Yahoo
  (an intraday range ending before a split is unadjusted), the venues that serve no range); a chart that none of the held candles open in (a thin market gives a chart with nothing finer in
  its span its own newest candles instead, so only a fetch can answer the next one); and a source
  that cannot serve older candles by themselves. A new
  venue adds nothing to be safe: the default never puts two requests together.
- A candle folded from finer ones holds what the ask's end let in. One the chart's end cuts
  through (a bar replay stopped inside it, another chart ending earlier) is not answered from a
  fetch for another end: it is fetched again from its open. A venue's own candle is whole.
- One fetch of a slot runs at a time (a chart's script and its alert ask at once): whoever
  comes meanwhile waits and takes its answer, or its failure. Another start of the same series never
  waits, so a short ask (the alerts ask on the UI thread) is not behind a long one.
- The whole series is fetched again
  only when the newer candles leave a hole, nothing held the series any more
  (see [Pine](pine.md#requestsecurity-slices), host cache lifetime), or the app restarts. A candle is
  final once it was fetched `DataSource::settle_delay_ms` after its close and no ask's end cut it off
  (a source that folds finer candles gives that one half formed); a source's correction later than
  that is not picked up until then. An ask whose candles are all final, with one held past them, is
  answered from memory however old the fetch. Candles opening at or after the chart's end are never
  given.
- `service::fetch_candles` (and `fetch_klines`, the newest candles of a market held as text) runs every provider through `service::normalize` (ascending, one candle per
  open time, those before 1970 included; finite prices, range holds open and close). GeckoTerminal lists only traded intervals;
  `bucket::fill_gaps` adds flat zero-volume candles for even spacing. Volume units differ (base asset,
  shares, USD); CoinGecko has none.
- GeckoTerminal charts a pool's base token, the contract sorting first on chain, so a pool can read
  "USDT / MCADE"; DEXScreener (DEX search) lists the traded token first. `geckoterminal::side_for`
  reads the pool's token symbols once, remembers, and asks `token=quote` when the base is a stablecoin
  or wrapped native coin (`QUOTE_ASSETS`) and the quote is not; else base. Without it the chart shows
  the stablecoin at ~$1. Unreadable tokens: base, unremembered.
- **Exchange hours are data** (`market::schedule`): a `Schedule` is a clock and a week of sessions,
  and `DataSource::schedule` says which market keeps one (a Yahoo listing's row in
  `yahoo_listing::LISTINGS`, the exchange of an index abroad, Vietcap, Moscow). A quote's Live or Market closed and
  `bars_are_settled` ask that one, so a new exchange is a `Schedule` and no new branch. A quote asks
  at the market's time (`market_time_ms`), which for a late market is behind the clock. Markets on a
  US or Toronto session grid keep the grid's hours, which know holidays and half days; a `Schedule`
  knows neither. A new Yahoo suffix is a row of `LISTINGS`: currency, the grid its candles are cut
  on, its schedule, whether shares are charted as well as ETFs, what becomes of the closing price
  Yahoo stamps as a row (`ClosingPrint`) and which lengths it has right (`Listing::natives`).
- **European listings** (Yahoo Finance only) are shares and ETFs of Paris `.PA`, Amsterdam `.AS` and
  Brussels `.BR` (all shown as `EURONEXT`), Xetra `.DE` (`XETR`), Milan `.MI` (`MIL`), Madrid `.MC`
  (`BME`), Vienna `.VI` (`VIE`) and Zurich `.SW` (`SIX`, Swiss francs; the others euros). Measured
  2026-12-27, the market shut, on `ASML.AS`, `INGA.AS`, `MC.PA`, `AIR.PA`, `ABI.BR`, `SAP.DE`,
  `SIE.DE`, `ENI.MI`, `SAN.MC`, `VOE.VI`, `EBS.VI`, `NESN.SW`, `NOVN.SW` and `RO.SW`:
  - Days are stamped at the open (09:00, Vienna 08:55, five Xetra days in two years 08:00), hold the
    closing auction in price and volume, skip each exchange's holidays and are adjusted for splits
    (`SIKA.SW`, 60:1 in 2018).
  - **The hour is folded from half hours**: Yahoo's own has the same prices and no volume in the
    first hour of a day.
  - **Vienna's half and quarter hours are cut from 08:55** (the row stamped 08:55 holds 09:00 to
    09:25), so everything intraday but the minute folds from five minutes (`Listing::natives`).
  - **The newest day ends with a flat row with no volume** at 17:30 (Vienna 17:35), the closing
    auction's price, which no older day has. It is left out: a candle that took it would change its
    close a day later. So the last intraday candle closes at the last trade before the auction and
    the day at the auction's price. Brussels alone sends the auction itself, with its volume, and it
    is a candle there. The rule is one for Europe, India and Asia's east (`ClosingPrint::LeftOut`): a row with
    **no volume**, stamped **after the day's close** (`Schedule::is_after_close`), is no candle.
  - **Intraday volume is not the day's**, mostly a fifth to three quarters of it: Yahoo leaves out the
    first candle's at 1 and 5 minutes and, but for Brussels, the closing auction. The longer lengths
    are the sum of the 5 minute ones.
  - Prices come to four places at most. The exchanges' price steps are not known here (**Price
    steps abroad**, below).
  - `XETR:SAP`, `MIL:ENI`, `BME:SAN`, `VIE:VOE` and `SIX:NESN` read as Yahoo's tickers. TradingView's
    indices under those names (`XETR:DAX`, `SIX:SMI`) are no listings and are skipped
    (`yahoo_listing::INDEX_TICKERS`, read by `venue::source_for_ticker`). One charted here is read
    under its exchange's name by any of its tickers (`index::listed_on`): `NSE:NIFTY` is `^NSEI`,
    `TWSE:TAIEX` and `TWSE:IX0001` are `^TWII`.
  - **`EURONEXT:` stands for three suffixes, so the ticker says which** (`EURONEXT:ASML` is
    `ASML.AS`, `EURONEXT:MC` `MC.PA`): `market::euronext` reads `euronext.txt`, a ticker and a
    suffix per line from Euronext's own lists of shares and funds, the city checked against Yahoo
    (Euronext lists some funds under a city Yahoo does not have them in, `IU28` under Paris; a
    ticker Yahoo has in no city is left out). `tools/euronext-tickers.py` rewrites the file; run
    it when a new listing is missing. A ticker off the list is not guessed: imports, scripts and
    formulas refuse it, and the picker searches the words on Yahoo Finance.
  - **Not done**: 2h, 3h and 4h candles are cut on UTC and not from the open (#1283), Pine's sessions
    and time zone are New York's (#1789), holidays read as weekdays. London (`.L`, priced in pence) and the
    other European exchanges are refused.
  - **Delay** (`Listing::delay`): the longer of the two Yahoo states, both read 2026-12-27. Its quotes'
    `exchangeDataDelayedBy` says 15 minutes for shares and ETFs of every suffix but `.AS`, which says
    0 (each named "Delayed Quote"; no ETF of Vienna's was found); its list of exchanges (<https://help.yahoo.com/kb/SLN2310.html>)
    says 15, Milan 20 and Zurich 30. Not measured: the markets were shut. A delay declared too long
    only makes bars close and the market open later here; one too short stops price alerts. Toronto,
    Saudi and Colombian listings declare none; the list says real-time, 15 and 20 minutes.
  - **Half days**: on 2026-12-24 Paris, Amsterdam, Brussels and Madrid shut at 14:00, and their answers
    hold the closing auction as a row at 14:00 with its volume, then rows with no price to 17:30. No
    flat row with no volume was there, so none has to be left out before 17:30.
  - Live checks: `live_yahoo_serves_european_shares` and, in European hours,
    `live_yahoo_european_quotes_are_no_later_than_declared`
    (`cargo test -p degenview --lib service::wiring::live_tests::live_yahoo_ -- --ignored --nocapture`).
- **Taiwanese listings** (Yahoo Finance only) are shares and ETFs of the Taiwan Stock Exchange `.TW`
  (`TWSE`) and the Taipei Exchange `.TWO` (`TPEX`), in Taiwan dollars on
  `Grid::Zoned(&TAIPEI_ZONE)`. Measured 2026-12-27, the market shut, on `2330.TW`, `0050.TW` and
  `6488.TWO`:
  - The session is 09:00 to 13:30 with no break (`schedule::TAIWAN`). At every length the intraday
    rows are cut on the clock, and their open, high and low are the day's: over 39 days of half
    hours of `2330.TW` the open was the day's on each, the high on 37 and the low on 37.
  - The closing auction (13:25 to 13:30) is no row, so the last candle closes at the last trade
    before it and the day at the auction's price, up to 0.9 % apart. The newest day alone ends with
    a flat row with no volume at 13:30, which is left out (`ClosingPrint::LeftOut`).
  - The first candle of a day has no volume at 1 and 5 minutes. Volume adds up to six to ten tenths
    of the day's.
  - A day with no trade at all (23 October 2026) is a flat row with no volume in Yahoo's days, and
    stays one here. Holidays read as weekdays.
  - A window is sized by the exchange's hours (`gap_factor`): 22.5 hours of a week, where six times
    the bars asked for would come short.
- **East Asian indices**: `^N225` (`TSE`'s clock and yen), `^HSI` (Hong Kong's) and `^TWII`
  (Taipei's) are, like India's below, entries of `market::index` whose `IndexHours::Abroad` names
  their exchange, a `Listing`; everything that asks for a listing's hours, currency or closing row
  asks `DataSource::abroad`, which answers for both. Measured 2026-12-27:
  - Open, high and low of the half hours are the day's on 110 of the three's 116 days. `^HSI`'s last
    candle closes at the day's close too, as its rows run through the closing auction, to 16:08
    (`schedule::HONG_KONG` ends at 16:10); the others' at the last value before theirs.
  - They have no volume in intraday rows, so **a row in the lunch break or after the close is no
    candle** (`Schedule::is_after_close`). Yahoo stamps
    rows into the lunch break, a value of the session's last seconds and then the same again
    (`^N225` at 11:30, where it still moves, and at 11:35; `^HSI` from 12:00 to 12:05), and one at
    the close of the newest day. On Hong Kong's half days (24 and 31 December, the eve of the Lunar
    New Year) the auction after 12:00 is left out with them: the last candle of 2026-12-24 closes at
    22675.45, the day at 22697.41.
  - The daily rows carry a figure for volume, which is the exchange's, not the index's: none is
    drawn.
  - Yahoo's days are right on the half days as well.
  - A script's `session.*` run round the clock on these and on Taiwan's shares, in the exchange's
    time zone (#1789).
  - Tokyo's close moved from 15:00 to 15:30 on 5 November 2024, further back than Yahoo's intraday
    rows are asked for (59 days), so only today's hours are kept.
- **Asian markets left out**, all measured 2026-12-27:
  - **Tokyo's shares** (`.T`): the intraday rows lack the first minutes of most days at every
    length. The 1 and 5 minute rows mostly begin at 09:05 (`7203.T`, `6758.T`, `1306.T`), and of 38
    days of `7203.T`'s half hours the first open was not the day's on 28 (up to 2.6 % off), the high
    on 12, the low on 6.
  - **Hong Kong's shares** (`.HK`): intraday rows are whole but for the opening auction (and the
    closing one's volume on 12 of 39 days), but the daily row of most half days is one price with no
    volume (`0700.HK` 2026-12-24: 358.8 four times, where it traded from 355.8 to
    361.6 and closed at 359), and stays so: `0005.HK` has eleven since 2020. Half hours and hours do
    not reach back to repair them.
  - **Korea** (`.KS`, `.KQ`, `^KS11`): the intraday rows stop at 15:00, the exchange at 15:30.
- **Delay in Asia**: Yahoo's list of exchanges (<https://help.yahoo.com/kb/SLN2310.html>) says 20
  minutes for Taiwan's two, 30 for the Nikkei indices and 15 for the Hang Seng ones. The quotes'
  `exchangeDataDelayedBy` was not read. Live checks:
  `live_yahoo_serves_taiwanese_shares_and_asian_indices` and, in Asian hours,
  `live_yahoo_asian_quotes_are_no_later_than_declared`.
- **Price steps abroad** (`market::price_rules`): the smallest step between two order prices grows
  with the price on many exchanges. `Listing::price_rules` names a listing's rule, `Bands` hold it,
  and `DataSource::price_step` answers with a `PriceStep`, whose `distance` is how far a number
  of steps leads from any price, over the edges of bands. All sources read 2026-12-27; every last
  price TradingView gave for these exchanges that day was on the step, but for 70 half steps in
  Toronto, which look like trades at the middle of bid and ask.

  | Listings | Step from each price | Source |
  | --- | --- | --- |
  | `.TO`, `.V` | 0.005, from 0.50 0.01 | [UMIR 6.1](https://www.ciro.ca/rules-and-enforcement/universal-market-integrity-rules/61-entry-orders-marketplace) |
  | `.SR` | 0.01, from 25 0.02, 50 0.05, 100 0.10, 250 0.20, 500 0.50 (all but debt, since 2025-06-29) | [Saudi Exchange](https://www.saudiexchange.sa/wps/portal/saudiexchange/rules-guidance/capital-market-overview?locale=en) |
  | `.TW`, `.TWO` shares | 0.01, from 10 0.05, 50 0.10, 100 0.50, 500 1, 1000 5; no last band from 2027-07-05 | [TWSE Article 62](https://twse-regulation.twse.com.tw/TW/law/DAT0201.aspx?FLCODE=FL007304), [TPEX Article 55](https://www.selaw.com.tw/Chinese/LawDetail/LawArticleReference?lawDataid=13022101) as of January 2021, its change [in the press](https://www.chinatimes.com/realtimenews/20261124001124-260410) |
  | `.TW`, `.TWO` ETFs, ETNs, real estate trusts | 0.01, from 50 0.05 | [TWSE](https://www.twse.com.tw/en/products/system/trading.html) |

  - A Taiwanese code says what it is. By the
    [code rules](https://www.twse.com.tw/staticFiles/announcement/announcement/1090007509-2.pdf)
    four digits are a share, a letter from A to W after them a preferred one, and `T` ends a real
    estate trust. By the exchanges' [list of securities](https://isin.twse.com.tw/isin/C_public.jsp?strMode=2)
    of 2026-12-27 every ETF begins with `00` and every ETN with `02`, six digits from `91` are
    depositary receipts alone, and `Z` with a digit is a preferred share (`2887Z1`). Any other code
    has no rule here.
  - The arrow keys move a selection by one distance, the steps at its first drawing.
  - From 2027-11-01 some Toronto shares also listed in the US may have half cents at any price, by a
    list CIRO publishes twice a year. A cent stays a valid price for them.
  - **Not known, so a share's cent as before**: Europe (RTS 11 goes by how often a share trades, and
    for ETFs only sets a lowest step), Vietnam (HOSE has bands, HNX and UPCOM 100 dong, and Vietcap's
    list names no exchange), India (not looked into), Colombia (no official table was found, and shares and ETFs differ on
    TradingView), Moscow (a step per security: `MINSTEP` of the board's `securities` table, which
    is not read).
  - **Only the arrow keys read it.** `syminfo.mintick` stays the one the candles are written in: it
    rounds a backtest's fills. TradingView's is the step at the last price (5 for `TWSE:2330` at
    2120). Paper orders keep `PaperInstrument::tick_size`.
- **Toronto listings** (Yahoo Finance only: `.TO` the TSX, `.V` TSX Venture, `yahoo_listing`) are
  shares and ETFs on `Grid::Toronto`: New York's hours, which are Toronto's, on the Toronto
  calendar (`session::Exchanges::Toronto`: its own holidays, and a half day on 24 December only).
  New York's grid would drop the afternoon of the Friday after US Thanksgiving, which Toronto
  trades in full (checked with `RY.TO`, 2026-12-10). Prices are Canadian dollars, US dollars for
  `-U` units (`DLR-U.TO`). No pre or post market, no fundamentals, events or options
  (`DataSource::is_us_stock`). A portfolio holds them in Canadian dollars
  ([Currencies](../portfolio-page.md#currencies)). Cboe Canada (`.NE`) is not offered.
- **National Stock Exchange of India** (Yahoo Finance only: `.NS` shares and ETFs, shown as `NSE`, a
  row of `yahoo_listing::LISTINGS`; the indices `^NSEI` and `^NSEBANK`, rows of
  `index::STOCK_INDICES` with `IndexHours::Abroad`). Rupees, weekdays 09:15 to 15:30 on India's clock
  (`schedule::NSE`, `bucket::KOLKATA_ZONE`, no holidays modeled). Measured 2026-12-25 on
  `RELIANCE.NS` and `^NSEI`: days are stamped at the open, intraday bars run from 09:15
  (`ZoneRules::intraday_from_ms`), the hour is native for the indices alone (a share's own carries
  no volume in the opening hour, so its hours are folded from half hours and reach 59 days; the last
  one is a quarter hour from 15:15), and
  every intraday answer ends a session with a flat row at 15:30, the official close, which is left
  out as TradingView leaves it out (`ClosingPrint::LeftOut`; compared 2026-12-25 on `NSE:RELIANCE`
  and `NSE:NIFTY`, whose hourly candles otherwise match Yahoo's). Index
  intraday bars have no volume, and none is drawn for them. Tickers may hold `&` (`M&M.NS`).
  `NSE:RELIANCE` reads as `RELIANCE.NS`, `NSE:NIFTY` and `NSE:BANKNIFTY` as the indices.
  TradingView's `_` for `&` or `-` reads too (`NSE:M_M`, `NSE:BAJAJ_AUTO`). A day's candle waits
  for its session to open (Yahoo sends one from the pre-open auction on), and the chart counts down
  to the bar's close within 09:15 to 15:30 ([chart canvas](../chart-canvas.md#countdown-to-bar-close)).
  **Not done**: BSE (`.BO`), other Indian indices, rupee portfolios. Yahoo's daily bars lack the Sunday Diwali session (8 November 2026)
  that its monthly ones and TradingView hold. Every intraday
  length also omits the first five minutes' volume, opening auction included (2m keeps some of it);
  daily volume has it. No delay seen at the open of 28 December
  2026.
- **Saudi Exchange listings** (Yahoo Finance only: `.SR`, shown as `TADAWUL`, a row of `yahoo_listing::LISTINGS`)
  are shares and funds priced in riyals on `Grid::Zoned(&RIYADH_ZONE)`, the Riyadh clock (UTC+3 all
  year, like Vietnam's and Moscow's). Measured 2026-12-15 on `2222.SR` and `1120.SR`: Yahoo says
  exchange `SAU`, `EQUITY`, `SAR`, regular session 10:00 to 15:00, no pre or post market; days are
  stamped 10:00 Riyadh and equal TradingView's daily bars to the share (`TADAWUL:2222`, volume
  8,952,668 on 2026-12-15); 1m, 5m and 30m exist, no bar outside 10:00 to 15:00. Four rules follow.
  (1) **The week is Sunday to Thursday**: `ZoneRules::week_starts_sunday`, so weeks open on Sunday,
  as TradingView's weekly bars do (the week of 2026-12-13 holds Sunday to Tuesday; Yahoo's own `1wk`
  opens on Monday and is not used: weeks fold from days). Friday and Saturday hold no bar.
  (2) **A day is the zone's midnight**, not the UTC date: `open_ms` takes the grid's bucket for a
  Zoned day. (3) **A flat, volumeless row is stamped at 15:00**, the close, in every intraday answer:
  `take_session_close_print` ends the session's last candle with it (its high, low and close; a daily
  close is the closing auction's, equal here to the last trade) and drops it where no candle precedes
  it. (4) **Hours** (`schedule::TADAWUL`) say when a quote is current, as a European fund's do; holidays
  (Eid, National and Founding Day) are not modelled and read as ordinary days. Search keeps
  `EQUITY`/`ETF` whose suffix is `.SR` and, once a `v7` quote says so, whose currency is `SAR`
  (`2222`, `aramco` and `Al Rajhi` find `2222.SR`, `2223.SR`, `1120.SR`). `TADAWUL:2222` reads as
  `2222.SR` (`venue::listed_ticker`). **Not done**: a portfolio cannot hold them (riyals are no
  `PortfolioCurrency`, as for Moscow — unlike Vietcap, whose dong converts: they would be valued as dollars), and 2h, 3h and 4h
  candles are cut from the Riyadh midnight (4h opens 08:00 and 12:00), not from the 10:00 open, which
  TradingView's intraday intervals (locked on the free plan for this delayed symbol, so unmeasured)
  may do. Live check: `cargo test -p degenview --lib service::wiring::live_tests::live_yahoo_serves_saudi_listings -- --ignored --nocapture`.
- **Colombian listings** (Yahoo Finance only: `.CL`, shown as `BVC`, a row of `yahoo_listing::LISTINGS`)
  are shares and funds priced in Colombian pesos on `Grid::Zoned(&BOGOTA_ZONE)`, the Bogotá clock
  (UTC-5 all year, no summer time). Measured 2026-12-17 on `ECOPETROL.CL` and `BVC.CL`: Yahoo says
  exchange `BVC`, `EQUITY`, `COP`, with no pre or post market. Yahoo's own metadata names
  `America/New_York` and stamps its bars on New York's daylight-saving clock (days at 14:30 UTC in
  December, 13:30 UTC in July), so daily stamps are mapped to their Bogotá date and intraday bars
  count from Bogotá midnight. Search keeps `EQUITY`/`ETF` whose suffix is `.CL` and, once a `v7`
  quote says so, whose currency is `COP`. `BVC:ECOPETROL` reads as `ECOPETROL.CL`
  (`venue::listed_ticker`). Hours (`schedule::BVC`) are weekdays 09:30 to 16:00 **New York** time: the exchange moves
  with US summer time, so in Bogotá it trades 08:30 to 15:00 from March to November (measured
  2026-12-18, `ECOPETROL.CL`'s first half hour: 09:30 on 4 March, 08:30 on 11 March, 15 July and
  30 October, 09:30 on 3 November). Holidays are not modelled; 2h, 3h and 4h candles are cut from Bogotá midnight. **Not done**: a
  portfolio cannot hold them (Colombian pesos are no `PortfolioCurrency`, as for Riyadh and Moscow).
  Live check: `cargo test -p degenview --lib service::wiring::live_tests::live_yahoo_serves_colombian_listings -- --ignored --nocapture`.
- Prediction-market lines: `degenview_market_core::market::line::window(timeframe)` (span and point spacing), read by
  `polymarket::pm_window` and `kalshi::kalshi_window`; the table above has the rules.

## Caches and live data

- `service::cache::fetch`: slow providers' candles in memory by `(source, symbol, timeframe)`
  (`cache::policy(source, timeframe)` lists them and TTLs: Binance only for a folded timeframe, where
  a series takes a dozen requests); refreshes a held series with only its last `TAIL_LIMIT`
  candles; concurrent requests for one series share one call. Add a provider to `policy` only if a
  whole fetch is slow; its `fetch_candles` must honour a small `Span::Latest` cheaply. `service::net::rate_limit`
  spaces CoinGecko and GeckoTerminal; `work_queue::submit_for` gives each its own worker; submit chart
  requests through it.
- `service::chart_series::store` keeps the older pages a chart or an alert paged back through, in memory
  by `(VenueSymbol, Timeframe)`, so a timeframe switch back (the chart drops its candles on reload)
  does not download them again. Only `chart_series::page` (reads, merges on a miss, takes the
  caller's cap) and `chart_series::fetch` (newest windows) feed it; never `service::fetch_candles`,
  or sparklines and `request.security` would evict useful series. Coverage comes only from answers:
  a page of the newest `M` candles before `E` is complete over `[first, E)` even when short; only
  an empty `Ok` page marks the start of history (venues cap short pages, so a short one proves
  nothing); never infer contiguity from candle spacing. An answer counts as of when the provider
  gave it (a candle held by `service::cache`, or a delayed market, was forming later than the clock
  says), and one whose closed opens differ from the held ones (a split) drops the series. Every venue
  states `VenueInfo::older_pages`: `Refetch` where its past can change (the user's data), a page can
  disagree with the newest window (Yahoo, `shortcut:` there) or it is already kept on this computer
  (Tiingo, a MetaTrader terminal that fills as asked); a formula follows its legs. Markets that
  cannot page back, errors and the forming candle are never kept either.
- Regenerable slow data persists in the OS cache directory, never the data directory, via
  `service::cache::disk`/`cache::lookup` (TTL, stale-while-revalidate, stale-on-error). Discard corrupt
  files. New caches join `cache::control::clear`; writes use `DiskCache::write(..., generation)` so an
  in-flight write cannot undo a clear. Tests use `cache::disk::testing::TempCache`; the global cache is
  disabled in tests.
- A stock's logo (Alpaca, Yahoo) is the first of two public ticker-keyed sets with a 200: Financial
  Modeling Prep's `image-stock` (ETFs, share classes, newer listings such as Anthropic's `ANT`: 41
  of 41 sampled tickers, 2026-12-02), then `nvstly/icons` (29 of them) in case it goes away. Neither
  has it: the monogram. A 404 or 410 is "none"; any other answer (a 403 too: it refuses, it does not say the ticker has none) or a network error is a
  failure, and a miss with a failure in it is retried after minutes, not cached for a day. A share
  class (`BRK.B`, `BRK-B`) is a ticker here (`is_stock_ticker`).
- `service::image::icon` keys by `"<source>:<ticker>"`, never chart id: static CDN (unthrottled HEAD), then
  rate-limited CoinGecko search, then a letter monogram.
- A perpetual on Binance, Bybit or Bitget may be of a stock, fund, commodity or currency under a
  coin's ticker (`CAT`, `ON`, `META`); only the venue's list says which. Its catalog keeps a
  `TraditionalAsset` (US ticker, name) per such market (`TraditionalListings`), read by the artwork
  (`icon::resolve`: the company's logo for a US ticker, else the monogram, never a coin's), the
  picker's names (`names::Directory`; unnamed until the list is had) and the taker flow. Such a
  market is looked up under its own id (`DataSource::may_be_traditional`), never its coin's.
  Binance says `underlyingType` `EQUITY` for US listings, Bybit `marketRegion`/`underlyingTicker`.
  Bitget only flags `isRwa`, gold tokens included, so `bitget/catalog.rs` hand-lists what is no US
  share. A new venue with such perpetuals implements `TraditionalListings`.
- A currency pair, a metal, oil or gas and a stock index have no logo anywhere. Their emblem
  (`degenview_market_core::market::emblem::of`) is worked out from the id alone: two flags, a metal's
  symbol, an index's number beside its country. `ui::kit::emblem` draws it, and `kit::cached_logo`,
  `kit::ticker_icon` and a snapshot's `cached_logo_image` ask for it before the icon cache. Flags are
  HatScripts/circle-flags (MIT) pinned to a commit (`icon::flag_url`), loaded through the image
  cache; a currency's flag is its code's first two letters, `eu` being filed as `european_union`
  (the set's `eu.svg` is a link). A new index goes in `emblem::INDICES`. A forex source's other
  markets (grains, bonds) are never looked up as coins.
- Use one `service::live::LiveFeed` per reader (a workspace, the alert market) and streamed source.
  The sockets are shared (`service/live/hub/mod.rs`): one connection set per venue and base
  interval for the union of the markets asked for, rebuilt when it changes (the old set serves until
  the new is up, so no gap). A venue that caps markets per connection splits them in `open` and says
  how in `CandleSockets::markets`, so a break is a gap for the markets on that connection only.
  Ask for the new feed before dropping the old, so a shared set is rebuilt once.
  Protocols live with the venues and return sessions to the shared transport.
  - MEXC spot uses binary protobuf (`mexc/protobuf.rs`, no dependency), with
    `spot@public.kline.v3.api.pb@<SYMBOL>@Min1`, 30 markets per connection, one topic per
    subscription and JSON `PING`. Gate.io `spot.candlesticks` and `spot.tickers` subscribe per
    market, using protocol pings. Bybit `kline.<interval>.<SYMBOL>` subscribes per topic and uses
    JSON `ping` via `Keepalive::Text`. A bad market can reject an entire Gate.io/Bybit request.
  - Bitget `candle<interval>` and `ticker` subscribe on one public socket (`instType` says spot
    or perpetual, so both tickers share it), 50 topics a message, with the text `ping`. An unknown
    market is refused alone. A candle push can hold the closed bar and the forming one: the last
    row is taken.
  - KuCoin uses its unified-account socket (`x-push-spot.kucoin.com`), which takes no token; the
    older one does, and drops a client that never pings. `kline` subscribes one market per message,
    JSON arrives in binary frames (`Frame::text`), protocol pings are answered. Watchlists follow
    the `1min` kline's close; no channel has 24h figures, so those are the polls'
    (`ticks_are_bare_trades`).
  - Bitvavo `candles` (`1m` to `1d`) and `ticker24h` subscribe per market,
    using protocol pings: one unknown market rejects its request. A `ticker24h` message carries
    every market that changed, so a `TickParser` answers a list.
  - Hyperliquid `candle` carries up to 1,000 markets on one connection, the ticker
    `activeAssetCtx` (spot answers `activeSpotAssetCtx`) one for up to 1,000 markets of both kinds;
    both ping `{"method":"ping"}` with `Keepalive::Text`. An address is allowed ten connections,
    thirty new in a minute: a workspace holds one per market kind and candle length, plus the
    shared ticker one, so many tabs on different lengths can still reach it. A candle subscription
    to a name it does not list **closes the connection** (the ticker one only answers an error), so
    a chart or overlay answered `ErrorKind::UnknownSymbol` is not streamed
    (`Chart::is_unlisted`). Weeks and months poll. REST quotes ask one question per dex
    (`metaAndAssetCtxs`) and one for spot; a market the whole list lacks is rejected, so it is not
    asked for again for ten minutes. The shared ticker socket changes what it carries on the open
    connection (`QuoteStream::change`, `ws::run_changing`): the symbol picker's highlight changes
    the set many times a minute, and a new connection each time would spend the thirty.
  - Kraken v2 `ohlc` subscribes with `snapshot:false` for all markets and uses server heartbeats
    and protocol pings. OKX `candle<bar>` uses the `/ws/v5/business` endpoint, one subscription for
    all markets and text `ping`/ `pong`. Binance streams the candle plan's base interval
    (e.g. `1m` for `22m`, `1M` for quarters and years).
  - A socket of prices, not candles, says so (`CandleStream::partial`, biquote): its klines go
    to `market::live::extend_live` instead of the fold below.
  - Charts and overlays keep their own `LiveFold` but share ticks. `LiveFold::apply` replaces or
    appends native bars and drops older ticks. For a fold it rebuilds the forming bucket from
    each base bar's latest running total using the common grid.
  - `service::fetch_klines_live` makes one extra request on a folded streamed series for
    `FoldPlan::newest_bucket`. `LiveFold::merge_fetched` merges those base bars with held ticks:
    higher volume wins, ties take the arrival, and a newer held bucket stays. Replace only the
    forming candle, preserving finished REST candles. With no base answer, use the held
    candle's open, range and volume and subtract the first tick's volume via `first_volume`.
  - Merge every REST answer through the fold, including when a tick arrived before the initial
    fetch. Reset when REST replaces the forming bucket or the series changes. A current-or-newer
    socket candle wins over REST only if delivered after the fetch began (`LiveMark::guard_for`);
    REST can update the forming bar once the socket goes quiet.

- `host::pine::alert_market` acquires live candles once per canonical market, timeframe and
  session. An active chart publishes its raw candles through `service::chart_series`; alerts
  reuse those candles and share its newest and older requests during handoff. A chartless series
  loads the usual newest page and pages to `history::SCRIPT_DEPTH` where the venue has history.
  One provider stream carries the required markets at each native candle length. On a disconnect,
  alert evaluation waits for REST to repair the missing interval. Dormant charts release their
  sockets before standalone evaluation streams the same topics.
- Chart scripts and alerts share `request.security` source candles through `SeriesCache`.
  Alias and chart-type ticker modifiers use the same raw series. The reach, chart span, interval,
  session and history depth still determine what a request sees. The last run holding a series
  releases its candles, and alert runs share backoff on a failed request.

- A chart whose last answer was `ErrorKind::Unsupported` shows it in the usual error slot and is not
  refreshed again (`Chart::refresh_due`) until its market or the timeframe changes, which fetch at
  once. An overlay market becomes `OverlayStatus::Blocked(text)` and is not retried either.
- `service::cache::patched` merges a tail into a held series by open time: the tail's copy of a candle
  wins and a held candle the tail skips stays. A tail that does not reach back to the series is
  fetched whole.
- `service::cache::fetch`: a failed tail refresh falls back to the whole fetch, except a rate limit,
  which is returned.
- Visible watchlists share one ticker socket per source whose venue has a `QuoteStream` (Coinbase: last
  trade, 24-hour open, volume, it has no candle channel; OKX: its `tickers` channel on `/ws/v5/public`; Kraken: its v2 `ticker`; Bybit: `tickers.<SYMBOL>`; Bitget: its `ticker` channel, perpetuals included; Gate.io: `spot.tickers`, with the price a day ago taken from its 24h change in percent; Hyperliquid: `activeAssetCtx`, for perpetuals and spot; Alpaca: its trades, see below). Kraken's REST ticker has only the UTC day's open (`o`), which is not a price a day ago, so its REST quote reports no change; the socket's rolling `change` gives it, and the engine keeps that reference (`stream_references`, `Config::stream_reference_ms`, 10 minutes) for a REST refresh of a streamed market whose socket went quiet. A market the socket never answered shows no change. Each venue's `quote_stream.rs` holds its
  protocol and `watchlist_quotes::quote_stream` the one socket the engine opens on it; the engine keeps per-source products, and REST fills a product the socket has
  not answered. A new socket is a `Session` plus a parser, never another copy of the connect/read/backoff loop.
- **Alpaca's stock ticker socket** (`crates/market/src/alpaca/quote_stream.rs`, `service::live::trades`): `wss://stream.data.alpaca.markets/v2/sip` on the paid plan and `v2/iex` on Basic, both real time. A plan found to be another changes `login_stamp`, which opens the socket anew. The connection authenticates with a JSON message (the saved keys, or the sign-in's access token under the literal `oauth` key) and then subscribes to trades, in that order on every reconnect (`QuoteStream::open`, `auth_message`); messages are JSON arrays of records, one trade each (`t`), and the parser skips the control records, and the trades whose conditions set no price in Alpaca's own bars (`sets_the_price`: odd lots, out-of-sequence, average-price and the like; the table is the market data FAQ's "How are bars aggregated?"). **One connection, owned by the trade hub, not by any reader.** The account has one IEX connection (measured 2026-12-01: a second answers 406 "connection limit exceeded") and the free plan carries 30 symbols, so a chart cannot open a socket of its own and the watchlist engine does not own one either: `service::live::trades::TradeHub` keeps one connection per `QuoteStream::named_only` source for the *union* of what its readers name (`TradeFeed::want`): the rows the sidebars have selected (`Want::Row`; the engine reports them from the loop, `Engine::set_focus` still says which) and every open intraday stock chart's market (`Want::FocusedChart` for a workspace's focused chart, `Want::Chart` for the others; see below). A market several readers want is subscribed once and each reader is handed its trades (an inbox per reader, newest 4,096 kept; `drain`). When the union changes the hub moves the open connection (`Line::retarget` → `QuoteStream::change`: `subscribe` / `unsubscribe` messages in place, no reconnect), and only a venue that cannot change in place, or a changed login, gets a new connection: the old one is told to stop (`Line::begin_close`, never blocking) and kept in the source's `closing` list until it has really ended (`Line::ended`, `QuoteSocket::ended`: the socket's thread is gone), and nothing is dialled while one is in the list, because a connection that is still open makes the new one a 406. The hub checks the list every sync (100 ms), holds no lock while it waits, and gives up on a connection that has not ended after `Policy::closing_cap` (30 s, longer than the 8 s connect timeout), saying so once on stderr. The socket's own thread checks its shutdown flag right after its connect returns (`ws::run_session`), so a connection told to stop during its handshake never signs in. What a connection told to stop still says (a refusal, an acknowledgement, a break) is not heard: every connection the hub dials has an epoch (`Link`), and the hub bumps it when it stops one. The last reader leaving removes its wants; the next sync closes a connection nobody wants (a reader that comes straight back finds it still open). Like the candle hub, it reports a break as a gap *per market*, for the markets the connection really carried: `TradeFeed::take_gaps` names the markets of the reader that the venue had acknowledged, and a chart whose market broke fetches again before it trusts its candles (`series_gap_since_ms`). **Asked for is not carried.** A connection is *up* once it has sent its subscription (`Listener::link`, `ws::run_session`), which is before the venue accepts anything: a refused connection (406) is up for a moment on every retry, and carried nothing. What the connection carries is what Alpaca says it does: after every subscribe and unsubscribe it sends `{"T":"subscription","trades":[…]}`, the complete set, read through `QuoteStream::acknowledgements` and `Listener::acknowledged` into the source's `acked` (set semantics: each message replaces the set; a new connection starts empty). A break names `acked ∩ the reader's markets`, never what the hub asked for, so a persistent 406 makes no gap and an acknowledged connection that is cut does. A venue that says nothing is taken to carry what an up connection was asked for. Dialling reads the saved keys (a possible Keychain lookup), so `want` only records and the hub's own thread (`SYNC_EVERY`, 100 ms) opens, changes and closes: a chart starts streaming within a tenth of a second of its first frame, never on the frame. **The allowance**: the union is cut to `QuoteStream::symbol_allowance` (30 on Alpaca) in the order `Want` (selected rows first, then the focused chart, then the other charts, then the charts of tabs that are not shown), by name within one kind; a tab is shown when its workspace has renewed its wants lately: `ChartWorkspace::ui` is the only caller of `update_trade_feeds`, which calls `TradeFeed::want` every frame it draws (at least four a second), and a reader that has not renewed for `Policy::shown_within` (3 s) ranks its chart wants as `Want::Background` (a workspace in a second window that is drawn keeps renewing, so it counts as shown; a tab brought back is promoted again on its first frame and the next sync, 100 ms; the rows are never demoted). A hidden tab's markets stay subscribed while the plan has room; a market cut off is not streamed and keeps its poll (reported once on stderr, `DegenView: Alpaca (IEX) trade stream: N wanted market(s) are beyond the plan's allowance…`). An option contract is never subscribed (options are another stream). Alpaca's login is required (`QuoteStream::available`, keys or the sign-in): without one the source is polled as before, and signing in, saving, replacing or removing it reopens or closes the one connection without a restart (`QuoteStream::login_stamp`, read by the hub every sync; the quote loop's `LoginWatch` still reads it to refresh the engine's supplies). **A refusal is an event, not silence**: `QuoteStream::refusals` reads the venue's error messages as a typed `StreamRefusal` (`ConnectionLimit` for 406, `SymbolLimit` 405, `Login` 402/404, `NotSubscribed` 409; a 401 "not authenticated" is no refusal: it is the answer to the subscription the socket sends right behind its auth message, so it follows a refused auth (a 406 above all, measured 2026-12-15 in the real app, where it made the refusal flip between "in use elsewhere" and "login not accepted" and say both on every retry)), the hub reports a refusal on stderr when it first arrives or changes (`DegenView: Alpaca (IEX) trade stream: the account's one connection is in use elsewhere; rows and charts keep polling`; not user-facing text, so no `tr!`), keeps the last one until the venue says it carries everything asked for (the acknowledgement covers the union), a new connection is dialled or the login changes, so a retry does not repeat it, and a trade of another symbol does not hide it; it keeps its backoff retry; the rows and charts keep polling. **A subscription the venue does not take is asked for again.** While the connection is up, the markets asked for that the acknowledgement leaves out (Alpaca's 405 on a subscribe leaves the connection open and the symbol out) are subscribed again on the open connection (`Line::resubscribe`, `QuoteSocket::resubscribe`, `Changes::send`: it changes nothing a new connection asks for), per market, first after `Policy::resubscribe_first` (30 s), then twice as long each time up to `resubscribe_cap` (10 min), so a market Alpaca never accepts is not hammered; the pauses are forgotten when the connection goes down or the market is carried. Tests read it through `TradeHub::status`. Another tool of the account holding the connection is the usual cause. A silent socket is not reopened (`MAX_SILENCE` is a day: a shut market sends nothing, and the ping finds a dead connection). While a watchlist row is on the shared socket the quote loop drains its inbox every 50 ms (`FOCUSED_TICK`), else every 250 ms. A trade is the last price and nothing else (`polls_beside_its_stream`, `ticks_are_bare_trades`): the 5 s poll still answers for every visible Alpaca row and fills in the previous close, the volume and the extended-hours price. A trade carries no market state; whether the session is open is the exchange's own hours, as for any stock quote, not something the poll has to say first. Only the engine's selected rows feed the watchlist book: a chart's market that no sidebar has selected is streamed to its chart alone (the tab title and the rows of other lists keep the 5 s poll). Tests never reach the network from a workspace: the app's hub dials a silent connection under `cfg(test)`. `service/live/trades/tests.rs` (`mod fake_alpaca`, about 12 s) also runs the real hub, `QuoteSocket` and ws loop against a fake Alpaca server on 127.0.0.1 that allows one authenticated connection and answers a second with 406: in-place subscribe and unsubscribe, ten login changes with no 406, a cut connection resubscribing and naming its gap, a typed refusal that heals, the last reader closing the connection, the allowance cut, a server that always answers 406 (no gap, then a gap once a carried connection is cut), a server that rejects one symbol with 405 (asked again with growing pauses, a trade of another symbol hides nothing), a handshake seven seconds late during a login change (the replacement is not dialled, and the stopped connection never signs in), and a four-thread churn that never makes a second connection. The hub's own rules (gaps from acknowledgements, the pauses, a connection that ends late or never, the shown-tab rank, a stopped connection's late words) are tested on stand-in lines in the same file.
- **Stock charts from the trade socket**: a real-time intraday stock chart extends its newest candle from its market's trades (`ChartWorkspace::update_trade_feeds` says which markets, `apply_trades` applies them, `market::live::extend_live`): the range and close move, REST's open and volume stay. Every trade since the last frame counts, so a high and a low between two frames are not lost, and two trades of one millisecond (IEX stamps are cut to it) both count. The chart reads the shared socket directly: it does not need the watchlist, a selected row or an open sidebar, and nothing goes through `WatchlistQuoteBook`. Only a stock whose bar is real time (`DataSource::bars_are_real_time`; `Chart::follows_trades`): on Basic, Alpaca's IEX intraday bars inside the regular session (its extended and 23h bars are SIP, delayed there, and stay on the 5 s poll); on Algo Trader Plus, every intraday bar but the 24h session's. Never a 1D bar. An option contract is no stock — its bars count as real time whatever the length, and options are not streamed — and a crypto chart has its own socket or poll. A chart of a source with no shared trade socket (`service::streams_trades`: Yahoo) is untouched, a trade outside the session (`Grid::is_traded`) never extends a candle (the session grid counts the hour after the close into the last bucket of an hour or longer chart, `market::live::extend_live`), and a trade older than the newest one drawn is skipped (`Chart::last_trade_ms`; each trade is handed over once, so an equal stamp is another trade), as is one older than the fetch now out (`Chart::fetch_began_ms`), whose answer already holds it. Several charts of one market are one subscription. When the plan's allowance cuts the union, the focused chart of a shown workspace is kept before its other charts, and those before the charts of a tab that is not shown (`Want::Background`; see the socket bullet).
- **Polling a metered source.** Hyperliquid weighs every request against 1,200 a minute for the
  address: a candle request is 20, and one more for every sixty candles it answers.
  `DataSource::metered_poll` has charts and compared markets ask every 60 s while their socket
  delivered in the last 10 s and every 15 s otherwise (under paper trading's 30 s); the Pine preview,
  which has no socket, every 15 s; a failed fetch waits 45 s. A refresh asks a window of the few
  bars it wants (`hyperliquid/klines.rs`), looking six hours further only when that holds nothing.
- **Names told apart by case.** `kPEPE` is a market and `KPEPE` is none, so
  `SymbolGrammar::folds_case` is false for Hyperliquid and `DataSource::same_id` / `id_key` are how
  ids are compared (`InstrumentId::is_same_market`, the candle cache, live candle routing).
- **Polling a shut stock market.** From 20 minutes after a close (the market's delay and 5 minutes
  more where that is longer: 25 for Milan, 35 for Zurich) to the next open of the hours the
  chart shows (`DataSource::bars_are_settled`; a European listing's are `schedule::CENTRAL_EUROPE`'s
  09:00 to 17:30 Central European time) charts, compared markets and the
  Pine preview ask every 20 s (`SETTLED_POLL`) instead of every 5 s: 3 of the account's 200
  requests a minute per chart instead of 12. It must stay under paper trading's
  `QUOTE_MAX_AGE_MS` (30 s, which refuses an order) and `maximum_age_secs(Alpaca)` (45 s, which
  drops the price). A failed fetch retries at the normal pace.

## Watchlists

- `WatchlistStore` is authoritative: one ordered document row per list, flat instrument and section
  entries. Validate, persist in one transaction, then publish. Never overwrite a list that failed to
  decode. Favorites is the `isFavorites` list; Swift favorite rows import once.
- Identity is `InstrumentId::key()` (source + `canonical_symbol()`): Binance
  `BTC`/`btcusdt`/`BTC/USDT` are one market, as are Coinbase `ETH`/`ETH/USD`/`eth-usd`. Use the key,
  not the struct's derived `Eq`/`Hash`, for membership, flags, quote lookup and sync merging. Older
  spellings collapse and re-key on load. Chain is metadata; ticker text is not identity. CoinMarketCap
  portfolio cards are not instruments.
- Flags: global per market in `watchlist.flags`, synced by the Watchlists switch (not Preferences),
  merged per key; `sync::record::policy::category_of` / `merge_of` decide per setting key. Sort/filter is
  presentation-only, within sections, via `watchlist_layout`.
- Quotes are transient. `WatchlistQuoteCoordinator` merges demand by `InstrumentId`, batches per
  source, shares Coinbase's socket, backs off per source, fills `WatchlistQuoteBook`; never persists
  quotes or uses the alert quote path.
- A row of a market that a chart shows live, in any window, reads that chart's newest close: a quote
  is another request, taken at another moment, and the two read apart on a fast market. Each
  workspace publishes what its charts hold (`Chart::observation`, `publish_chart_prices` from
  `update_market_data`) as `ChartObservation`s in the `WatchlistQuoteBook`, and a row reads
  `WatchlistQuoteBook::get_at_chart`, which judges them by the clock when it is read
  (`model::watchlist::chart_price`, the only rules for it) and re-prices the quote
  (`WatchlistQuote::at_chart_price`). The change is counted from the quote's reference only while
  it is the price's (the previous close of the same trading day, or a window a current quote
  measured), else left blank. Nothing is published while the chart's bars may be late or another
  market's (`bars_are_real_time(symbol, timeframe)`: a Yahoo future's days at 1D and longer, which
  stay on the expiring month around a roll; `Chart::market_close`: another prediction outcome's
  candles standing in), and a reading is not present once the provider stopped giving it or the
  market is shut (the row keeps the official close). Age is counted from when the provider
  answered (`LiveCandles::age` for a series served from `service::cache`, read when the answer
  reaches the worker, not when a tab collects it), plus one poll so a series held for its whole
  window does not lapse before the poll that replaces it. An answer of before the open prices
  nothing after it (its newest bar may be the last session's). A prediction line's last point is
  stamped with when its ask was read (`replace_last_price`), so a line whose ask failed ends at its
  sample and prices nothing. That close is no length of a bar: read a series as a line with
  `market::line::is_points` (its oldest point), never from the newest point's close. The price's
  time on the row is the market time the answer reached (`market_time_ms`). A workspace that is dropped withdraws its readings, and one that has not published for
  `CHART_SEEN_MS` (a tab that is not on screen stops updating, so its last reading is old however
  fresh its own age reads) is not read: the row's quote is newer. Tabs read the same price
  (`TabBar`, through `get_at_chart`), and a changed reading bumps the book's revision so every
  window repaints. A cached quote's open/shut
  label is of its arrival: a chart price overrides a "closed" one, and paper trading asks
  `watchlist::quote::is_shut` again when it reads a snapshot. Only the sidebar: alerts and MCP quotes
  stay on the book's `last`, since they must work with no chart open. Read a chart's price through
  `market_close`, never `candles.last()`.
- A sidebar requests quotes only for market rows it draws (`WatchlistSidebarState::quote_demand`):
  not other lists, filtered-out rows, collapsed sections or portfolio cards. The highlighted row is
  always drawn, so Enter/Delete and the detail card never act on a hidden one.
- Sidebar demand is a lease (`set_sidebar_demand`, `SIDEBAR_LEASE_MS`): renewed each drawn frame,
  lapses 3 s after the last, so background tabs and hidden/covered windows stop polling. Closing the
  sidebar suspends it at once. The coordinator requests a repaint at half lease so an idle visible
  sidebar renews. Other owners (alerts, portfolio cards) use `set_demand`, which never lapses.
- Quote failures are `ProviderError`s, the same kinds as candles'. `ErrorKind::scope()` decides what
  the engine does: only a documented symbol-level answer (`UnknownSymbol`: a 400 from Binance, Alpaca or
  Oanda to a request that names markets, Coinbase 404, Kraken `EQuery:`) is `Scope::Symbol`, making the engine bisect for the bad symbol
  within `ISOLATION_BUDGET` requests per round; credential, region, endpoint and ban answers are
  `Scope::Source` and back off the whole source (a page it cannot isolate, or one whose every symbol
  was refused alone, is `Unisolated`). A rate limit stops the round's remaining requests. Providers
  return an `Outcome` (quotes, rejected, failed requests with symbols), so a failed page or product
  marks only its rows stale. The engine words a failure for the row's note and the source's health
  with `service::provider_message::quote_message`, which says what a missing key costs the quotes
  ("Add your Alpaca API key in Settings to see stock quotes") where `message` says what it costs
  the chart.
- Unrequested for `Config::idle_grace_ms` (10 min), a market is forgotten: quote, confirmation time,
  refusal, Coinbase bookkeeping, book entry. Resolved DEX networks (`chains`) stay. A returning market
  shows no old price until fetched.
- Store mutations return `Result<bool, WatchlistError>` (`Ok(false)` = nothing changed or written)
  and run on a copy of one list (`WatchlistStore::modify`), so a refused change leaves it intact; the
  workspace shows why (`report_watchlist`). Names: `Watchlist::validated` (whitespace collapsed, no
  control characters, `MAX_NAME_CHARS`). Limits `MAX_ENTRIES_PER_LIST` and `MAX_LISTS`, shared with
  the sync validator. `Watchlist::touch` stamps `updated_at_ms` on content edits (rows, names), not
  sort, column or collapse. Text import caps at `MAX_IMPORT_BYTES`/`MAX_IMPORT_LINES` and reports
  early stops; export name is `export_file_name(name)`.
- On load `WatchlistStore::repair` demotes a second Favorites list, re-ids repeated row ids,
  collapses repeated markets; nothing else is deleted.
- A stock saved by its ticker alone (a chart's star: charts carry no company; a typed or imported
  list; MCP) is shown as its company, not renamed. The workspace's `StockListings` book (the one
  that gives a stock chart its header company, per source and ticker: Alpaca's asset list, which
  needs the account's keys, or a Yahoo search, which needs none; retried after 5 minutes or at once when the Alpaca key's `KeyStamp` changes) is
  asked for every `WatchlistInstrument::is_named_by_ticker` row each frame (looked through at most
  every second), drawn sidebar or not, and `WatchlistStore::resolve_companies` sets
  `WatchlistInstrument::resolved_name`. That field is `#[serde(skip)]`: nothing is saved or synced,
  because a saved name would be an edit of the row and an edit beats another Mac's removal of it in
  the iCloud merge. Read names with `shown_name()`. A name a search or a person gave is never
  replaced or asked for. Not shared with `listed_asset_names`: a ticker means a different thing on a
  coin exchange.
- Selecting a row focuses or opens its market in that workspace; highlighting mirrors the focused
  chart.
- Rows chart the market's last month (`WatchlistDisplaySettings::shows_chart`, per list, on by
  default and for lists saved before it; Columns ▸ Show 1M Chart). Closes come from the app-wide
  `service::month_trends()` loader (30 calendar days of `1d` candles, fresh for 10 minutes),
  asked only for the rows the sidebar draws (`WatchlistSidebarState::trend_demand`), none when the
  chart is off. The panel's minimum width (`style::minimum_panel_width`) makes room for it.
- Rows lead with the company or asset name by default, or only the ticker symbol
  (`WatchlistDisplaySettings::symbol_display`, per list, persisted in the `watchlist.symbolDisplay`
  setting synced under Watchlists so older builds never strip it; Symbol Display ▸ Company Name /
  Ticker Symbol). Tickers come from each venue's display grammar (with `coin_index` for CoinGecko
  ids imported or starred without a ticker); prediction markets, option contracts and portfolio
  cards keep their regular titles.

## Paper-trading quotes

- Paper orders fill from chart prices, no own feed. `sync_paper_quotes` hands each rendered market
  chart's last close to `PaperHost`, panel open or not (closed: only instruments with a working order
  or position). Nothing fills while the app is quit/asleep or no chart for the instrument renders.
- A chart whose bars may be late or another contract's (`DataSource::bars_are_real_time`: Alpaca on
  SIP and Yahoo futures, 1D and longer) never prices an order with its close. `sync_paper_quotes` takes the real-time snapshot from
  the watchlist quote book instead (demand owner `paper_quote_owner`), and withholds the price
  while that snapshot is not current.
- Quote timestamp = candle arrival (`Chart::last_data_ms`), never read time. Prices older than
  `watchlist_quote::maximum_age_secs` are withheld; Alpaca prices outside US hours carry
  `is_market_open = false`, so an old close cannot fill.
- In replay the quote stays live; the ticket's reference follows the replay slice. Unresolved: should
  replay block paper orders?

## Alpaca sign-in

Alpaca is signed in to by **key id and secret** (Settings ▸ Market Data ▸ Alpaca ▸ API credentials) or by **Sign in with
Alpaca** (an OAuth token). The Settings page is two peer cards, `option_card` (sign-in open; "Use API keys" a `kit::disclosure::row` card,
closed by default, holding the steps, fields, Test, Remove and their status), with an "or" between them.
Code: `service::alpaca_sign_in` (the flow), `service::keychain::api_keys`
(`AlpacaSignInStore`, `alpaca_credentials_with`), `ui::settings::alpaca_sign_in` (the card).

- **The port** (`degenview_market::ports::credentials`): `Credentials::alpaca()` returns an
  `AlpacaAuth`, never a key pair. `AlpacaAuth::headers()` is what every Alpaca request sends
  (`APCA-API-KEY-ID` and `APCA-API-SECRET-KEY`, or `Authorization: Bearer`). A new Alpaca request calls
  `self.auth()?` and `.headers(&auth.headers())`; it never names a header.
- **Which one signs**: the sign-in while one is saved, else the keys, else the environment
  (`DEGENVIEW_ALPACA_KEY_ID`/`_SECRET_KEY`). The keys are never touched by a sign-in and come back when
  it is removed. The two items are separate in the Keychain (`credentials-v1`, `sign-in-v1` of
  `es.nico.degenview.alpaca`). `key_stamp(Alpaca)` combines both stores, so what waits for an Alpaca
  login (search, quotes, the stock shortcuts' source) sees either arrive or go.
- **Dividends and splits** (`degenview-fundamentals`, ≥ 0.1.2) take the same login: `SavedKeys::auth`
  (`service::fundamentals`) hands over `api_keys::alpaca_credentials()`, so the sign-in is used while
  one is saved, else the keys. Signing in or out calls `fundamentals::keys_changed`, so a card that
  failed for want of a login asks again. The crate sends the token to `data.alpaca.markets/v1/corporate-actions`
  (bearer on that endpoint is **not yet checked with a real token**) and to `/v2/assets` of the trading
  API, which confirms a security's company for filings (whether a data-scope token is allowed there is also
  unchecked: if not, filings still need keys).
- **Live trading** is not offered for Alpaca at all (`degenview-brokers` has Coinbase only). A token
  with trading scopes would be a change to the auth service's `scope` and Alpaca's disclosure.
- **The flow**: the app listens on `127.0.0.1:<port>`, opens `auth.degenview.app/alpaca/login/` with a
  PKCE-style challenge, takes the grant from `/callback?grant=&state=`, posts it with the verifier to
  `/alpaca/token/` and gets the token. The auth service is the `degenview/auth` repository: it holds the
  client secret, stores nothing and is the only part that knows it. `DEGENVIEW_AUTH_URL` points a
  development build at another copy.
- **Checked before saved**: the token is used for one bar of AAPL (`alpaca_test_sign_in`) first. A
  token Alpaca refuses on its market data API is reported and never replaces the keys.
- **Alpaca documents no refresh token, lifetime or revocation endpoint.** A token that stops working
  answers 401 like bad keys do (`ErrorKind::Unauthorized`, the "key is refused" message); the user signs
  out and in again. Revoking DegenView at Alpaca is the user's, in Alpaca Connect.
- **The disclosure** Alpaca Connect requires at the moment of connecting is shown in a dialog before the
  browser opens (`disclosure`). Its wording is Alpaca's: a test pins it.
- **Unverified**: that Alpaca's market data REST API (`data.alpaca.markets`) accepts the bearer token.
  Its docs say it does ("Authentication"), and the check above is what finds out for a given account.

## Network

Every HTTP agent is built by `service::net::agent` (`for_url`, or a `FollowingAgent` used through `get_for(url)`), and every WebSocket opens through `net::ws::connect` and passes its `Route` to `ws::Health::new`, so the user's proxy and DNS settings apply and a feed reconnects when they change. Never build a `ureq` agent or open a `TcpStream` anywhere else: a layout test fails. See [Network proxy](../network-proxy.md).

## Open interest (`_OI`)

`BTCUSDT.P_OI` on Binance and Bybit is the perpetual's open interest as a market of its own, as
TradingView writes it. The suffix is read by `grammar::perpetual` (`split_open_interest`,
`DataSource::open_interest_of`); what differs from the perpetual follows from that: no volume, no
orders, no socket (`DataSource::streams_symbol`), prices counted in the asset.

`crates/market/src/open_interest/` makes candles from samples of the open interest (a venue only
implements `Samples`: its history and its current reading), and answers the watchlist price and the
`_OI` search. Candles start at five minutes. Bybit's API has everything; Binance's keeps 30 days.

Older Binance history is in its public files (`binance::open_interest_files`:
`data.binance.vision/data/futures/um/daily/metrics`, a zip and its checksum a day, BTCUSDT from
September 2020, rows unsorted and some repeated). A file takes some 0.4 s, so:

- Only candles of an hour or longer use them: a day is kept as one row per hour (the range of its
  readings), about 4 MB for all of BTCUSDT instead of 60 MB. Charts under an hour, and lengths
  made from such candles (45m, 90m), end where the API does.

- Only a page of the past (`Span::Between`) reads them, 128 days and from a candle's opening, and
  the chart asks again. A chart's opening, a watchlist or an alert reads them only where the
  forming candle is longer than the API keeps (3M, 1Y).
- A day is read once. Its hours are in the candle archive (`<SYMBOL>_OI#files`), and that it was
  read, with how many rows the file had, in `#days`; a day without a file is remembered once it is too old to
  still be published. Sixteen such days in a row are the start of the contract.
- A file that cannot be read fails the answer, so the history has no hole; days read stay read.

TradingView takes readings several times a minute; the venues' histories hold one every five. So:

- Candles of the last 29 days are made from the five-minute history, older ones from a coarser
  history fine enough for their length.
- The forming candle also takes the current reading (`fapi/v1/openInterest`, Bybit's ticker), at
  most every ten seconds. The five-minute samples are kept in the candle archive
  (`ports::archive`), and of the readings one row for each five minutes with the range they
  reached, so a candle keeps its wicks after a relaunch. History pages are read side by side.
- Five-minute candles of the past have no wicks and cannot: there are only the readings at their two
  ends. TradingView's have them.
- Bybit's `openInterest` counts both sides, which is what TradingView charts;
  `singleOpenInterest` is half of it.

Adding a venue: implement `Samples`, list it in `open_interest_of` and in its grammar, give it its
lengths in `natives`.
