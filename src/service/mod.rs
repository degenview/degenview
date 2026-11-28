pub mod alert;
pub mod annotation;
pub mod cache;
pub mod depth;
pub mod discovery;
pub mod editor_theme;
pub mod fx;
pub mod image;
pub mod keychain;
pub mod liquidation;
pub mod live;
pub mod llm;
pub mod market;
pub mod net;
pub mod notify;
pub mod portfolio;
pub mod provider_message;
pub mod snapshot;
pub mod sound;
pub mod stream;
pub mod system;
pub mod taker_flow;
pub mod tradingview;
pub mod update;
pub mod watchlist_quotes;
pub mod webhook;
pub(in crate::service) mod wiring;
pub mod work_queue;

pub use market::error::{ErrorKind, ProviderError};
pub use market::venue::candles::{CandleRequest, Span};

use crate::model::exchange::{Exchange, Market};
use crate::model::market::asset_name::AssetNames;
use crate::model::market::cmc::LatestReading;
use crate::model::market::oanda::OandaCredentials;
use crate::model::{DataSource, InstrumentId, Kline, Listing, PmSeries, Timeframe, VenueSymbol};
pub(crate) use market::candles::normalize;
use market::venue::Venue;
use market::venue::exchange::ExchangeVenue;
use market::venue::search::SymbolSearch;

/// A search hit on one provider: a display label, the provider's own id, and the
/// source it came from.
#[derive(Clone, Debug, PartialEq)]
pub struct SearchResult {
    /// The market as its exchange names it (`BTCUSDT`, `BTC-USD`, `PEPE/WETH`), or an equity's
    /// ticker and company (`AAPL — Apple Inc.`), or a prediction market's question.
    pub symbol: String,
    pub full_symbol: String,
    pub source: DataSource,
    pub price: Option<f64>,
    /// Prediction markets only: the event this choice belongs to and its artwork.
    pub event: Option<EventInfo>,
    /// The asset a pair trades, as the provider lists it, when the provider says. Binance's
    /// `BTCUSDT` and Coinbase's `BTC-USD` carry no separator, so a pair is never split by guessing.
    pub base: Option<String>,
    /// What the pair is priced in (`USDT`, `USD`).
    pub quote: Option<String>,
    /// What the provider calls the two sides (`Bitcoin`, `Tether`), when it says. Boxed, like an
    /// event's figures, to keep a hit small enough to be an enum's variant.
    pub names: Box<AssetNames>,
}

/// What separates an equity's ticker from its company name in [`SearchResult::symbol`].
pub const NAME_SEPARATOR: &str = " — ";

impl SearchResult {
    /// A hit with only its names; chain [`Self::pair`] for a market with a base and a quote.
    pub fn new(
        source: DataSource,
        symbol: impl Into<String>,
        full_symbol: impl Into<String>,
    ) -> Self {
        Self {
            symbol: symbol.into(),
            full_symbol: full_symbol.into(),
            source,
            price: None,
            event: None,
            base: None,
            quote: None,
            names: Box::default(),
        }
    }

    /// The provider's own names for the market's two sides.
    pub fn named(mut self, base: Option<&str>, quote: Option<&str>) -> Self {
        self.names = Box::new(AssetNames::new(base, quote));
        self
    }

    pub fn pair(mut self, base: impl Into<String>, quote: impl Into<String>) -> Self {
        self.base = Some(base.into());
        self.quote = Some(quote.into());
        self
    }

    /// Which of the source's markets the hit is.
    pub fn market(&self) -> Market {
        InstrumentId::new(self.source, self.full_symbol.as_str()).market()
    }

    /// The market's own name, without a company: `AAPL` for `AAPL — Apple Inc.`.
    pub fn ticker(&self) -> &str {
        self.symbol
            .split(NAME_SEPARATOR)
            .next()
            .unwrap_or(&self.symbol)
            .trim()
    }

    /// The company an equity belongs to, when the label carries one.
    pub fn company(&self) -> Option<&str> {
        let name = self.symbol.split_once(NAME_SEPARATOR)?.1.trim();
        (!name.is_empty()).then_some(name)
    }

