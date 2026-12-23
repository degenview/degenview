//! The market and watchlist tools: symbol search, quotes, and watchlists.
//!
//! Search and quotes need no app state, so they run on the server's own threads: a provider
//! search on a blocking worker, and a quote through a short-lived demand on the app's quote feed
//! (`McpShared::lease_quotes`), released however the call ends. Watchlists are user data, so
//! they go through the bridge and run on the app thread like every other mutation.

use crate::mcp::bridge::{McpError, McpReply, REQUEST_TIMEOUT};
use crate::mcp::chart::control::parse_timeframe;
use crate::mcp::chart::tools::require_login;
use crate::mcp::market::{
    DEFAULT_FEAR_GREED_DAYS, FearGreedResult, MAX_EDIT_MARKETS, MAX_ENTRY_PAGE,
    MAX_FEAR_GREED_DAYS, MAX_QUOTE_MARKETS, QuoteInfo, QuotesResult, SearchSourceError,
    SymbolSearchResult, WatchlistChangeResult, WatchlistCommand, WatchlistDetail, WatchlistsResult,
    quote_info, source_id, symbol_hit,
};
use crate::mcp::state::ClientIdentity;
use crate::mcp::tools::{
    Caller, DegenViewMcp, McpSource, alpaca_configured, ctrader_configured, failure, invalid,
    oanda_configured, parse_id, unexpected, unless_abandoned,
};
use crate::model::mcp::Permission;
use crate::model::watchlist::WatchlistInstrument;
use crate::model::watchlist::quote::{Freshness, WatchlistQuote};
use crate::model::watchlist::text::market_item;
use crate::service::provider_message;
use crate::store::watchlist::{ListChanges, Place};
use degenview_market_core::{DataSource, InstrumentId};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::model::CallToolResult;
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::HashSet;
use std::time::{Duration, Instant};

pub const SEARCH_SYMBOLS: &str = "degenview_search_symbols";
pub const GET_QUOTES: &str = "degenview_get_quotes";
pub const GET_MARKET_CANDLES: &str = "degenview_get_market_candles";
pub const GET_FEAR_GREED: &str = "degenview_get_fear_greed";
pub const LIST_WATCHLISTS: &str = "degenview_list_watchlists";
pub const GET_WATCHLIST: &str = "degenview_get_watchlist";
pub const CREATE_WATCHLIST: &str = "degenview_create_watchlist";
pub const UPDATE_WATCHLIST: &str = "degenview_update_watchlist";
pub const DELETE_WATCHLIST: &str = "degenview_delete_watchlist";

/// Results per provider when the caller does not say.
const DEFAULT_SEARCH_LIMIT: usize = 10;
const MAX_SEARCH_LIMIT: usize = 25;
const MAX_QUERY_CHARS: usize = 64;
/// A whole search, across providers. The slowest provider decides, so this is the ceiling.
const SEARCH_DEADLINE: Duration = Duration::from_secs(20);
/// How long a quote request waits for prices when the caller does not say.
const DEFAULT_QUOTE_WAIT: Duration = Duration::from_secs(5);
const MAX_QUOTE_WAIT_SECS: u32 = 15;
const QUOTE_POLL: Duration = Duration::from_millis(100);
/// Entries a watchlist page holds when the caller does not say.
const DEFAULT_ENTRY_PAGE: usize = 100;

