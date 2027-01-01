//! What the symbol picker asks the providers, and what it shows of the answers.
//!
//! One search asks every provider of the chosen scope at once, each on its provider's workers (so
//! rate-limited providers keep their lanes), and keeps each answer under `(query, provider)`.
//! Moving between scopes or venues therefore re-reads what was already fetched and asks only for
//! what is missing. The answers of the market tabs are merged by `service::discovery::rank`,
//! so "btc" lists every dollar market for BTC on every exchange before BTC priced in lira. A
//! prediction market has no pair to rank: its answers stay in provider order, each provider's own
//! order inside it.

use super::PickMode;
use super::lookup::Lookup;
use crate::i18n::{tr, tr_c};
use crate::service::discovery::coin_index::CoinIndex;
use crate::service::discovery::names::{self, Listed, Traditional};
use crate::service::discovery::rank;
use crate::service::discovery::trend::Fetch;
use crate::service::work_queue::{self, Pending};
use crate::service::{self};
use degenview_market::error::ProviderError;
use degenview_market::venue::search::NAME_SEPARATOR;
use degenview_market::venue::search::SearchResult;
use degenview_market_core::DataSource;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::contract::{self, ContractKind};
use degenview_market_core::market::crypto_cap;
use degenview_market_core::market::currency::is_dollar_quote;
use degenview_market_core::market::deriv;
use degenview_market_core::market::grammar;
use degenview_market_core::market::grammar::biquote::Class;
use degenview_market_core::market::grammar::dxfeed;
use degenview_market_core::market::index;
use degenview_market_core::market::metatrader::Kind;
use degenview_market_core::market::well_known;
use eframe::egui;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long the box waits after a keystroke before it asks.
const DEBOUNCE: Duration = Duration::from_millis(220);
/// Related markets listed under a market.
const RELATED_LIMIT: usize = 6;

/// The markets the picker lists, in the order the providers are asked (and so the order exchanges
/// that list the same market appear in).
pub const PROVIDERS: [DataSource; 31] = [
    DataSource::Binance,
    DataSource::Coinbase,
    DataSource::Okx,
    DataSource::Kraken,
    DataSource::Bybit,
    DataSource::Bitget,
    DataSource::KuCoin,
    DataSource::BingX,
    DataSource::Gate,
    DataSource::Mexc,
    DataSource::Bitvavo,
    DataSource::Bitstamp,
    DataSource::Bitpanda,
    DataSource::Robinhood,
    DataSource::Hyperliquid,
    // Figures of the whole crypto market, aggregated like CoinGecko's, not a market anything
    // trades on. A short list of what someone looks for, so it is asked before the pools and coins
    // of anyone's token that carry its names (they sit in one group of the venue menu).
    DataSource::CryptoCap,
    DataSource::DexScreener,
    DataSource::CoinGecko,
    DataSource::Alpaca,
    DataSource::Yahoo,
    // Shares the person's own Trader Workstation or IB Gateway lists; nothing when none runs.
    DataSource::Ibkr,
    DataSource::Vci,
    DataSource::Moex,
    // Tiingo's free plan serves every country; Oanda only the ones it opens accounts in.
    DataSource::Tiingo,
    DataSource::Oanda,
    // One key for the US markets, pairs and coins, which only exists once it is saved.
    DataSource::TwelveData,
    // One key for A-shares and indices, which only exists once it is saved.
    DataSource::Tonghuashun,
    // The public demo or the person's own account, listed while turned on.
    DataSource::DxFeed,
    // Indicative prices from third parties: listed after the venues markets trade on.
    DataSource::Biquote,
    // Indices Deriv generates itself, a market nowhere else.
    DataSource::Deriv,
    // The user's own broker, listed only while the app reads its terminal.
    DataSource::MetaTrader,
];

/// Whether the picker asks `source` on this computer: every provider, but a MetaTrader 5 terminal
/// and dxFeed only while turned on. Naming one (`MT5:`, `DXFEED:`) still asks, so that the answer
/// can say so.
fn offered(source: DataSource) -> bool {
    match source {
        DataSource::MetaTrader => crate::service::metatrader::bridge().settings().enabled,
        DataSource::DxFeed => crate::service::dxfeed::link().settings().enabled,
        _ => true,
    }
}

/// The prediction markets the Predictions tab asks, in the order their answers are listed.
pub const PREDICTION_PROVIDERS: [DataSource; 2] = [DataSource::Polymarket, DataSource::Kalshi];

/// Whether a market of `source` opens as a chart or a watchlist row: every provider's, and a
/// formula, which no provider lists.
pub fn opens_as_market(source: DataSource) -> bool {
    // A formula and the user's own series are no provider's, and open all the same.
    PROVIDERS.contains(&source) || matches!(source, DataSource::Formula | DataSource::Custom)
}

/// What the market tabs narrow the list to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scope {
    /// Crypto, stocks and forex together.
    All,
    /// The shares of US companies; the funds are on their own tab.
    Stocks,
    /// The exchange-traded funds of Alpaca and Yahoo (`SearchResult::etf`).
    Etfs,
    /// Stock market indices: Yahoo's, biquote's, and Oanda's and Tiingo's CFDs on them; and the
    /// crypto market caps and dominances.
    Indices,
    Crypto,
    /// Oanda's and Tiingo's forex, metals and index CFDs, Yahoo's currency pairs, and biquote's
    /// currencies and metals.
    Forex,
    /// Yahoo's own list of futures: gold, silver, oil, natural gas and more.
    Futures,
    /// The options on a US stock or ETF: the stock is chosen first, then a contract of it.
    Options,
    /// Polymarket and Kalshi: events with their choices.
    Predictions,
    /// CoinMarketCap's market-wide indices and the portfolio views. Nothing is searched.
    Dashboards,
    /// The markets of the user's watchlists. Nothing is searched.
    Watchlists,
}