    /// The asset the market trades: the provider's own base, else read out of the symbol.
    pub fn base_asset(&self) -> String {
        self.base.as_ref().map_or_else(
            || self.source.base_asset(&self.symbol),
            |base| base.to_uppercase(),
        )
    }

    /// What the market is priced in: the provider's own quote, else read out of the symbol.
    pub fn quote_asset(&self) -> Option<String> {
        self.quote
            .clone()
            .or_else(|| self.source.quote_asset(&self.symbol))
    }

    /// `BASE/QUOTE` for a pair, else the symbol: the label portfolios keep for a market.
    pub fn pair_label(&self) -> String {
        match (&self.base, &self.quote) {
            (Some(base), Some(quote)) => format!("{base}/{quote}"),
            _ => self.symbol.clone(),
        }
    }
}

/// The parent event of a prediction-market choice.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct EventInfo {
    pub title: String,
    pub image_url: Option<String>,
    /// The choices ticked to chart together, set on the pick the symbol picker builds from
    /// them; empty on a search hit.
    pub series: Vec<PmSeries>,
    /// Boxed: most hits are not events, and a hit is passed around by value.
    pub stats: Box<EventStats>,
}

/// What a provider says about an event beyond its choices, as far as it says it. Money is in whole
/// dollars (Kalshi's contracts settle at $1, so its counts stand for dollars).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct EventStats {
    /// Traded since the event opened.
    pub volume: Option<u64>,
    pub volume_24h: Option<u64>,
    pub liquidity: Option<u64>,
    pub open_interest: Option<u64>,
    /// When the event closes, in epoch milliseconds.
    pub ends_at_ms: Option<i64>,
    pub category: Option<String>,
    /// The provider's own description, usually how the event resolves.
    pub about: Option<String>,
}

impl EventStats {
    /// Whether the provider said anything at all.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// A provider's number (a JSON number or a numeric string) as whole dollars; `None` for anything
/// that is not a finite, non-negative figure.
pub(crate) fn whole_dollars(raw: &serde_json::Value) -> Option<u64> {
    let value = raw
        .as_f64()
        .or_else(|| raw.as_str().and_then(|text| text.parse().ok()))?;
    (value.is_finite() && value >= 0.0).then(|| value.round() as u64)
}

/// The venue behind `source`.
pub fn for_source(source: DataSource) -> &'static dyn Venue {
    wiring::venues().venue(source)
}

/// The venue of `exchange`, with its order book, liquidations and trades.
pub fn for_exchange(exchange: Exchange) -> &'static dyn ExchangeVenue {
    wiring::venues().exchange(exchange)
}

/// Every venue, in the order the pickers list them.
pub fn venues() -> impl Iterator<Item = &'static dyn Venue> {
    wiring::venues().all()
}

/// The listings whose forming candle a chart takes from a socket.
pub fn candle_stream_listings() -> impl Iterator<Item = Listing> {
    venues()
        .filter_map(Venue::candle_stream)
        .flat_map(|stream| stream.listings().iter().copied())
}

/// Whether candles older than the ones held can be had for `source` at `timeframe`, which
/// scrolling back past what a refresh brings needs: its venue serves older pages, and its history
/// goes on past one page of the candles it makes `timeframe` from.
pub fn pages_back(source: DataSource, timeframe: Timeframe) -> bool {
    for_source(source).candles().serves_ranges() && source.history_outlasts_a_page(timeframe)
}

/// Whether a chart of `listing` takes its forming candle from a socket: its venue streams candles
/// and follows that market.
pub fn streams_candles(listing: Listing) -> bool {
    for_source(listing.source)
        .candle_stream()
        .is_some_and(|stream| stream.listings().contains(&listing))
}

/// Whether the host of `source`'s provider keeps a schedule of its own for requests (one every few
/// seconds), so its charts are asked for less often.
pub fn is_paced(source: DataSource) -> bool {
    for_source(source).info().pace.is_some()
}