/// Providers searched when the caller names none: every one a market can be charted from.
const ALL_SOURCES: [McpSource; 28] = [
    McpSource::Binance,
    McpSource::Coinbase,
    McpSource::Okx,
    McpSource::Kraken,
    McpSource::Bybit,
    McpSource::Bitget,
    McpSource::Kucoin,
    McpSource::Bingx,
    McpSource::Gateio,
    McpSource::Mexc,
    McpSource::Bitvavo,
    McpSource::Bitstamp,
    McpSource::Bitpanda,
    McpSource::Robinhood,
    McpSource::Hyperliquid,
    McpSource::Coingecko,
    McpSource::Dexscreener,
    McpSource::Alpaca,
    McpSource::Yahoo,
    McpSource::Oanda,
    McpSource::Ctrader,
    McpSource::Tiingo,
    McpSource::TwelveData,
    McpSource::Biquote,
    McpSource::Deriv,
    McpSource::Vci,
    McpSource::Moex,
    McpSource::Cryptocap,
];

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MarketRef {
    /// The market data provider.
    pub source: McpSource,
    /// The provider's own symbol, as `degenview_search_symbols` returns it: `BTCUSDT` (binance;
    /// `BTCUSDT.P` is its USDⓈ-M perpetual, which has no 1s candles),
    /// `BTC-USD` (coinbase), `BTC-USDT` (okx), `BTC/USD` (kraken), `BTCUSDT` (bybit; `BTCUSDT.P` is its linear perpetual, `BTCUSD.P` its inverse one), `BTCUSDT` (bitget; `BTCUSDT.P` is its USDT perpetual), `BTCUSDT` (bingx; `BTCUSDT.P` is its USDT perpetual), `BTC_USDT` (gateio), `BTCUSDT` (mexc), `BTC-EUR` (bitvavo), `BTCUSD` (bitstamp), `BTC-USD` (robinhood), `BTC-EUR` (bitpanda), `AAPL`, `EUR/USD` or `BTC/USD` (twelvedata), `bitcoin` (coingecko), `chain/address` (dexscreener), `AAPL`
    /// (alpaca), `FPT` or `VNINDEX` (vci), `TOTAL` or `BTC.D` (cryptocap).
    #[schemars(length(min = 1, max = degenview_market_core::market::formula::MAX_BYTES))]
    pub symbol: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchSymbolsParams {
    /// What to look for: a ticker, a name or part of one (`btc`, `apple`).
    #[schemars(length(min = 1, max = 64))]
    pub query: String,
    /// Providers to search. Default: all of them. Alpaca (US stocks) needs a sign-in or API keys in Settings.
    #[schemars(length(min = 1, max = 5))]
    pub sources: Option<Vec<McpSource>>,
    /// Most results per provider, 1 to 25. Default 10.
    #[schemars(range(min = 1, max = 25))]
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetQuotesParams {
    /// The markets to price, up to 50.
    #[schemars(length(min = 1, max = 50))]
    pub markets: Vec<MarketRef>,
    /// How long to wait for prices that are not known yet, 0 to 15 seconds. Default 5.
    #[schemars(range(min = 0, max = 15))]
    pub wait_seconds: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MarketCandlesParams {
    /// The market data provider.
    pub source: McpSource,
    /// The provider's own symbol, as `degenview_search_symbols` returns it.
    #[schemars(length(min = 1, max = degenview_market_core::market::formula::MAX_BYTES))]
    pub symbol: String,
    /// The bar length: a count and a unit (s seconds, m minutes, h hours, D days, W weeks, M months, or 1Y),
    /// for example 15m, 4h, 1D, 2W, 3M.
    #[schemars(length(min = 1, max = 16))]
    pub timeframe: String,
    /// How many of the newest bars to return, 1 to 1000. Default 200. A provider may hold fewer.
    #[schemars(range(min = 1, max = 1000))]
    pub limit: Option<u32>,
}

/// Longest a provider fetch is waited for.
const CANDLE_DEADLINE: Duration = Duration::from_secs(30);

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FearGreedParams {
    /// Days of daily readings to return, 0 to 365. Default 30. 0 returns the current reading
    /// and its comparisons only.
    #[schemars(range(min = 0, max = 365))]
    pub days: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WatchlistIdParams {
    /// A `watchlist_id` from `degenview_list_watchlists`.
    #[schemars(length(min = 1, max = 20))]
    pub watchlist_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetWatchlistParams {
    /// A `watchlist_id` from `degenview_list_watchlists`.
    #[schemars(length(min = 1, max = 20))]
    pub watchlist_id: String,
    /// Entries to skip (sections count as entries). Default 0.
    pub offset: Option<u32>,
    /// Entries to return, 1 to 500. Default 100. With `include_quotes`, at most 50 of them may
    /// be markets.
    #[schemars(range(min = 1, max = 500))]
    pub limit: Option<u32>,
    /// Also read each market's price, 24-hour change and volume (needs the markets.read
    /// permission too). Waits up to `wait_seconds` for prices not known yet.
    pub include_quotes: Option<bool>,
    /// How long to wait for quotes, 0 to 15 seconds. Default 5.
    #[schemars(range(min = 0, max = 15))]
    pub wait_seconds: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateWatchlistParams {
    /// The list's name: up to 200 characters, no control characters.
    #[schemars(length(min = 1, max = 200))]
    pub name: String,
    /// Markets to put in it, up to 100.
    #[schemars(length(max = 100))]
    pub markets: Option<Vec<MarketRef>>,
}

/// A market to add, and where.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddMarket {
    /// The market data provider.
    pub source: McpSource,
    /// The provider's own symbol, as `degenview_search_symbols` returns it.
    #[schemars(length(min = 1, max = degenview_market_core::market::formula::MAX_BYTES))]
    pub symbol: String,
    /// The section to put it in: its id (a section entry's `entry_id`) or its title (case ignored), including
    /// one made by `add_sections` in the same call. Omit for the end of the list.
    #[schemars(length(min = 1, max = 200))]
    pub section: Option<String>,
}

/// A market to move to a section.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveMarket {
    pub source: McpSource,
    #[schemars(length(min = 1, max = degenview_market_core::market::formula::MAX_BYTES))]
    pub symbol: String,
    /// The section to move it to (its id or title). Omit to move it to the top of the
    /// list, ahead of every section.
    #[schemars(length(min = 1, max = 200))]
    pub section: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenameSection {
    /// The section: its id or its title.
    #[schemars(length(min = 1, max = 200))]
    pub section: String,
    /// Its new title, up to 200 characters.
    #[schemars(length(min = 1, max = 200))]
    pub title: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateWatchlistParams {
    /// A `watchlist_id` from `degenview_list_watchlists`.
    #[schemars(length(min = 1, max = 20))]
    pub watchlist_id: String,
    /// A new name.
    #[schemars(length(min = 1, max = 200))]
    pub rename: Option<String>,
    /// Sections to add, by title, at the end of the list (up to 20).
    #[schemars(length(max = 20))]
    pub add_sections: Option<Vec<String>>,
    /// Sections to rename (up to 20).
    #[schemars(length(max = 20))]
    pub rename_sections: Option<Vec<RenameSection>>,
    /// Markets to remove, up to 100. One not in the list is skipped.
    #[schemars(length(max = 100))]
    pub remove: Option<Vec<MarketRef>>,
    /// Markets already in the list to move to a section or the top, up to 100.
    #[schemars(length(max = 100))]
    pub move_markets: Option<Vec<MoveMarket>>,
    /// Markets to add, up to 100, each optionally into a section. One already in the list is
    /// skipped (it is not moved: use `move_markets`).
    #[schemars(length(max = 100))]
    pub add: Option<Vec<AddMarket>>,
    /// Sections to delete (up to 20), by id or title. Only the header goes: its markets
    /// stay, joining the section above or the top of the list.
    #[schemars(length(max = 20))]
    pub delete_sections: Option<Vec<String>>,
}

/// A section named in a request: 1 to 200 characters, no control characters.
fn clean_section(raw: &str) -> Result<String, CallToolResult> {
    let section = raw.trim();
    if section.is_empty() || section.chars().count() > 200 || section.chars().any(char::is_control)
    {
        return Err(invalid(
            "a section is a section_id or a title of 1 to 200 characters, without control characters",
        ));
    }
    Ok(section.to_owned())
}

fn clean_sections(
    raw: Option<&[String]>,
    most: usize,
    what: &str,
) -> Result<Vec<String>, CallToolResult> {
    let raw = raw.unwrap_or(&[]);
    if raw.len() > most {
        return Err(invalid(format!("give at most {most} {what}")));
    }
    raw.iter().map(|section| clean_section(section)).collect()
}

fn place_of(section: Option<&str>) -> Result<Place, CallToolResult> {
    section
        .map(|section| clean_section(section).map(Place::Section))
        .transpose()
        .map(Option::unwrap_or_default)
}

/// The change a tool call asks of a list, or the first argument that is wrong.
fn list_changes(params: &UpdateWatchlistParams) -> Result<ListChanges, CallToolResult> {
    let adds = params.add.as_deref().unwrap_or(&[]);
    let refs: Vec<MarketRef> = adds
        .iter()
        .map(|add| MarketRef {
            source: add.source,
            symbol: add.symbol.clone(),
        })
        .collect();
    let items = resolve_markets(&refs)?;
    // `resolve_markets` drops repeats, so pair each kept row with the place of its first mention.
    let mut add = Vec::new();
    for item in items {
        let key = item.instrument.key();
        let first = adds
            .iter()
            .find(|add| {
                market_item(add.source.data_source(), &add.symbol)
                    .is_ok_and(|candidate| candidate.instrument.key() == key)
            })
            .and_then(|add| add.section.as_deref());
        add.push((item, place_of(first)?));
    }
    let remove: Vec<InstrumentId> = resolve_markets(params.remove.as_deref().unwrap_or(&[]))?
        .into_iter()
        .map(|item| item.instrument)
        .collect();
    let moves_in = params.move_markets.as_deref().unwrap_or(&[]);
    let move_refs: Vec<MarketRef> = moves_in
        .iter()
        .map(|moved| MarketRef {
            source: moved.source,
            symbol: moved.symbol.clone(),
        })
        .collect();
    let mut moves = Vec::new();
    for (moved, item) in moves_in.iter().zip(
        move_refs
            .iter()
            .map(|reference| resolve_markets(std::slice::from_ref(reference))),
    ) {
        let instrument = item?
            .into_iter()
            .next()
            .map(|item| item.instrument)
            .ok_or_else(|| invalid("a market to move is missing"))?;
        let place = match moved.section.as_deref() {
            None => Place::Top,
            Some(section) => Place::Section(clean_section(section)?),
        };
        moves.push((instrument, place));
    }
    let rename_in = params.rename_sections.as_deref().unwrap_or(&[]);
    if rename_in.len() > 20 {
        return Err(invalid("give at most 20 rename_sections"));
    }
    let rename_sections = rename_in
        .iter()
        .map(|rename| {
            Ok((
                clean_section(&rename.section)?,
                clean_section(&rename.title)?,
            ))
        })
        .collect::<Result<Vec<_>, CallToolResult>>()?;
    let changes = ListChanges {
        rename: params.rename.clone(),
        add_sections: clean_sections(params.add_sections.as_deref(), 20, "add_sections")?,
        rename_sections,
        remove,
        moves,
        add,
        delete_sections: clean_sections(params.delete_sections.as_deref(), 20, "delete_sections")?,
    };
    if changes.rename.is_none()
        && changes.add_sections.is_empty()
        && changes.rename_sections.is_empty()
        && changes.remove.is_empty()
        && changes.moves.is_empty()
        && changes.add.is_empty()
        && changes.delete_sections.is_empty()
    {
        return Err(invalid(
            "give at least one of rename, add_sections, rename_sections, remove, move_markets, add, delete_sections",
        ));
    }
    let removing: HashSet<String> = changes.remove.iter().map(InstrumentId::key).collect();
    for (item, _) in &changes.add {
        if removing.contains(&item.instrument.key()) {
            return Err(invalid(format!(
                "{} is in both add and remove",
                item.instrument.key()
            )));
        }
    }
    for (instrument, _) in &changes.moves {
        if removing.contains(&instrument.key()) {
            return Err(invalid(format!(
                "{} is in both move_markets and remove",
                instrument.key()
            )));
        }
    }
    Ok(changes)
}

fn parse_watchlist_id(raw: &str) -> Result<u64, CallToolResult> {
    parse_id(raw, "watchlist_id", "degenview_list_watchlists")
}

/// The rows an add would make, one per distinct market (`InstrumentId::key` decides which are the
/// same), or the first market that is not shaped like one on its provider.
fn resolve_markets(refs: &[MarketRef]) -> Result<Vec<WatchlistInstrument>, CallToolResult> {
    if refs.len() > MAX_EDIT_MARKETS {
        return Err(invalid(format!(
            "give at most {MAX_EDIT_MARKETS} markets per call"
        )));
    }
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    for market in refs {
        let item = market_item(market.source.data_source(), &market.symbol).map_err(|reason| {
            invalid(format!(
                "{} {}: {reason}",
                source_id(market.source.data_source()),
                market.symbol
            ))
        })?;
        if seen.insert(item.instrument.key()) {
            items.push(item);
        }
    }
    Ok(items)
}

/// A quote that will not change by waiting longer: priced, or refused with a reason.
fn is_settled(quote: Option<&WatchlistQuote>) -> bool {
    quote.is_some_and(|quote| {
        quote.freshness.is_current()
            || quote.freshness == Freshness::Unsupported
            || quote.note.is_some()
    })
}

pub(in crate::mcp) fn quote_wait(seconds: Option<u32>) -> Result<Duration, CallToolResult> {
    match seconds {
        None => Ok(DEFAULT_QUOTE_WAIT),
        Some(seconds) if seconds <= MAX_QUOTE_WAIT_SECS => {
            Ok(Duration::from_secs(u64::from(seconds)))
        }
        Some(_) => Err(invalid(format!(
            "wait_seconds must be between 0 and {MAX_QUOTE_WAIT_SECS}"
        ))),
    }
}

fn clean_query(raw: &str) -> Result<String, CallToolResult> {
    let query = raw.trim();
    if query.is_empty() {
        return Err(invalid("query is empty"));
    }
    if query.chars().count() > MAX_QUERY_CHARS || query.chars().any(char::is_control) {
        return Err(invalid(format!(
            "query must be plain text of at most {MAX_QUERY_CHARS} characters"
        )));
    }
    Ok(query.to_owned())
}

/// Searches `sources` side by side. A provider that fails is reported on its own; the others
/// still answer.
fn search_all(
    search: &crate::mcp::state::MarketSearch,
    sources: &[McpSource],
    query: &str,
    alpaca_ready: bool,
    oanda_ready: bool,
    ctrader_ready: bool,
) -> Vec<(
    McpSource,
    Result<Vec<degenview_market::venue::search::SearchResult>, String>,
)> {
    std::thread::scope(|scope| {
        let handles: Vec<_> = sources
            .iter()
            .map(|source| {
                let source = *source;
                scope.spawn(move || {
                    let data = source.data_source();
                    if data == DataSource::Alpaca && !alpaca_ready {
                        return (
                            source,
                            Err("Alpaca needs a login: connect it in DegenView Settings > Alpaca"
                                .to_owned()),
                        );
                    }
                    if data == DataSource::Oanda && !oanda_ready {
                        return (
                            source,
                            Err("Oanda needs API credentials: add them in DegenView Settings > Oanda"
                                .to_owned()),
                        );
                    }
                    if data == DataSource::CTrader && !ctrader_ready {
                        return (
                            source,
                            Err(
                                "cTrader needs its bridge: add the bridge token in DegenView Settings > cTrader"
                                    .to_owned(),
                            ),
                        );
                    }
                    // MCP reports each source's failure as text, next to its own.
                    (
                        source,
                        search(data, query).map_err(|error| provider_message::message(&error)),
                    )
                })
            })
            .collect();
        handles
            .into_iter()
            .zip(sources)
            .map(|(handle, source)| {
                handle
                    .join()
                    .unwrap_or_else(|_| (*source, Err("The search failed".to_owned())))
            })
            .collect()
    })
}

#[tool_router(router = market_router, vis = "pub(in crate::mcp)")]
impl DegenViewMcp {
    #[tool(
        name = "degenview_search_symbols",
        description = "Search the market data providers for symbols by ticker or name. Returns, per hit, the `source` and `symbol` to pass to degenview_add_chart, degenview_get_quotes, degenview_create_price_alert and the watchlist tools, plus how the app labels it. Searches Binance, Coinbase, OKX, Kraken, Bybit, Bitget, KuCoin, Gate.io, MEXC, Bitvavo, Bitstamp, Robinhood, Hyperliquid, CoinGecko, DEXScreener, Yahoo Finance stocks, indices, futures and currency pairs, biquote (currencies, metals, indices, shares and coins; indicative prices), Deriv's synthetic indices (source `deriv`: `R_75` is Volatility 75 Index, `1HZ100V`, `BOOM1000`, `CRASH500`, `stpRNG`; codes are case-sensitive; no volume), the crypto market caps (source `cryptocap`: `TOTAL`, `TOTAL2`, `TOTAL3`, `BTC.D`, `ETH.D`, `USDT.D`; CoinMarketCap's unofficial website data) and (once connected) Alpaca stocks, Oanda and Tiingo forex, Twelve Data US stocks and ETFs, forex, metals and coins (`AAPL`, `EUR/USD`, `BTC/USD`) and Bitpanda Fusion crypto (`BTC-EUR`) side by side. Binance, Bybit and Bitget hits ending in `.P` (`BTCUSDT.P`) are perpetual futures, priced apart from the spot pair: linear (USDⓈ-M on Binance, USDT-margined on Bitget), except Bybit's `USD` ones (`BTCUSD.P`), which are inverse (coin-margined, volume in USD). Hyperliquid names are case-sensitive, as it lists them: perpetuals `BTC`, `kPEPE` and, on dexes others deploy, `xyz:SP500` (S&P 500); spot pairs `PURR/USDC` or numbered like `@107`; a provider that fails is reported in `source_errors` while the others still answer. Hits only prove the provider lists the market; ask degenview_get_quotes for a price.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn search_symbols(
        &self,
        Caller(client): Caller,
        Parameters(params): Parameters<SearchSymbolsParams>,
    ) -> Result<Json<SymbolSearchResult>, CallToolResult> {
        let query = clean_query(&params.query)?;
        let limit = params
            .limit
            .map_or(DEFAULT_SEARCH_LIMIT, |limit| limit as usize);
        if !(1..=MAX_SEARCH_LIMIT).contains(&limit) {
            return Err(invalid(format!(
                "limit must be between 1 and {MAX_SEARCH_LIMIT}"
            )));
        }
        let mut sources: Vec<McpSource> = Vec::new();
        // Naming no source searches the user's own data too, if the client may read it.
        let asked = params.sources.unwrap_or_else(|| {
            let mut all = ALL_SOURCES.to_vec();
            if crate::service::metatrader::bridge().settings().enabled {
                all.push(McpSource::Metatrader);
            }
            if self.shared.allows(&client.id, Permission::DataSourcesRead) {
                all.push(McpSource::Custom);
            }
            all
        });
        if asked.is_empty() {
            return Err(invalid(
                "sources is empty: name at least one provider or omit it",
            ));
        }
        for source in asked {
            if !sources.contains(&source) {
                sources.push(source);
            }
        }
        let Some(permit) = self.shared.try_search_job() else {
            return Err(failure(&McpError::ResourceLimit(
                "Too many searches are running; try again shortly".into(),
            )));
        };
        let alpaca_ready = !sources.contains(&McpSource::Alpaca) || alpaca_configured().await;
        let oanda_ready = !sources.contains(&McpSource::Oanda) || oanda_configured().await;
        let ctrader_ready = !sources.contains(&McpSource::Ctrader) || ctrader_configured().await;
        let search = self.shared.market_search();
        let worker = {
            let (query, sources) = (query.clone(), sources.clone());
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                search_all(
                    &search,
                    &sources,
                    &query,
                    alpaca_ready,
                    oanda_ready,
                    ctrader_ready,
                )
            })
        };
        let outcomes = match tokio::time::timeout(SEARCH_DEADLINE, worker).await {
            Ok(Ok(outcomes)) => outcomes,
            Ok(Err(_)) => {
                return Err(failure(&McpError::AppUnavailable(
                    "The search was interrupted".into(),
                )));
            }
            Err(_) => return Err(failure(&McpError::Timeout)),
        };
        if !self.shared.allows(&client.id, Permission::MarketsRead) {
            return Err(failure(&McpError::PermissionDenied(
                "This credential no longer has the required permission".into(),
            )));
        }
        if sources.contains(&McpSource::Custom) {
            self.still_allowed(&client, Permission::DataSourcesRead)?;
        }

        let (mut results, mut source_errors, mut truncated) = (Vec::new(), Vec::new(), false);
        for (source, outcome) in outcomes {
            let wanted = source.data_source();
            // A failed search is reported, beside what the source knows without asking.
            let hits = outcome.unwrap_or_else(|message| {
                source_errors.push(SearchSourceError {
                    source: source_id(wanted).to_owned(),
                    message: message.chars().take(300).collect(),
                });
                crate::service::known_matches(wanted, &query)
            });
            let mut hits: Vec<_> = hits
                .into_iter()
                .filter(|hit| hit.source == wanted && !hit.source.is_prediction_market())
                .collect();
            truncated |= hits.len() > limit;
            hits.truncate(limit);
            results.extend(hits.iter().map(symbol_hit));
        }
        Ok(Json(SymbolSearchResult {
            query,
            results,
            truncated,
            source_errors,
        }))
    }

    #[tool(
        name = "degenview_get_quotes",
        description = "Read the last price, 24-hour change (previous-close change for stocks) and volume of up to 50 markets, from the same live feed the app's watchlists use. A price that is not known yet is waited for up to `wait_seconds` (default 5); markets still unpriced are returned with status `unavailable` and counted in `pending`, so ask again. For a US stock (Yahoo Finance or Alpaca) whose regular session is shut, `extended_hours` holds the pre market, post market or overnight price (`session`, `price`, the change from the regular close, `as_of`) and `last` is the regular close. `status` is `live`, `stale`, `market_closed` (a stock outside US hours: the last price is the close), `unavailable` or `unsupported`; a `note` says why a provider gave nothing. Works for any market, not only ones on a chart or watchlist.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn get_quotes(
        &self,
        Caller(client): Caller,
        Parameters(params): Parameters<GetQuotesParams>,
    ) -> Result<Json<QuotesResult>, CallToolResult> {
        if params.markets.is_empty() || params.markets.len() > MAX_QUOTE_MARKETS {
            return Err(invalid(format!(
                "give between 1 and {MAX_QUOTE_MARKETS} markets"
            )));
        }
        let wait = quote_wait(params.wait_seconds)?;
        let markets: Vec<InstrumentId> = resolve_markets(&params.markets)?
            .into_iter()
            .map(|item| item.instrument)
            .collect();
        let (quotes, pending) = self.read_quotes(&client, markets, wait).await?;
        Ok(Json(QuotesResult { quotes, pending }))
    }

    #[tool(
        name = "degenview_get_market_candles",
        description = "Read the price candles of any market straight from its provider, with no chart needed: the newest `limit` bars (default 200, max 1000) at any timeframe (a count and unit: s seconds, m minutes, h hours, D days, W weeks, M months, or 1Y; e.g. 30s, 15m, 4h, 1D, 2W, 3M), oldest first, as rows under named `columns` (time, open, high, low, close, volume). The same bars a chart of that market would load, through the same provider calls and caches, so it can lag a live chart by a refresh. Slow providers (CoinGecko, DEXScreener) are rate limited and may take several seconds. Older history than the newest `limit` bars is not available here; open a chart and scroll back, or use degenview_get_candles on one. Volume is null where a provider reports none. For many markets at once use degenview_get_quotes.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn get_market_candles(
        &self,
        Caller(client): Caller,
        Parameters(params): Parameters<MarketCandlesParams>,
    ) -> Result<Json<crate::mcp::market::MarketCandlesResult>, CallToolResult> {
        use crate::mcp::chart::data::{CandleMeta, DEFAULT_CANDLES, MAX_CANDLES, candles_result};
        let limit = params.limit.map_or(DEFAULT_CANDLES, |limit| limit as usize);
        if !(1..=MAX_CANDLES).contains(&limit) {
            return Err(invalid(format!(
                "limit must be between 1 and {MAX_CANDLES}"
            )));
        }
        let timeframe = parse_timeframe(&params.timeframe)?;
        let source = params.source.data_source();
        let instrument = market_item(source, &params.symbol)
            .map_err(invalid)?
            .instrument;
        require_login(source).await?;
        let Some(permit) = self.shared.try_candle_job() else {
            return Err(failure(&McpError::ResourceLimit(
                "Too many candle requests are running; try again shortly".into(),
            )));
        };
        let fetch = self.shared.candle_fetch();
        let symbol = instrument.symbol.clone();
        let (job, receiver) = unless_abandoned(permit, move |_| {
            fetch(source, &symbol, timeframe, limit as u32)
        });
        // The chart's own lane for that provider, so a slow or rate-limited one queues here
        // exactly as it does for a chart.
        crate::service::work_queue::submit_for_market(source, &instrument.symbol, job);
        let candles = match tokio::time::timeout(CANDLE_DEADLINE, receiver).await {
            Ok(Ok(Ok(candles))) => candles,
            Ok(Ok(Err(error))) => {
                return Err(failure(&McpError::AppUnavailable(
                    provider_message::message(&error)
                        .chars()
                        .take(300)
                        .collect::<String>(),
                )));
            }
            Ok(Err(_)) => {
                return Err(failure(&McpError::AppUnavailable(
                    "The request was interrupted".into(),
                )));
            }
            Err(_) => return Err(failure(&McpError::Timeout)),
        };
        self.still_allowed(&client, Permission::MarketsRead)?;
        if source.reads_own_data(&instrument.symbol) {
            self.still_allowed(&client, Permission::DataSourcesRead)?;
        }
        let meta = CandleMeta {
            session: Default::default(),
            workspace_id: 0,
            chart_id: 0,
            instrument: instrument.clone(),
            timeframe: timeframe.label(),
            chart_type: crate::model::ChartType::Candles,
            older_supported: false,
            replay_ms: None,
            now_ms: crate::clock::now_ms(),
        };
        let result = candles_result(&meta, &candles, limit, None);
        let mut notes = result.notes;
        if candles.is_empty() {
            notes.push("The provider returned no candles for this market and timeframe.".into());
        }
        Ok(Json(crate::mcp::market::MarketCandlesResult {
            instrument: instrument.key(),
            source: source_id(source).to_owned(),
            symbol: instrument.symbol,
            timeframe: result.timeframe,
            columns: result.columns,
            count: result.count,
            range: result.range,
            summary: result.summary,
            last_bar_forming: result.last_bar_forming,
            bars: result.bars,
            notes,
        }))
    }

    #[tool(
        name = "degenview_get_fear_greed",
        description = "Read CoinMarketCap's Crypto Fear & Greed Index, the same figure as the app's CoinMarketCap gauge: the current value (0 extreme fear to 100 extreme greed), its classification (`extreme_fear`, `fear`, `neutral`, `greed`, `extreme_greed`), when it was taken, the readings a day, a week and a month earlier, and the daily readings of the last `days` days (default 30, max 365; 0 for none) oldest first as rows under `columns` (time, value) with their low, high and average. The index updates about once a day and responses are kept for an hour. Works without a CoinMarketCap API key at lower rate limits; a key saved in DegenView Settings is used when present. Not a price: it does not belong to any market, so pass no symbol.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn get_fear_greed(
        &self,
        Caller(client): Caller,
        Parameters(params): Parameters<FearGreedParams>,
    ) -> Result<Json<FearGreedResult>, CallToolResult> {
        let days = params.days.unwrap_or(DEFAULT_FEAR_GREED_DAYS);
        if days > MAX_FEAR_GREED_DAYS {
            return Err(invalid(format!(
                "days must be between 0 and {MAX_FEAR_GREED_DAYS}"
            )));
        }
        let Some(permit) = self.shared.try_candle_job() else {
            return Err(failure(&McpError::ResourceLimit(
                "Too many provider requests are running; try again shortly".into(),
            )));
        };
        let fetch = self.shared.fear_greed_fetch();
        let (job, receiver) = unless_abandoned(permit, move |_| fetch(true));
        // CoinMarketCap's own lane, so a rate-limited answer queues as it does for a chart.
        crate::service::work_queue::submit_for(DataSource::CoinMarketCap, job);
        let reading = match tokio::time::timeout(CANDLE_DEADLINE, receiver).await {
            Ok(Ok(Ok(found))) => found,
            Ok(Ok(Err(error))) => {
                return Err(failure(&McpError::AppUnavailable(
                    provider_message::message(&error)
                        .chars()
                        .take(300)
                        .collect::<String>(),
                )));
            }
            Ok(Err(_)) => {
                return Err(failure(&McpError::AppUnavailable(
                    "The request was interrupted".into(),
                )));
            }
            Err(_) => return Err(failure(&McpError::Timeout)),
        };
        self.still_allowed(&client, Permission::MarketsRead)?;
        Ok(Json(crate::mcp::market::fear_greed_result(&reading, days)))
    }

    #[tool(
        name = "degenview_list_watchlists",
        description = "List the user's watchlists: id, name, how many markets and sections each holds, and which one is Favorites (the list the chart star adds to). Read one with degenview_get_watchlist.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn list_watchlists(
        &self,
        Caller(client): Caller,
    ) -> Result<Json<WatchlistsResult>, CallToolResult> {
        match self
            .bridge
            .call(
                &client,
                Permission::WatchlistsRead,
                WatchlistCommand::List,
                REQUEST_TIMEOUT,
            )
            .await
        {
            Ok(McpReply::Watchlists(lists)) => Ok(Json(lists)),
            Ok(_) => Err(unexpected()),
            Err(error) => Err(failure(&error)),
        }
    }

    #[tool(
        name = "degenview_get_watchlist",
        description = "Read a watchlist's entries in order: markets (with `source` and `symbol` to pass to other tools), the section each sits in, and the section dividers themselves. Pages of up to 500 entries (`offset`, `limit`). With `include_quotes` each market also carries its price, change and volume (see degenview_get_quotes for the fields), limited to 50 markets per page; this needs the markets.read permission as well. Markets of the user's own data (`source` custom) get a quote only with data_sources.read.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn get_watchlist(
        &self,
        Caller(client): Caller,
        Parameters(params): Parameters<GetWatchlistParams>,
    ) -> Result<Json<WatchlistDetail>, CallToolResult> {
        let watchlist_id = parse_watchlist_id(&params.watchlist_id)?;
        let limit = params
            .limit
            .map_or(DEFAULT_ENTRY_PAGE, |limit| limit as usize);
        if !(1..=MAX_ENTRY_PAGE).contains(&limit) {
            return Err(invalid(format!(
                "limit must be between 1 and {MAX_ENTRY_PAGE}"
            )));
        }
        let wait = quote_wait(params.wait_seconds)?;
        let with_quotes = params.include_quotes.unwrap_or(false);
        if with_quotes && !self.shared.allows(&client.id, Permission::MarketsRead) {
            return Err(failure(&McpError::PermissionDenied(format!(
                "This credential lacks the {} permission that include_quotes needs",
                Permission::MarketsRead.id()
            ))));
        }
        let page = match self
            .bridge
            .call(
                &client,
                Permission::WatchlistsRead,
                WatchlistCommand::Get {
                    watchlist_id,
                    offset: params.offset.unwrap_or(0) as usize,
                    limit,
                },
                REQUEST_TIMEOUT,
            )
            .await
        {
            Ok(McpReply::Watchlist(page)) => *page,
            Ok(_) => return Err(unexpected()),
            Err(error) => return Err(failure(&error)),
        };
        let mut detail = page.detail;
        if with_quotes && !page.markets.is_empty() {
            if page.markets.len() > MAX_QUOTE_MARKETS {
                return Err(invalid(format!(
                    "this page has {} markets; with include_quotes ask for a smaller limit so it holds at most {MAX_QUOTE_MARKETS}",
                    page.markets.len()
                )));
            }
            // The user's own markets are listed either way, priced only for a client that may
            // read them.
            let own_data = self.shared.allows(&client.id, Permission::DataSourcesRead);
            let priced =
                |market: &InstrumentId| own_data || !market.source.reads_own_data(&market.symbol);
            let asked: Vec<InstrumentId> = page
                .markets
                .iter()
                .filter(|market| priced(market))
                .cloned()
                .collect();
            let quotes = if asked.is_empty() {
                Vec::new()
            } else {
                self.read_quotes(&client, asked, wait).await?.0
            };
            let mut quotes = quotes.into_iter();
            let entries = detail.entries.iter_mut().filter(|e| e.kind == "market");
            for (entry, market) in entries.zip(&page.markets) {
                if priced(market) {
                    entry.quote = quotes.next();
                }
            }
            // The page was read before the quote wait; the list is part of what is returned, so
            // the grant for it must still hold now (the markets grant is checked by `read_quotes`).
            self.still_allowed(&client, Permission::WatchlistsRead)?;
        }
        Ok(Json(detail))
    }

    #[tool(
        name = "degenview_create_watchlist",
        description = "Create a watchlist, optionally with markets (`source` + `symbol`, as degenview_search_symbols returns them). Fails if the name is empty or too long, or there are already 200 lists. The list syncs through iCloud like any other.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn create_watchlist(
        &self,
        Caller(client): Caller,
        Parameters(params): Parameters<CreateWatchlistParams>,
    ) -> Result<Json<WatchlistChangeResult>, CallToolResult> {
        let markets = resolve_markets(params.markets.as_deref().unwrap_or(&[]))?;
        self.change_watchlist(
            &client,
            Permission::WatchlistsWrite,
            WatchlistCommand::Create {
                name: params.name,
                markets,
            },
        )
        .await
    }

    #[tool(
        name = "degenview_update_watchlist",
        description = "Change a watchlist in one step: rename it, add / rename / delete sections, and remove, move and add markets (`source` + `symbol`). If anything is refused (a bad name, an unknown or ambiguous section, a full list) nothing changes. Order of application: rename, new sections, renamed sections, removals, moves, additions, deleted sections, so a section made by `add_sections` can be used by `move_markets` and `add` in the same call. A section is named by its id (the `entry_id` of a `section` entry in degenview_get_watchlist) or its title, case ignored; two sections with the same title must be named by id. A market already in the list, or one to remove or move that is not, is skipped and reported (`already_present`, `not_present`), so retrying market changes is harmless. Section changes are not: a retried `add_sections` adds the dividers again, and a retried rename or delete of a section by its old title can fail. Read the list before retrying. New markets go at the end of the list (the end of its last section) unless given a `section`. A section is a divider: the markets after it, up to the next, belong to it; deleting one keeps its markets.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn update_watchlist(
        &self,
        Caller(client): Caller,
        Parameters(params): Parameters<UpdateWatchlistParams>,
    ) -> Result<Json<WatchlistChangeResult>, CallToolResult> {
        let watchlist_id = parse_watchlist_id(&params.watchlist_id)?;
        let changes = list_changes(&params)?;
        self.change_watchlist(
            &client,
            Permission::WatchlistsWrite,
            WatchlistCommand::Update {
                watchlist_id,
                changes: Box::new(changes),
            },
        )
        .await
    }

    #[tool(
        name = "degenview_delete_watchlist",
        description = "Permanently delete a watchlist and its markets and sections. This cannot be undone from here. Favorites (is_favorites) cannot be deleted. Asks the user to approve it in DegenView first: the first call answers CONFIRMATION_REQUIRED with a confirmation_id and changes nothing; once the user has approved, repeat the exact same call (any change to the arguments is a new question). If the user declines you get CONFIRMATION_DENIED: do not retry it.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn delete_watchlist(
        &self,
        Caller(client): Caller,
        Parameters(params): Parameters<WatchlistIdParams>,
    ) -> Result<Json<WatchlistChangeResult>, CallToolResult> {
        let watchlist_id = parse_watchlist_id(&params.watchlist_id)?;
        self.change_watchlist(
            &client,
            Permission::WatchlistsDelete,
            WatchlistCommand::Delete { watchlist_id },
        )
        .await
    }
}