impl Scope {
    pub const TABS: [Self; 11] = [
        Self::All,
        Self::Stocks,
        Self::Etfs,
        Self::Indices,
        Self::Crypto,
        Self::Forex,
        Self::Futures,
        Self::Options,
        Self::Predictions,
        Self::Dashboards,
        Self::Watchlists,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::All => tr!("All"),
            Self::Stocks => tr!("Stocks"),
            Self::Etfs => tr!("ETFs"),
            Self::Indices => tr!("Indices"),
            Self::Crypto => tr!("Crypto"),
            Self::Forex => tr!("Forex"),
            Self::Futures => tr!("Futures"),
            Self::Options => tr_c!("symbol picker tab", "Options"),
            Self::Predictions => tr!("Predictions"),
            Self::Dashboards => tr!("Dashboards"),
            Self::Watchlists => tr!("Watchlists"),
        }
    }

    pub fn includes(self, source: DataSource) -> bool {
        // biquote lists every kind of market but futures; [`Self::shows`] sorts them.
        if source == DataSource::Biquote {
            return !matches!(
                self,
                Self::Etfs | Self::Futures | Self::Options | Self::Predictions | Self::Dashboards
            );
        }
        // A terminal lists every kind of market too, and so does dxFeed.
        if matches!(source, DataSource::MetaTrader | DataSource::DxFeed) {
            return !matches!(self, Self::Options | Self::Predictions | Self::Dashboards);
        }
        // Twelve Data lists shares and funds, pairs and coins: everything but indices, futures and
        // options, which [`Self::shows`] sorts.
        if source == DataSource::TwelveData {
            return !matches!(
                self,
                Self::Indices
                    | Self::Futures
                    | Self::Options
                    | Self::Predictions
                    | Self::Dashboards
            );
        }
        // Tonghuashun lists A-shares, A-share indices, funds, futures and options: every tab but forex,
        // options and predictions.
        if source == DataSource::Tonghuashun {
            return !matches!(
                self,
                Self::Forex | Self::Options | Self::Predictions | Self::Dashboards
            );
        }
        match self {
            Self::All | Self::Watchlists => opens_as_market(source),
            Self::Stocks => source.lists_stocks(),
            Self::Etfs => source.trades_us_session(),
            Self::Indices => {
                source == DataSource::Yahoo
                    || source == DataSource::Vci
                    || source.is_forex()
                    || source == DataSource::CryptoCap
                    || source == DataSource::Deriv
            }
            Self::Forex => source.is_forex() || source == DataSource::Yahoo,
            Self::Futures => matches!(source, DataSource::Yahoo | DataSource::Vci),
            Self::Options => source.lists_options(),
            // The market caps are figures of the crypto market and are listed with it, as indices
            // too (an index and a market are different things to a tab, not to a provider).
            Self::Crypto => {
                PROVIDERS.contains(&source)
                    && !source.lists_stocks()
                    && !source.is_forex()
                    && source != DataSource::Deriv
            }
            Self::Predictions => PREDICTION_PROVIDERS.contains(&source),
            Self::Dashboards => source == DataSource::CoinMarketCap,
        }
    }

    /// Whether the tab lists `result`. A venue's markets are not all of one kind: Yahoo's indices
    /// are listed under Indices, its futures under Futures and its currency pairs under Forex, none
    /// among its stocks, and a forex source's currency pairs are no index.
    pub fn shows(self, result: &SearchResult) -> bool {
        if is_dxfeed_future(result) {
            return matches!(self, Self::All | Self::Watchlists | Self::Futures);
        }
        if let Some(class) = result.source.market_class(&result.full_symbol) {
            return match self {
                Self::All | Self::Watchlists => true,
                Self::Stocks => class == Class::Stock && !result.etf,
                Self::Etfs => (class == Class::Stock && result.etf) || class == Class::Fund,
                Self::Indices => class == Class::Index,
                Self::Crypto => class == Class::Crypto,
                Self::Forex => class == Class::Forex,
                Self::Futures => class == Class::Future,
                Self::Options => class == Class::Option,
                Self::Predictions | Self::Dashboards => false,
            };
        }
        if let Some(kind) = result.source.terminal_kind(&result.full_symbol) {
            return match self {
                Self::All | Self::Watchlists => true,
                Self::Stocks => kind == Kind::Stock,
                Self::Etfs => kind == Kind::Fund,
                Self::Indices => kind == Kind::Index,
                Self::Crypto => kind == Kind::Crypto,
                Self::Forex => matches!(kind, Kind::Forex | Kind::Commodity),
                Self::Futures => kind == Kind::Future,
                Self::Options | Self::Predictions | Self::Dashboards => false,
            };
        }
        self.includes(result.source)
            && match self {
                Self::Indices => result.source.is_index(&result.full_symbol),
                Self::Stocks => result.source.is_stock(&result.full_symbol) && !result.etf,
                Self::Etfs => result.source.is_stock(&result.full_symbol) && result.etf,
                // What the Options tab searches for is what a contract is on: a share or a fund.
                Self::Options => result.source.is_us_stock(&result.full_symbol),
                Self::Forex => {
                    result.source.is_forex() || is_contract_of(result, ContractKind::Currency)
                }
                Self::Futures => is_contract_of(result, ContractKind::Future),
                _ => true,
            }
    }

    /// Whether a formula typed in the box is read as one here.
    pub fn takes_formulas(self) -> bool {
        matches!(
            self,
            Self::All
                | Self::Stocks
                | Self::Etfs
                | Self::Indices
                | Self::Crypto
                | Self::Forex
                | Self::Futures
        )
    }

    /// Whether the tab asks the providers; the others read lists the picker already holds.
    pub fn searches(self) -> bool {
        !matches!(self, Self::Watchlists | Self::Dashboards)
    }

    /// The tabs a picker opened for `mode` offers, in order. Compare draws a market over a chart,
    /// which only a crypto or stock market can be; a watchlist's own markets are already one tap
    /// away in the sidebar it is adding to.
    pub fn tabs(mode: PickMode) -> Vec<Self> {
        Self::TABS
            .into_iter()
            .filter(|tab| match mode {
                PickMode::Compare => !matches!(tab, Self::Predictions | Self::Dashboards),
                PickMode::Script => {
                    !matches!(tab, Self::Predictions | Self::Dashboards | Self::Watchlists)
                }
                PickMode::Watchlist => *tab != Self::Watchlists,
                PickMode::Chart | PickMode::Add => true,
            })
            .collect()
    }

    /// The next tab of `mode`, for Tab.
    pub fn next(self, mode: PickMode) -> Self {
        let tabs = Self::tabs(mode);
        let at = tabs.iter().position(|tab| *tab == self).unwrap_or(0);
        tabs[(at + 1) % tabs.len()]
    }

    /// The venues the filter offers inside this scope.
    pub fn venues(self) -> Vec<DataSource> {
        PROVIDERS
            .into_iter()
            .chain(PREDICTION_PROVIDERS)
            .filter(|source| self.includes(*source) && offered(*source))
            .collect()
    }

    /// The text the search box asks for.
    pub fn placeholder(self) -> &'static str {
        match self {
            Self::Options => tr!("Search a US stock or ETF for its options"),
            Self::Predictions => tr!("Search markets (e.g. Bitcoin, Fed, election)"),
            Self::Dashboards => tr!("Filter sentiment charts and portfolio views"),
            Self::Watchlists => tr!("Filter your watchlists"),
            Self::All
            | Self::Stocks
            | Self::Etfs
            | Self::Indices
            | Self::Crypto
            | Self::Forex
            | Self::Futures => tr!("Search symbol…"),
        }
    }
}

/// The US indices Yahoo charts here: what the Indices tab lists first before anything is typed.
pub fn us_indices() -> Vec<SearchResult> {
    yahoo_indices("USD")
}

/// The Indian indices Yahoo charts here: what the Indices tab lists after the US ones.
pub fn indian_indices() -> Vec<SearchResult> {
    yahoo_indices("INR")
}