/// Settings ▸ Alpaca ▸ Test Connection, with the keys typed on the page.
pub fn alpaca_test_connection(key_id: &str, secret_key: &str) -> Result<(), ProviderError> {
    wiring::venues().alpaca.test_connection(key_id, secret_key)
}

/// Settings ▸ Oanda ▸ Test Connection, with the login typed on the page.
pub fn oanda_test_connection(login: &OandaCredentials) -> Result<(), ProviderError> {
    wiring::venues().oanda.test_connection(login)
}

/// Settings ▸ CoinMarketCap ▸ Test Connection, with the key saved (or in the environment).
pub fn cmc_test_connection() -> Result<(), ProviderError> {
    wiring::venues().cmc.test_connection()
}

/// The last reading fetched for a CoinMarketCap "Latest" chart, if any. Cheap enough to ask at
/// every frame: it reads what a fetch kept.
pub fn cmc_latest_reading(symbol: &str) -> Option<LatestReading> {
    wiring::venues().cmc.latest_reading(symbol)
}

/// The names the venues that publish them call the assets they list, from their day-long market
/// lists. Blocks.
pub fn listed_asset_names() -> std::sync::Arc<discovery::names::Listed> {
    discovery::names::listed(
        venues()
            .filter_map(Venue::asset_names)
            .flat_map(|names| names.fetch_asset_names()),
    )
}

/// The month every watchlist sidebar draws. One for the app, so tabs and windows showing the same
/// markets share their reads.
pub fn month_trends() -> &'static discovery::trend::TrendLoader {
    static MONTH: std::sync::LazyLock<discovery::trend::TrendLoader> =
        std::sync::LazyLock::new(|| {
            discovery::trend::TrendLoader::new(discovery::trend::MONTH_DAYS, fetch_klines)
        });
    &MONTH
}

/// The candles `request` names from the provider behind its symbol's source, oldest first. A
/// source folds finer candles for a length it lacks and answers `ErrorKind::Unsupported` when it
/// cannot reach it, never a nearby one. A source whose API takes no time range
/// (`Candles::Newest`) answers `ErrorKind::NoTimeRange` to any span but the newest.
pub fn fetch_candles(request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
    let source = request.symbol.source();
    let venue = for_source(source);
    let fetch = |request: &CandleRequest<'_>| venue.candles().fetch(request).map(normalize);
    let Span::Latest(limit) = request.span else {
        return fetch(request);
    };
    let symbol = request.symbol;
    let timeframe = request.timeframe;
    let tail = |limit: u32| fetch(&CandleRequest::latest(symbol, timeframe, limit as usize));
    match cache::policy(symbol.listing(), timeframe) {
        Some(policy) => cache::fetch(
            source,
            symbol.as_str(),
            timeframe,
            limit as u32,
            policy,
            tail,
        ),
        None => tail(limit as u32),
    }
}

/// The newest `limit` candles of the market `symbol` names on `source`: [`fetch_candles`] for a
/// caller that holds the market as text.
pub fn fetch_klines(
    source: DataSource,
    symbol: &str,
    timeframe: Timeframe,
    limit: u32,
) -> Result<Vec<Kline>, ProviderError> {
    fetch_candles(&CandleRequest::latest(
        &VenueSymbol::new(source, symbol),
        timeframe,
        limit as usize,
    ))
}

/// A chart's candles and, for a streamed source that folds its candles, the base candles the
/// newest of them is made of.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LiveCandles {
    pub candles: Vec<Kline>,
    /// The base candles of the newest candle's bucket, which a live feed's klines of the same
    /// length merge with bar by bar. Empty when the candles are native, the source has no feed or
    /// the request for them failed.
    pub bars: Vec<Kline>,
}

impl From<Vec<Kline>> for LiveCandles {
    fn from(candles: Vec<Kline>) -> Self {
        Self {
            candles,
            bars: Vec::new(),
        }
    }
}