impl DegenViewMcp {
    async fn change_watchlist(
        &self,
        client: &ClientIdentity,
        permission: Permission,
        command: WatchlistCommand,
    ) -> Result<Json<WatchlistChangeResult>, CallToolResult> {
        match self
            .bridge
            .call(client, permission, command, REQUEST_TIMEOUT)
            .await
        {
            Ok(McpReply::WatchlistChanged(changed)) => Ok(Json(*changed)),
            Ok(_) => Err(unexpected()),
            Err(error) => Err(failure(&error)),
        }
    }

    /// Holds a demand on the quote feed for `markets` and waits up to `wait` for them to settle.
    /// The demand ends when this returns or is cancelled. One entry per market, in order.
    pub(in crate::mcp) async fn wait_for_quotes(
        &self,
        markets: &[InstrumentId],
        wait: Duration,
    ) -> Result<Vec<Option<WatchlistQuote>>, CallToolResult> {
        let Some(access) = self.shared.quotes() else {
            return Err(failure(&McpError::AppUnavailable(
                "Quotes are unavailable right now".into(),
            )));
        };
        let Some(_permit) = self.shared.try_quote_job() else {
            return Err(failure(&McpError::ResourceLimit(
                "Too many quote requests are waiting; try again shortly".into(),
            )));
        };
        let lease = self.shared.lease_quotes(access, markets.to_vec());
        let deadline = Instant::now() + wait;
        loop {
            let held: Vec<Option<WatchlistQuote>> = markets
                .iter()
                .map(|market| lease.book().get(market))
                .collect();
            let pending = held
                .iter()
                .filter(|quote| !is_settled(quote.as_ref()))
                .count();
            if pending == 0 || Instant::now() >= deadline {
                return Ok(held);
            }
            tokio::time::sleep(QUOTE_POLL).await;
        }
    }