/// Yahoo's listed indices whose level is in `currency`.
fn yahoo_indices(currency: &str) -> Vec<SearchResult> {
    index::STOCK_INDICES
        .iter()
        .filter(|index| index.currency() == currency)
        .map(|index| {
            SearchResult::new(
                DataSource::Yahoo,
                format!("{}{NAME_SEPARATOR}{}", index.symbol, index.name),
                index.symbol,
            )
        })
        .collect()
}

/// Every crypto market cap and dominance: what the Indices tab lists after Yahoo's indices before
/// anything is typed.
pub fn crypto_caps() -> Vec<SearchResult> {
    crypto_cap::CRYPTO_CAPS
        .iter()
        .map(|cap| {
            SearchResult::new(
                DataSource::CryptoCap,
                format!("{}{NAME_SEPARATOR}{}", cap.symbol, cap.name),
                cap.symbol,
            )
        })
        .collect()
}

/// The headline Vietnamese indices Vietcap charts, which its listing does not carry: what the
/// Indices tab lists after the crypto market caps before anything is typed.
pub fn vietnam_indices() -> Vec<SearchResult> {
    grammar::vci::HEADLINE_INDICES
        .iter()
        .map(|(ticker, name)| {
            SearchResult::new(
                DataSource::Vci,
                format!("{}{NAME_SEPARATOR}{}", ticker, name),
                *ticker,
            )
        })
        .collect()
}

/// Every synthetic index Deriv generates: what the Indices tab lists last before anything is typed.
pub fn synthetic_indices() -> Vec<SearchResult> {
    deriv::SYNTHETIC_INDICES
        .iter()
        .map(|index| {
            SearchResult::new(
                DataSource::Deriv,
                format!("{}{NAME_SEPARATOR}{}", index.code, index.name),
                index.code,
            )
        })
        .collect()
}

/// Every future and currency pair charted here: what the Forex and Futures tabs list before
/// anything is typed and nothing has been picked yet.
pub fn contracts() -> Vec<SearchResult> {
    contract::CONTRACTS
        .iter()
        .map(|contract| {
            SearchResult::new(
                contract.source,
                format!("{}{NAME_SEPARATOR}{}", contract.symbol, contract.name),
                contract.symbol,
            )
        })
        .collect()
}

/// Every series of the user's own: what the filter on them lists before anything is typed.
pub fn own_series() -> Vec<SearchResult> {
    own_matching("")
}

/// The user's own series that `query` names: they are known here, so there is nothing to wait for.
pub fn own_matching(query: &str) -> Vec<SearchResult> {
    service::for_source(DataSource::Custom)
        .search()
        .known_tickers(query)
        .hits
}

/// Markets offered before anything is typed and nothing has been picked yet: the largest crypto
/// dollar pairs and the biggest US stocks ([`well_known`]).
pub fn popular() -> Vec<SearchResult> {
    let crypto = well_known::COINS.iter().map(|coin| {
        let symbol = format!("{}USDT", coin.ticker);
        SearchResult::new(DataSource::Binance, symbol.clone(), symbol).pair(coin.ticker, "USDT")
    });
    let source = crate::service::keychain::api_keys::stock_source();
    let stocks = well_known::STOCKS
        .iter()
        .chain(well_known::ETFS.iter())
        .map(|stock| SearchResult::new(source, stock.ticker, stock.ticker).fund(stock.etf));
    crypto.chain(stocks).collect()
}

/// What kind of market a provider lists, as the list's right-hand column says it.
pub fn market_kind(source: DataSource) -> &'static str {
    match source {
        DataSource::Alpaca
        | DataSource::Yahoo
        | DataSource::Ibkr
        | DataSource::Vci
        | DataSource::Moex
        | DataSource::DxFeed => {
            tr!("Stock")
        }
        DataSource::Oanda | DataSource::Tiingo | DataSource::Biquote => tr!("Forex"),
        DataSource::MetaTrader => tr!("Broker"),
        DataSource::Polymarket | DataSource::Kalshi => tr!("Prediction"),
        DataSource::CoinMarketCap | DataSource::CryptoCap => tr!("Index"),
        DataSource::Formula => tr!("Spread"),
        // Under the venue's name, "Custom".
        DataSource::Custom => tr!("Your data"),
        _ => tr!("Crypto"),
    }
}

/// Whether a hit is a stock market index, listed beside its source's other markets.
fn is_index(result: &SearchResult) -> bool {
    result.source.is_index(&result.full_symbol)
}

/// Whether a hit is one of dxFeed's futures, which its ids say with a leading slash.
fn is_dxfeed_future(result: &SearchResult) -> bool {
    result.source == DataSource::DxFeed && dxfeed::is_future(&result.full_symbol)
}

/// Whether `result` is a future (or a currency pair) of the fixed list.
fn is_contract_of(result: &SearchResult, kind: ContractKind) -> bool {
    result
        .source
        .contract(&result.full_symbol)
        .is_some_and(|contract| contract.kind == kind)
}

/// What a listed future or currency pair, or an option, says it is; `None` for any other
/// market.
fn contract_kind(result: &SearchResult) -> Option<&'static str> {
    if result.source.option(&result.full_symbol).is_some() {
        return Some(tr_c!("market kind", "Option"));
    }
    let contract = result.source.contract(&result.full_symbol)?;
    Some(match contract.kind {
        ContractKind::Future => tr!("Futures"),
        ContractKind::Currency => tr!("Forex"),
    })
}

/// [`market_kind`] of one hit: a perpetual, an index, a future and a currency pair say that they
/// are one.
pub fn hit_kind(result: &SearchResult) -> &'static str {
    match result.market() {
        Market::Perpetual => tr!("Perpetual"),
        Market::Spot if is_index(result) => tr!("Index"),
        Market::Spot if result.etf => tr!("ETF"),
        Market::Spot if is_dxfeed_future(result) => tr!("Futures"),
        Market::Spot => contract_kind(result).unwrap_or_else(|| {
            if let Some(kind) = result.source.terminal_kind(&result.full_symbol) {
                return terminal_hit_kind(kind);
            }
            match result.source.market_class(&result.full_symbol) {
                Some(Class::Stock) => tr!("Stock"),
                Some(Class::Crypto) => tr!("Crypto"),
                Some(Class::Forex) => tr!("Forex"),
                _ => market_kind(result.source),
            }
        }),
    }
}

/// What one of a terminal's markets is; a broker's others are contracts on a price.
fn terminal_hit_kind(kind: Kind) -> &'static str {
    match kind {
        Kind::Forex => tr!("Forex"),
        Kind::Crypto => tr!("Crypto"),
        Kind::Index => tr!("Index"),
        Kind::Stock => tr!("Stock"),
        Kind::Fund => tr!("ETF"),
        Kind::Future => tr!("Futures"),
        Kind::Commodity | Kind::Bond | Kind::Other => tr!("CFD"),
    }
}