/// [`fetch_klines`], and for a source that streams its candles and folds `timeframe` from finer
/// ones, one more small request for those candles of the newest bucket (one bucket's
/// worth, after the folded answer). A failed second request leaves `bars` empty: the candles are
/// still good.
pub fn fetch_klines_live(
    source: DataSource,
    symbol: &str,
    timeframe: Timeframe,
    limit: u32,
) -> Result<LiveCandles, ProviderError> {
    let symbol = VenueSymbol::new(source, symbol);
    let candles = fetch_candles(&CandleRequest::latest(&symbol, timeframe, limit as usize))?;
    let bars = symbol
        .listing()
        .plan(timeframe)
        .filter(|plan| !plan.is_native() && streams_candles(symbol.listing()))
        .and_then(|plan| {
            let base = fetch_candles(&CandleRequest::latest(
                &symbol,
                plan.base(),
                plan.per_target(),
            ))
            .ok()?;
            Some(plan.newest_bucket(&base))
        })
        .unwrap_or_default();
    Ok(LiveCandles { candles, bars })
}

/// How many choices of an event are fetched at once.
const CHOICE_FETCH_PARALLELISM: usize = 6;

/// Price history for each of `choices`, in order. A choice that fails to load comes back empty:
/// the chart draws whatever arrived.
pub fn fetch_choices(
    source: DataSource,
    choices: &[PmSeries],
    timeframe: Timeframe,
    limit: u32,
) -> Vec<(String, Vec<Kline>)> {
    let mut histories = Vec::with_capacity(choices.len());
    for batch in choices.chunks(CHOICE_FETCH_PARALLELISM) {
        std::thread::scope(|scope| {
            let handles: Vec<_> = batch
                .iter()
                .map(|choice| {
                    scope.spawn(|| {
                        fetch_klines(source, &choice.token_id, timeframe, limit).unwrap_or_default()
                    })
                })
                .collect();
            for (choice, handle) in batch.iter().zip(handles) {
                histories.push((choice.token_id.clone(), handle.join().unwrap_or_default()));
            }
        });
    }
    histories
}

/// Search one provider: its hits best first, as many as it keeps.
pub fn search(source: DataSource, query: &str) -> Result<Vec<SearchResult>, ProviderError> {
    search_in(for_source(source).search(), query)
}

/// What `venue` finds for `query`, in the order and as many as it says.
fn search_in(
    venue: &dyn SymbolSearch,
    query: &str,
) -> Result<Vec<SearchResult>, ProviderError> {
    Ok(discovery::rank::settle(venue.search_tickers(query)?))
}

/// Whether a provider can say which markets are busiest right now (Kalshi cannot).
pub fn supports_trending(source: DataSource) -> bool {
    for_source(source).trending().is_some()
}

/// The provider's busiest markets, or an empty list when it cannot say.
pub fn trending(source: DataSource, limit: usize) -> Result<Vec<SearchResult>, ProviderError> {
    for_source(source)
        .trending()
        .map_or(Ok(Vec::new()), |venue| venue.fetch_trending(limit))
}

/// Thin to at most `count` points by uniform stride, always keeping the newest one.
pub(crate) fn downsample(candles: &[Kline], count: usize) -> Vec<Kline> {
    if count == 0 || candles.len() <= count {
        return candles.to_vec();
    }
    if count == 1 {
        return candles.last().cloned().into_iter().collect();
    }
    let stride = (candles.len() - 1) as f64 / (count - 1) as f64;
    (0..count)
        .map(|i| {
            let index = (i as f64 * stride).round() as usize;
            candles[index.min(candles.len() - 1)].clone()
        })
        .collect()
}

/// Overlay the executable YES ask on the final sample so the chart's endpoint,
/// current-price line, and headline match the provider's market page.
pub(crate) fn replace_last_price(mut candles: Vec<Kline>, price: f64) -> Vec<Kline> {
    if price.is_finite()
        && (0.0..=1.0).contains(&price)
        && let Some(last) = candles.last_mut()
    {
        last.close = price;
        last.high = price;
        last.low = price;
    }
    candles
}