    /// Prices `markets`, in order, waiting up to `wait` for any not known yet. Returns the quotes
    /// and how many are still unpriced.
    async fn read_quotes(
        &self,
        client: &ClientIdentity,
        markets: Vec<InstrumentId>,
        wait: Duration,
    ) -> Result<(Vec<QuoteInfo>, usize), CallToolResult> {
        let held = self.wait_for_quotes(&markets, wait).await?;
        if !self.shared.allows(&client.id, Permission::MarketsRead) {
            return Err(failure(&McpError::PermissionDenied(
                "This credential no longer has the required permission".into(),
            )));
        }
        let pending = held
            .iter()
            .filter(|quote| !is_settled(quote.as_ref()))
            .count();
        if markets
            .iter()
            .any(|market| market.source.reads_own_data(&market.symbol))
        {
            self.still_allowed(client, Permission::DataSourcesRead)?;
        }
        let quotes = markets
            .iter()
            .zip(&held)
            .map(|(market, quote)| quote_info(market, quote.as_ref()))
            .collect();
        Ok((quotes, pending))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::market::quote::SourceQuote;

    fn market(source: McpSource, symbol: &str) -> MarketRef {
        MarketRef {
            source,
            symbol: symbol.into(),
        }
    }

    /// A new provider must be searched by default too.
    #[test]
    fn a_search_naming_no_source_asks_every_provider() {
        let schema = serde_json::to_value(schemars::schema_for!(McpSource)).unwrap();
        let mut ids = Vec::new();
        let mut pending = vec![&schema];
        while let Some(node) = pending.pop() {
            match node {
                serde_json::Value::Object(map) => {
                    ids.extend(map.get("const").and_then(|id| id.as_str()));
                    if let Some(values) = map.get("enum").and_then(|values| values.as_array()) {
                        ids.extend(values.iter().filter_map(|id| id.as_str()));
                    }
                    pending.extend(map.values());
                }
                serde_json::Value::Array(items) => pending.extend(items),
                _ => {}
            }
        }
        assert!(ids.len() >= ALL_SOURCES.len() + 2);

        let searched: Vec<_> = ALL_SOURCES.iter().map(|s| s.data_source()).collect();
        for id in ids {
            // A formula is typed, not found; the user's own data needs a permission of its own;
            // MetaTrader 5 is searched while its bridge is on.
            if matches!(id, "formula" | "custom" | "metatrader") {
                continue;
            }
            let source: McpSource = serde_json::from_value(id.into()).unwrap();
            assert!(
                searched.contains(&source.data_source()),
                "{id} is not searched"
            );
        }
    }

    #[test]
    fn spellings_of_one_market_become_one_row() {
        let items = resolve_markets(&[
            market(McpSource::Binance, "BTCUSDT"),
            market(McpSource::Binance, "btcusdt"),
            market(McpSource::Coinbase, "eth-usd"),
        ])
        .unwrap();
        let keys: Vec<_> = items.iter().map(|item| item.instrument.key()).collect();
        assert_eq!(keys, ["BINANCE:BTCUSDT", "COINBASE:ETH-USD"]);
    }

    #[test]
    fn a_symbol_not_shaped_like_a_market_is_refused_by_name() {
        let error = resolve_markets(&[market(McpSource::Coinbase, "BTCUSD")]).unwrap_err();
        let text = format!("{error:?}");
        assert!(text.contains("coinbase BTCUSD"), "{text}");
        assert!(resolve_markets(&[market(McpSource::Binance, "A|B")]).is_err());
        let many: Vec<_> = (0..=MAX_EDIT_MARKETS)
            .map(|n| market(McpSource::Alpaca, &format!("S{n}")))
            .collect();
        assert!(resolve_markets(&many).is_err());
    }

    #[test]
    fn only_a_price_or_a_reason_ends_the_wait() {
        assert!(!is_settled(None));
        assert!(!is_settled(Some(&WatchlistQuote::default())));
        let source = SourceQuote {
            price: 1.0,
            ..SourceQuote::default()
        };
        let live = WatchlistQuote::from_source(("X", DataSource::Binance), &source, 0);
        // `from_source` stamps freshness against its own receive time, so it reads live.
        assert!(is_settled(Some(&live)));
        assert!(is_settled(Some(
            &live.with_freshness(Freshness::MarketClosed)
        )));
        assert!(!is_settled(Some(&live.with_freshness(Freshness::Stale))));
        assert!(is_settled(Some(&WatchlistQuote::unsupported(None))));
        let refused = WatchlistQuote {
            note: Some("Unknown symbol".into()),
            ..WatchlistQuote::default()
        };
        assert!(is_settled(Some(&refused)));
    }

    #[test]
    fn query_and_wait_arguments_are_checked() {
        assert!(clean_query("  btc ").is_ok_and(|q| q == "btc"));
        assert!(clean_query("   ").is_err());
        assert!(clean_query("a\nb").is_err());
        assert!(clean_query(&"x".repeat(65)).is_err());
        assert_eq!(quote_wait(None).unwrap(), DEFAULT_QUOTE_WAIT);
        assert_eq!(quote_wait(Some(0)).unwrap(), Duration::ZERO);
        assert!(quote_wait(Some(16)).is_err());
        assert!(parse_watchlist_id("12").is_ok());
        assert!(parse_watchlist_id("x").is_err());
    }
}