/// The category a venue is listed under in the venue pull-down.
pub fn venue_group(source: DataSource) -> &'static str {
    match source {
        DataSource::Binance
        | DataSource::Coinbase
        | DataSource::Okx
        | DataSource::Kraken
        | DataSource::Bybit
        | DataSource::Bitget
        | DataSource::KuCoin
        | DataSource::BingX
        | DataSource::Gate
        | DataSource::Mexc
        | DataSource::Bitvavo
        | DataSource::Bitstamp
        | DataSource::Bitpanda
        | DataSource::Robinhood
        | DataSource::Hyperliquid => tr!("Crypto exchanges"),
        // CoinMarketCap's figures of the whole market are an aggregate as CoinGecko's coins are.
        DataSource::DexScreener | DataSource::CoinGecko | DataSource::CryptoCap => {
            tr!("DEX & aggregators")
        }
        DataSource::Alpaca
        | DataSource::Yahoo
        | DataSource::Ibkr
        | DataSource::Vci
        | DataSource::Moex
        | DataSource::Oanda
        | DataSource::Tiingo
        | DataSource::TwelveData
        | DataSource::Tonghuashun
        | DataSource::DxFeed
        | DataSource::Biquote
        | DataSource::MetaTrader => {
            tr!("Stocks & forex")
        }
        DataSource::Deriv => tr!("Synthetic indices"),
        DataSource::Polymarket | DataSource::Kalshi => tr!("Predictions"),
        DataSource::CoinMarketCap => tr!("Index"),
        DataSource::Formula => tr!("Formula"),
        DataSource::Custom => tr!("Your data"),
    }
}

/// How a market trades, for the "also trades as" column.
pub fn trading_kind(result: &SearchResult) -> &'static str {
    if result.market() == Market::Perpetual {
        return tr!("Perpetual");
    }
    if is_index(result) {
        return tr!("Index");
    }
    if let Some(kind) = contract_kind(result) {
        return kind;
    }
    if result.etf {
        return tr!("ETF");
    }
    match result.source {
        DataSource::Binance
        | DataSource::Coinbase
        | DataSource::Okx
        | DataSource::Kraken
        | DataSource::Bybit
        | DataSource::Bitget
        | DataSource::KuCoin
        | DataSource::BingX
        | DataSource::Gate
        | DataSource::Mexc
        | DataSource::Bitvavo
        | DataSource::Bitstamp
        | DataSource::Bitpanda
        | DataSource::Robinhood
        | DataSource::Hyperliquid => tr!("Spot"),
        DataSource::DexScreener => tr!("DEX"),
        DataSource::CoinGecko => tr!("Aggregate"),
        DataSource::Alpaca
        | DataSource::Yahoo
        | DataSource::Ibkr
        | DataSource::Vci
        | DataSource::Moex => {
            tr!("Stock")
        }
        DataSource::Biquote | DataSource::TwelveData | DataSource::DxFeed
            if result.source.market_class(&result.full_symbol) == Some(Class::Stock) =>
        {
            tr!("Stock")
        }
        DataSource::MetaTrader
            if result.source.terminal_kind(&result.full_symbol) == Some(Kind::Stock) =>
        {
            tr!("Stock")
        }
        _ => "",
    }
}

type Answer = Result<Vec<SearchResult>, ProviderError>;

/// Where the answers come from: the providers, or canned ones under test.
#[derive(Clone, Copy)]
pub struct Backend {
    pub search: fn(DataSource, &str) -> Result<Vec<SearchResult>, ProviderError>,
    /// What a provider whose search failed still knows to match.
    pub known: fn(DataSource, &str) -> Vec<SearchResult>,
    /// The other dollar markets of an asset.
    pub related: fn(&str) -> Vec<SearchResult>,
    /// The busiest prediction markets, for the Predictions tab while the box is empty.
    pub trending: fn(DataSource, usize) -> Result<Vec<SearchResult>, ProviderError>,
    /// The top coins, for the names of markets whose exchange lists none.
    pub coin_names: fn() -> Arc<CoinIndex>,
    /// The names the exchanges that publish them list.
    pub listed_names: fn() -> Arc<Listed>,
    /// The perpetuals that are not coins, so none is named as one.
    pub traditional: fn() -> Arc<Traditional>,
    /// The candles the preview's chart draws.
    pub candles: Fetch,
    /// The options on a stock.
    pub chain: super::options::Fetch,
}

impl Backend {
    pub const LIVE: Self = Self {
        search: service::search,
        known: service::known_matches,
        related: related_markets,
        trending: service::trending,
        coin_names: names::load_coins,
        listed_names: service::listed_asset_names,
        traditional: service::traditional_perpetuals,
        candles: service::glance_klines,
        chain: service::option_chain,
    };
}

/// The provider searches under way and finished.
pub struct SymbolSearch {
    answers: HashMap<(String, DataSource), Answer>,
    pending: HashMap<(String, DataSource), Pending<Answer>>,
    /// When the box last changed; the search starts once it has been still for `DEBOUNCE`.
    has_own: bool,
    edited: Option<Instant>,
    related: Related,
    backend: Backend,
}

impl Default for SymbolSearch {
    fn default() -> Self {
        Self::new(Backend::LIVE)
    }
}

/// What the list shows for one query.
pub struct Listing {
    /// Best first, narrowed to the scope and venue.
    pub results: Vec<SearchResult>,
    /// A provider is still answering.
    pub searching: bool,
    /// The providers that searched for it, whether or not they found anything, in the order they
    /// are asked. One without its key, or whose program is not running, is in `errors` instead.
    pub answered: Vec<DataSource>,
    /// Why a provider gave nothing, by provider.
    pub errors: Vec<(DataSource, ProviderError)>,
}

impl SymbolSearch {
    pub fn new(backend: Backend) -> Self {
        Self {
            answers: HashMap::new(),
            pending: HashMap::new(),
            has_own: false,
            edited: None,
            related: Related::new(backend),
            backend,
        }
    }

    /// Whether the user has series of their own to search with the providers.
    pub fn set_has_own(&mut self, has_own: bool) {
        self.has_own = has_own;
    }

    /// The next search starts without waiting (a pick of a scope, the first open).
    pub fn ask_now(&mut self) {
        self.edited = Some(Instant::now() - DEBOUNCE);
    }

    /// The box changed.
    pub fn edited(&mut self) {
        self.edited = Some(Instant::now());
    }

    /// Reads what arrived, starts the searches that are due and returns what to list.
    pub fn listing(&mut self, ctx: &egui::Context, lookup: &Lookup, scope: Scope) -> Listing {
        let answers = &mut self.answers;
        self.pending.retain(|slot, search| {
            let Some(answer) = search.poll_or(|| Err(ProviderError::interrupted(slot.1))) else {
                return true;
            };
            answers.insert(slot.clone(), answer);
            false
        });
        let key_of = |source| lookup.query_for(source).trim().to_lowercase();
        let venue = lookup.venue;
        // The user's own series are asked when there are any, or when they are asked for.
        let own = (self.has_own || venue == Some(DataSource::Custom)).then_some(DataSource::Custom);
        let sources: Vec<DataSource> = PROVIDERS
            .into_iter()
            .chain(PREDICTION_PROVIDERS)
            .chain(own)
            .filter(|source| scope.includes(*source))
            .filter(|source| match venue {
                Some(only) => only == *source,
                None => offered(*source),
            })
            .collect();
        if lookup.is_empty() || lookup.formula.is_some() {
            // A formula is read from the box, so no provider is asked about it.
            return Listing {
                results: lookup.formula_hit().into_iter().collect(),
                searching: false,
                answered: Vec::new(),
                errors: Vec::new(),
            };
        }
        if let Some(edited) = self.edited {
            let wait = DEBOUNCE.saturating_sub(edited.elapsed());
            if wait.is_zero() {
                self.edited = None;
                self.start(ctx, &sources, key_of);
            } else {
                ctx.request_repaint_after(wait);
            }
        }
        let mut groups = Vec::new();
        let mut answered = Vec::new();
        let mut errors = Vec::new();
        let mut searching = self.edited.is_some();
        for source in &sources {
            let slot = (key_of(*source), *source);
            match self.answers.get(&slot) {
                Some(Ok(results)) => {
                    answered.push(*source);
                    groups.push(
                        results
                            .iter()
                            .filter(|result| scope.shows(result))
                            .cloned()
                            .collect(),
                    );
                }
                Some(Err(error)) => {
                    errors.push((*source, error.clone()));
                    let known = (self.backend.known)(*source, &slot.0);
                    groups.push(known.into_iter().filter(|r| scope.shows(r)).collect());
                }
                None => searching = true,
            }
        }
        let mut results = if scope == Scope::Predictions {
            groups.concat()
        } else {
            rank::merge_ranked(groups, &lookup.query)
        };
        // A builder's market named whole is what was asked for: the same ticker elsewhere is not it.
        if results.iter().any(|result| lookup.names_dex_of(result)) {
            results.retain(|result| lookup.names_dex_of(result));
        }
        Listing {
            results,
            searching,
            answered,
            errors,
        }
    }

    /// Asks each provider that has neither answered nor been asked this query, on the workers
    /// of that provider.
    fn start(
        &mut self,
        ctx: &egui::Context,
        sources: &[DataSource],
        key_of: impl Fn(DataSource) -> String,
    ) {
        for source in sources {
            let slot = (key_of(*source), *source);
            if self.answers.contains_key(&slot) || self.pending.contains_key(&slot) {
                continue;
            }
            let source = *source;
            let search = self.backend.search;
            let query = slot.0.clone();
            let job =
                work_queue::start_search(source, Some(ctx.into()), move || search(source, &query));
            self.pending.insert(slot, job);
        }
    }

    /// The other markets that trade `of`'s asset in dollars, from the exchanges whose lists are
    /// held locally. `None` while they are being read; asks once per asset.
    pub fn related(&mut self, ctx: &egui::Context, of: &SearchResult) -> Option<Vec<SearchResult>> {
        self.related.get(ctx, of)
    }

    pub fn forget(&mut self) {
        *self = Self::new(self.backend);
    }
}

/// Related markets, fetched on a worker per asset and kept.
struct Related {
    lookup: fn(&str) -> Vec<SearchResult>,
    found: HashMap<String, Vec<SearchResult>>,
    asking: HashMap<String, Pending<Vec<SearchResult>>>,
}

impl Related {
    fn new(backend: Backend) -> Self {
        Self {
            lookup: backend.related,
            found: HashMap::new(),
            asking: HashMap::new(),
        }
    }

    fn get(&mut self, ctx: &egui::Context, of: &SearchResult) -> Option<Vec<SearchResult>> {
        let found = &mut self.found;
        self.asking.retain(|asset, lookup| {
            // A lookup that ended without an answer found nothing.
            let Some(answer) = lookup.poll_or(Vec::new) else {
                return true;
            };
            found.insert(asset.clone(), answer);
            false
        });
        // A share's ticker is often also a coin's (`C`, `F`, `T`), whose markets are not its own.
        let share = match of.source.market_class(&of.full_symbol) {
            Some(class) => class == Class::Stock,
            None => of.source.lists_stocks(),
        };
        if !PROVIDERS.contains(&of.source) || share || has_free_ticker(of) {
            return Some(Vec::new());
        }
        let asset = of.base_asset();
        if let Some(found) = self.found.get(&asset) {
            return Some(found.iter().filter(|hit| !same(hit, of)).cloned().collect());
        }
        if !self.asking.contains_key(&asset) {
            let lookup = self.lookup;
            let of = asset.clone();
            let job = work_queue::start(Some(ctx.into()), move || lookup(&of));
            self.asking.insert(asset, job);
        }
        None
    }
}

/// A market anyone may list under any ticker: a Hyperliquid spot pair or builder dex market. Its
/// ticker says nothing about what trades elsewhere under it (`TRUMP/USDC` there is not that coin).
fn has_free_ticker(market: &SearchResult) -> bool {
    market.source == DataSource::Hyperliquid
        && (market.market() == Market::Spot || market.source.is_builder_market(&market.full_symbol))
}

/// Whether `hit` is a dollar market of `asset`. A market naming no quote (a Hyperliquid
/// perpetual) is priced in what its venue prices in.
fn is_dollar_market_of(hit: &SearchResult, asset: &str) -> bool {
    let currency = || hit.source.price_currency(&hit.full_symbol);
    !has_free_ticker(hit)
        && hit.base_asset().eq_ignore_ascii_case(asset)
        && is_dollar_quote(&hit.quote.clone().unwrap_or_else(currency))
}

fn same(a: &SearchResult, b: &SearchResult) -> bool {
    a.source == b.source && a.full_symbol == b.full_symbol
}

/// Every dollar market of `asset` on the exchanges whose lists are held locally.
fn related_markets(asset: &str) -> Vec<SearchResult> {
    let groups: Vec<Vec<SearchResult>> = [
        DataSource::Binance,
        DataSource::Coinbase,
        DataSource::Okx,
        DataSource::Kraken,
        DataSource::Bybit,
        DataSource::Bitget,
        DataSource::KuCoin,
        DataSource::BingX,
        DataSource::Gate,
        DataSource::Mexc,
        DataSource::Bitvavo,
        DataSource::Bitstamp,
        DataSource::Bitpanda,
        DataSource::Robinhood,
        DataSource::Hyperliquid,
    ]
    .into_iter()
    .map(|source| {
        service::search(source, asset)
            .unwrap_or_default()
            .into_iter()
            .filter(|hit| is_dollar_market_of(hit, asset))
            .collect()
    })
    .collect();
    rank::merge_ranked(groups, asset)
        .into_iter()
        .take(RELATED_LIMIT + 1)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market::error::ErrorKind;

    #[test]
    fn the_scopes_cover_their_own_markets() {
        assert!(Scope::All.includes(DataSource::Binance));
        assert!(Scope::All.includes(DataSource::Alpaca));
        assert!(Scope::All.includes(DataSource::Oanda));
        assert!(Scope::Crypto.includes(DataSource::DexScreener));
        assert!(!Scope::Crypto.includes(DataSource::Alpaca));
        assert!(!Scope::Crypto.includes(DataSource::Oanda));
        assert!(Scope::Stocks.includes(DataSource::Alpaca));
        assert!(Scope::Indices.includes(DataSource::Yahoo));
        assert!(Scope::Indices.includes(DataSource::Oanda));
        assert!(!Scope::Indices.includes(DataSource::Alpaca));
        assert!(!Scope::Indices.includes(DataSource::Binance));
        assert!(!Scope::Stocks.includes(DataSource::Coinbase));
        assert!(Scope::Forex.includes(DataSource::Oanda));
        assert!(Scope::Forex.includes(DataSource::Tiingo));
        assert!(!Scope::Crypto.includes(DataSource::Tiingo));
        assert!(!Scope::Forex.includes(DataSource::Binance));
        // Its EUR/USD and GBP/USD are listed under Crypto, as TradingView lists them.
        assert!(Scope::Crypto.includes(DataSource::Bitstamp));
        assert!(!Scope::Forex.includes(DataSource::Bitstamp));
        assert!(Scope::Predictions.includes(DataSource::Polymarket));
        assert!(Scope::Predictions.includes(DataSource::Kalshi));
        assert!(!Scope::Predictions.includes(DataSource::Binance));
        assert!(Scope::Dashboards.includes(DataSource::CoinMarketCap));
        assert!(Scope::Watchlists.includes(DataSource::Coinbase));
        assert!(!Scope::Watchlists.searches());
        assert!(!Scope::Dashboards.searches());
        assert!(Scope::Predictions.searches());
        // Prediction markets and indices never leak into the tabs that list spot markets.
        for scope in [
            Scope::All,
            Scope::Stocks,
            Scope::Crypto,
            Scope::Forex,
            Scope::Watchlists,
        ] {
            assert!(!scope.includes(DataSource::Polymarket));
            assert!(!scope.includes(DataSource::Kalshi));
            assert!(!scope.includes(DataSource::CoinMarketCap));
        }
    }

    #[test]
    fn a_crypto_market_cap_is_an_index_in_the_tabs_of_crypto_and_indices_and_in_none_of_stocks() {
        let caps = crypto_caps();
        assert_eq!(caps.len(), crypto_cap::CRYPTO_CAPS.len());
        for cap in &caps {
            for (scope, shown) in [
                (Scope::All, true),
                (Scope::Indices, true),
                (Scope::Watchlists, true),
                (Scope::Crypto, true),
                (Scope::Stocks, false),
                (Scope::Forex, false),
                (Scope::Futures, false),
            ] {
                assert_eq!(scope.shows(cap), shown, "{} {scope:?}", cap.full_symbol);
            }
            assert_eq!(hit_kind(cap), tr!("Index"));
        }
        assert_eq!(caps[0].symbol, "TOTAL — Crypto Total Market Cap");
    }

    #[test]
    fn a_twelve_data_market_is_listed_under_the_tab_of_its_class() {
        let hit = |symbol: &str, etf: bool| {
            let mut result = SearchResult::new(DataSource::TwelveData, symbol, symbol);
            result.etf = etf;
            result
        };
        for (result, tabs, kind) in [
            (hit("AAPL", false), [Scope::Stocks], tr!("Stock")),
            (hit("SPY", true), [Scope::Etfs], tr!("ETF")),
            (hit("EUR/USD", false), [Scope::Forex], tr!("Forex")),
            (hit("XAU/USD", false), [Scope::Forex], tr!("Forex")),
            (hit("BTC/USD", false), [Scope::Crypto], tr!("Crypto")),
        ] {
            assert_eq!(hit_kind(&result), kind, "{}", result.full_symbol);
            for scope in Scope::TABS {
                let listed =
                    matches!(scope, Scope::All | Scope::Watchlists) || tabs.contains(&scope);
                assert_eq!(
                    scope.shows(&result) && scope.includes(DataSource::TwelveData),
                    listed,
                    "{} {scope:?}",
                    result.full_symbol
                );
            }
        }
    }

    #[test]
    fn an_interactive_brokers_share_is_a_stock_and_its_fund_an_etf() {
        let hit =
            |symbol: &str, etf: bool| SearchResult::new(DataSource::Ibkr, symbol, symbol).fund(etf);
        let (share, fund) = (hit("AAPL", false), hit("SPY", true));
        assert_eq!(hit_kind(&share), tr!("Stock"));
        assert_eq!(hit_kind(&fund), tr!("ETF"));
        assert!(Scope::Stocks.shows(&share) && !Scope::Etfs.shows(&share));
        assert!(Scope::Etfs.shows(&fund));
    }

    #[test]
    fn an_index_is_listed_under_indices_and_not_among_the_stocks() {
        let hit = |source, symbol: &str| SearchResult::new(source, symbol, symbol);
        let index = hit(DataSource::Yahoo, "^GSPC");
        let stock = hit(DataSource::Yahoo, "AAPL");
        let cfd = hit(DataSource::Oanda, "SPX500_USD");
        let pair = hit(DataSource::Oanda, "EUR_USD");
        for (result, indices, stocks) in [
            (&index, true, false),
            (&stock, false, true),
            (&cfd, true, false),
            (&pair, false, false),
        ] {
            assert_eq!(
                Scope::Indices.shows(result),
                indices,
                "{}",
                result.full_symbol
            );
            assert_eq!(
                Scope::Stocks.shows(result),
                stocks,
                "{}",
                result.full_symbol
            );
            assert!(Scope::All.shows(result), "{}", result.full_symbol);
        }
        // The Forex tab keeps the CFDs it always listed.
        assert!(Scope::Forex.shows(&cfd) && Scope::Forex.shows(&pair));
        assert_eq!(us_indices().len(), 11);
        assert_eq!(indian_indices().len(), 2);
        let mut listed = us_indices().into_iter().chain(indian_indices());
        assert!(listed.all(|hit| Scope::Indices.shows(&hit)));
        let synthetic = synthetic_indices();
        assert_eq!(synthetic.len(), 52);
        assert!(synthetic.iter().all(|hit| Scope::Indices.shows(hit)));
        assert!(synthetic.iter().all(|hit| !Scope::Crypto.shows(hit)));
    }

    #[test]
    fn a_mode_offers_only_the_tabs_it_can_use() {
        assert_eq!(Scope::tabs(PickMode::Chart), Scope::TABS);
        assert_eq!(Scope::tabs(PickMode::Add), Scope::TABS);
        // A market compared over a chart is a crypto, stock, forex, futures or option market.
        assert_eq!(
            Scope::tabs(PickMode::Compare),
            [
                Scope::All,
                Scope::Stocks,
                Scope::Etfs,
                Scope::Indices,
                Scope::Crypto,
                Scope::Forex,
                Scope::Futures,
                Scope::Options,
                Scope::Watchlists
            ]
        );
        // A watchlist's own markets are already in the sidebar being added to.
        assert!(!Scope::tabs(PickMode::Watchlist).contains(&Scope::Watchlists));
        assert_eq!(Scope::Crypto.next(PickMode::Compare), Scope::Forex);
        assert_eq!(Scope::Dashboards.next(PickMode::Watchlist), Scope::All);
    }

    #[test]
    fn tab_cycles_through_every_scope() {
        let mut scope = Scope::All;
        let mut seen = vec![scope];
        for _ in 0..Scope::TABS.len() {
            scope = scope.next(PickMode::Chart);
            seen.push(scope);
        }
        assert_eq!(seen.first(), seen.last());
        assert_eq!(seen.len(), Scope::TABS.len() + 1);
    }

    #[test]
    fn the_popular_stocks_open_on_yahoo_until_alpaca_keys_are_known_to_be_saved() {
        // Tests never see a saved key.
        let stocks: Vec<_> = popular()
            .into_iter()
            .filter(|hit| hit.source.trades_us_session())
            .collect();
        assert!(!stocks.is_empty());
        assert!(stocks.iter().all(|hit| hit.source == DataSource::Yahoo));
    }

    #[test]
    fn a_scope_offers_only_its_own_venues() {
        assert_eq!(
            Scope::Stocks.venues(),
            [
                DataSource::Alpaca,
                DataSource::Yahoo,
                DataSource::Ibkr,
                DataSource::Vci,
                DataSource::Moex,
                DataSource::TwelveData,
                DataSource::Tonghuashun,
                DataSource::Biquote
            ]
        );
        assert_eq!(
            Scope::Forex.venues(),
            [
                DataSource::Yahoo,
                DataSource::Tiingo,
                DataSource::Oanda,
                DataSource::TwelveData,
                DataSource::Biquote,
            ]
        );
        assert!(!Scope::Crypto.venues().contains(&DataSource::Alpaca));
        assert!(!Scope::Crypto.venues().contains(&DataSource::Oanda));
        assert!(!Scope::Crypto.venues().contains(&DataSource::Vci));
        assert!(!Scope::Crypto.venues().contains(&DataSource::Moex));
        assert!(!Scope::Crypto.venues().contains(&DataSource::Deriv));
        // The market caps are listed with the crypto market, in All and in Indices.
        assert!(Scope::Crypto.venues().contains(&DataSource::CryptoCap));
        assert!(Scope::All.venues().contains(&DataSource::CryptoCap));
        assert_eq!(
            Scope::Indices.venues(),
            [
                DataSource::CryptoCap,
                DataSource::Yahoo,
                DataSource::Vci,
                DataSource::Tiingo,
                DataSource::Oanda,
                DataSource::Tonghuashun,
                DataSource::Biquote,
                DataSource::Deriv,
            ]
        );
        // A terminal and dxFeed are offered nowhere while they are not turned on.
        assert_eq!(Scope::All.venues().len(), PROVIDERS.len() - 2);
        assert_eq!(Scope::Watchlists.venues().len(), PROVIDERS.len() - 2);
        assert_eq!(Scope::Predictions.venues(), PREDICTION_PROVIDERS);
    }

    #[test]
    fn a_terminals_market_is_listed_under_the_tab_of_its_kind() {
        use degenview_market_core::market::metatrader::{TerminalMarket, publish_markets};
        publish_markets(
            [
                ("TABSHARE".to_owned(), Kind::Stock),
                ("TABPAIR".to_owned(), Kind::Forex),
            ]
            .map(|(name, kind)| {
                (
                    name,
                    TerminalMarket {
                        kind,
                        ..TerminalMarket::default()
                    },
                )
            }),
        );
        let hit = |name: &str| SearchResult::new(DataSource::MetaTrader, name, name);
        assert!(Scope::Stocks.shows(&hit("TABSHARE")));
        assert!(!Scope::Forex.shows(&hit("TABSHARE")));
        assert!(Scope::Forex.shows(&hit("TABPAIR")));
        assert!(!Scope::Stocks.shows(&hit("TABPAIR")));
        assert!(Scope::All.shows(&hit("TABPAIR")));
    }

    #[test]
    #[ignore = "needs the network"]
    fn the_live_picker_lists_a_vietcap_share_for_its_ticker() {
        let ctx = egui::Context::default();
        let mut search = SymbolSearch::new(Backend::LIVE);
        search.edited();
        let lookup = Lookup::of("fpt", Scope::All, None);
        let mut listed = Vec::new();
        for _ in 0..100 {
            std::thread::sleep(std::time::Duration::from_millis(300));
            listed = search
                .listing(&ctx, &lookup, Scope::All)
                .results
                .into_iter()
                .map(|hit| (hit.source, hit.full_symbol))
                .collect::<Vec<_>>();
            if listed.iter().any(|(source, _)| *source == DataSource::Vci) {
                break;
            }
        }
        assert!(
            listed
                .iter()
                .any(|(source, symbol)| *source == DataSource::Vci && symbol == "FPT"),
            "{listed:?}"
        );
    }

    #[test]
    fn answers_are_listed_best_first_and_kept_per_scope() {
        let ctx = egui::Context::default();
        let mut search = SymbolSearch::default();
        let binance = vec![
            SearchResult::new(DataSource::Binance, "BTCTRY", "BTCTRY").pair("BTC", "TRY"),
            SearchResult::new(DataSource::Binance, "BTCUSDT", "BTCUSDT").pair("BTC", "USDT"),
        ];
        let share = vec![SearchResult::new(
            DataSource::Alpaca,
            "BTC — Grayscale Bitcoin Mini Trust",
            "BTC",
        )];
        for (source, results) in [(DataSource::Binance, binance), (DataSource::Alpaca, share)] {
            search.answers.insert(("btc".into(), source), Ok(results));
        }
        for source in [
            DataSource::Coinbase,
            DataSource::Okx,
            DataSource::Kraken,
            DataSource::Bybit,
            DataSource::Bitget,
            DataSource::KuCoin,
            DataSource::BingX,
            DataSource::Gate,
            DataSource::Mexc,
            DataSource::Bitvavo,
            DataSource::Bitstamp,
            DataSource::Bitpanda,
            DataSource::Robinhood,
            DataSource::Hyperliquid,
            DataSource::DexScreener,
            DataSource::CoinGecko,
            DataSource::Yahoo,
            DataSource::Ibkr,
            DataSource::Vci,
            DataSource::Moex,
            DataSource::Oanda,
            DataSource::Tiingo,
            DataSource::TwelveData,
            DataSource::Tonghuashun,
            DataSource::Biquote,
            DataSource::CryptoCap,
            DataSource::Deriv,
        ] {
            search
                .answers
                .insert(("btc".into(), source), Ok(Vec::new()));
        }
        let all = search.listing(&ctx, &Lookup::of("BTC", Scope::All, None), Scope::All);
        let names: Vec<&str> = all.results.iter().map(|r| r.symbol.as_str()).collect();
        assert_eq!(
            names,
            ["BTCUSDT", "BTC — Grayscale Bitcoin Mini Trust", "BTCTRY"]
        );
        assert!(!all.searching);

        let stocks = search.listing(&ctx, &Lookup::of("btc", Scope::Stocks, None), Scope::Stocks);
        assert_eq!(stocks.results.len(), 1);
        let venue = search.listing(
            &ctx,
            &Lookup::of("btc", Scope::All, Some(DataSource::Binance)),
            Scope::All,
        );
        assert_eq!(venue.results.len(), 2);
    }

    #[test]
    fn a_builders_market_typed_whole_is_the_one_listed() {
        let ctx = egui::Context::default();
        let mut search = SymbolSearch::default();
        let hit = |source, id: &str| SearchResult::new(source, id.to_owned(), id.to_owned());
        let lookup = Lookup::of("io:AAPL", Scope::All, Some(DataSource::Hyperliquid));
        for source in PROVIDERS {
            let (key, found) = match source {
                DataSource::Hyperliquid => ("io:aapl", vec![hit(source, "io:AAPL")]),
                DataSource::Alpaca => ("aapl", vec![hit(source, "AAPL")]),
                _ => ("aapl", Vec::new()),
            };
            search.answers.insert((key.into(), source), Ok(found));
        }
        let ids = |listing: Listing| -> Vec<String> {
            listing.results.into_iter().map(|r| r.full_symbol).collect()
        };
        assert_eq!(ids(search.listing(&ctx, &lookup, Scope::All)), ["io:AAPL"]);
        // No such builder's market: the symbol's matches elsewhere, as for any unknown prefix.
        search
            .answers
            .insert(("io:aapl".into(), DataSource::Hyperliquid), Ok(Vec::new()));
        let listing = search.listing(&ctx, &lookup, Scope::All);
        assert_eq!(lookup.unread_prefix(&listing.results), Some("IO"));
        assert_eq!(ids(listing), ["AAPL"]);
    }

    #[test]
    fn a_provider_that_has_not_answered_keeps_the_list_searching() {
        let ctx = egui::Context::default();
        let mut search = SymbolSearch::default();
        search
            .answers
            .insert(("eth".into(), DataSource::Binance), Ok(Vec::new()));
        let listing = search.listing(
            &ctx,
            &Lookup::of("eth", Scope::Crypto, Some(DataSource::Binance)),
            Scope::Crypto,
        );
        assert!(!listing.searching);
        let listing = search.listing(
            &ctx,
            &Lookup::of("eth", Scope::Crypto, Some(DataSource::Coinbase)),
            Scope::Crypto,
        );
        assert!(listing.searching);
    }

    #[test]
    fn a_refused_search_lists_what_is_known_and_still_says_it_failed() {
        let ctx = egui::Context::default();
        let mut search = SymbolSearch::default();
        search.answers.insert(
            ("dow".into(), DataSource::Yahoo),
            Err(ProviderError::new(
                DataSource::Yahoo,
                ErrorKind::RateLimited,
            )),
        );
        let yahoo = Some(DataSource::Yahoo);
        let lookup = Lookup::of("dow", Scope::Indices, yahoo);
        let indices = search.listing(&ctx, &lookup, Scope::Indices);
        let names: Vec<&str> = indices.results.iter().map(|r| &*r.full_symbol).collect();
        assert_eq!(names, ["^DJI"]);
        assert_eq!(indices.errors.len(), 1);

        // The stocks tab shows no index, so the failure is all there is to say.
        let lookup = Lookup::of("dow", Scope::Stocks, yahoo);
        let stocks = search.listing(&ctx, &lookup, Scope::Stocks);
        assert!(stocks.results.is_empty());
        assert_eq!(stocks.errors.len(), 1);
    }

    #[test]
    fn a_failing_provider_is_reported_while_the_others_answer() {
        let ctx = egui::Context::default();
        let mut search = SymbolSearch::default();
        search
            .answers
            .insert(("aapl".into(), DataSource::Yahoo), Ok(Vec::new()));
        search.answers.insert(
            ("aapl".into(), DataSource::Alpaca),
            Err(ProviderError::new(
                DataSource::Alpaca,
                ErrorKind::MissingKey,
            )),
        );
        let listing = search.listing(
            &ctx,
            &Lookup::of("aapl", Scope::Stocks, None),
            Scope::Stocks,
        );
        assert_eq!(listing.errors.len(), 1);
        // Only the one that did search is said to have: not the failed one, nor one still asked.
        assert_eq!(listing.answered, [DataSource::Yahoo]);
        assert!(listing.results.is_empty());
    }

    #[test]
    fn related_markets_leave_out_the_one_asked_about_and_other_assets() {
        let mut related = Related::new(Backend::LIVE);
        let ctx = egui::Context::default();
        let btc = SearchResult::new(DataSource::Binance, "BTCUSDT", "BTCUSDT").pair("BTC", "USDT");
        related.found.insert(
            "BTC".into(),
            vec![
                btc.clone(),
                SearchResult::new(DataSource::Coinbase, "BTC-USD", "BTC-USD").pair("BTC", "USD"),
            ],
        );
        let found = related.get(&ctx, &btc).expect("held");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].symbol, "BTC-USD");

        // A share is not the coin of its ticker, though that coin's markets are held.
        related.found.insert("C".into(), vec![btc.clone()]);
        let citigroup = SearchResult::new(DataSource::Biquote, "C", "C");
        assert_eq!(related.get(&ctx, &citigroup), Some(Vec::new()));

        for free in ["xyz:BTC", "@142"] {
            let market = SearchResult::new(DataSource::Hyperliquid, free, free);
            assert_eq!(related.get(&ctx, &market), Some(Vec::new()), "{free}");
        }
    }

    #[test]
    fn only_hyperliquids_own_perpetuals_are_related_to_a_coin() {
        let hyperliquid = |id: &str| SearchResult::new(DataSource::Hyperliquid, id, id);
        let related = |hit: SearchResult| is_dollar_market_of(&hit, "TRUMP");
        assert!(related(hyperliquid("TRUMP")));
        assert!(!related(hyperliquid("@9").pair("TRUMP", "USDC")));
        assert!(!related(hyperliquid("xyz:TRUMP")));
        assert!(related(
            SearchResult::new(DataSource::Binance, "TRUMPUSDT", "TRUMPUSDT").pair("TRUMP", "USDT")
        ));
    }

    /// Every market source the app can chart is offered in the symbol picker: a new source must be
    /// added to `PROVIDERS` or it will not show under "All venues".
    #[test]
    fn every_market_source_is_in_symbol_picker_providers() {
        let excluded = [
            DataSource::Polymarket,
            DataSource::Kalshi,
            DataSource::CoinMarketCap,
            DataSource::Formula,
            DataSource::Custom,
        ];
        for source in DataSource::ALL {
            if !excluded.contains(&source) {
                assert!(
                    PROVIDERS.contains(&source),
                    "{source:?} missing from symbol_picker PROVIDERS"
                );
            }
        }
    }
}
