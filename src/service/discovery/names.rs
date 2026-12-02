//! What a market's assets are called. A provider's own name always wins; where it lists none, the
//! name comes from a directory that fits the provider: coin directories for exchanges, never for
//! stocks, forex or DEX pools, whose tickers mean something else.

use super::coin_index::{self, CoinIndex};
use degenview_market::venue::search::SearchResult;
use degenview_market_core::DataSource;
use degenview_market_core::market::asset_name::{
    AssetNames, company_name, currency_name, sanitize,
};
use degenview_market_core::market::well_known;
use std::collections::HashMap;
use std::sync::Arc;

/// The companies stock searches have named this run, by upper-case ticker. A chart carries only its
/// ticker, so adding it to a watchlist asks here for the company a search once gave it.
static STOCK_COMPANIES: std::sync::LazyLock<std::sync::Mutex<HashMap<String, String>>> =
    std::sync::LazyLock::new(Default::default);

/// Keeps the company of every stock among `hits`.
pub fn remember_stock_companies(hits: &[SearchResult]) {
    let mut held = degenview_market_core::lock::lock(&STOCK_COMPANIES);
    for hit in hits.iter().filter(|hit| hit.source.is_stock()) {
        if let Some(company) = hit.company() {
            held.insert(hit.ticker().to_uppercase(), company.to_owned());
        }
    }
}

/// The company trading as `ticker`: one a search named, else a well-known one.
pub fn stock_company(ticker: &str) -> Option<String> {
    let ticker = ticker.trim().to_uppercase();
    degenview_market_core::lock::lock(&STOCK_COMPANIES)
        .get(&ticker)
        .cloned()
        .or_else(|| well_known::company(&ticker).map(str::to_owned))
}

/// What a lookup for a stock's company stands at: asked and not answered, or answered without one
/// (or failed) until `retry`.
enum Lookup {
    Asking,
    Missing { retry: std::time::Instant },
}

static LOOKUPS: std::sync::LazyLock<std::sync::Mutex<HashMap<String, Lookup>>> =
    std::sync::LazyLock::new(Default::default);

/// How long a stock nobody could name waits before it is asked about again.
const LOOKUP_RETRY: std::time::Duration = std::time::Duration::from_secs(120);

/// The company trading as `ticker`, for a chart that carries only the ticker: what a search once
/// named, else a well-known one, else a search for the ticker itself, started here (once, on the
/// workers) and heard of through `notify`. `None` until it answers, so a caller draws what it has
/// and draws again.
pub fn stock_company_or_lookup(
    ticker: &str,
    notify: Option<crate::service::notify::Notify>,
) -> Option<String> {
    if let Some(company) = stock_company(ticker) {
        return Some(company);
    }
    let ticker = ticker.trim().to_uppercase();
    {
        let mut lookups = degenview_market_core::lock::lock(&LOOKUPS);
        match lookups.get(&ticker) {
            Some(Lookup::Asking) => return None,
            Some(Lookup::Missing { retry }) if std::time::Instant::now() < *retry => return None,
            _ => {}
        }
        lookups.insert(ticker.clone(), Lookup::Asking);
    }
    drop(crate::service::work_queue::start(notify, move || {
        let found = crate::service::search(DataSource::Yahoo, &ticker);
        let named = found.as_ref().is_ok_and(|hits| {
            hits.iter()
                .any(|hit| hit.ticker().eq_ignore_ascii_case(&ticker) && hit.company().is_some())
        });
        let mut lookups = degenview_market_core::lock::lock(&LOOKUPS);
        if named {
            lookups.remove(&ticker);
        } else {
            let retry = std::time::Instant::now() + LOOKUP_RETRY;
            lookups.insert(ticker, Lookup::Missing { retry });
        }
    }));
    None
}

/// Asset names by upper-case ticker, as the exchanges that publish them list their markets.
pub type Listed = HashMap<String, String>;

/// The names gathered from elsewhere than the market's own provider. Empty until loaded, which
/// only leaves some names unknown.
#[derive(Clone, Default)]
pub struct Directory {
    pub coins: Arc<CoinIndex>,
    pub listed: Arc<Listed>,
}

impl Directory {
    /// What `result`'s two sides are called, as far as anything says.
    pub fn names(&self, result: &SearchResult) -> AssetNames {
        let own = (*result.names).clone();
        let base = result.base_asset();
        let quote = result.quote_asset();
        match result.source {
            DataSource::Binance
            | DataSource::Coinbase
            | DataSource::Okx
            | DataSource::Kraken
            | DataSource::Bybit
            | DataSource::Gate
            | DataSource::Mexc
            | DataSource::Bitvavo => AssetNames {
                base: own.base.or_else(|| self.coin(&base)),
                quote: own.quote.or_else(|| {
                    let quote = quote?;
                    currency_name(&quote)
                        .map(str::to_owned)
                        .or_else(|| self.coin(&quote))
                }),
            },
            DataSource::CoinGecko => AssetNames {
                base: own
                    .base
                    .or_else(|| self.coins.by_id(&result.full_symbol)?.name.clone())
                    .or_else(|| sanitize(&title_case(&result.full_symbol))),
                quote: None,
            },
            // A pool's tokens name themselves; a ticker would name a different token.
            DataSource::DexScreener => own,
            DataSource::Alpaca | DataSource::Yahoo => AssetNames {
                base: result
                    .company()
                    .map(company_name)
                    .or_else(|| well_known::company(result.ticker()).map(str::to_owned)),
                quote: None,
            },
            // Oanda's own name describes the whole instrument ("Germany 30").
            DataSource::Oanda if own.base.is_some() => own,
            DataSource::Oanda => AssetNames {
                base: currency_name(&base).map(str::to_owned),
                quote: quote
                    .and_then(|quote| currency_name(&quote))
                    .map(str::to_owned),
            },
            DataSource::Polymarket | DataSource::Kalshi | DataSource::CoinMarketCap => {
                AssetNames::default()
            }
        }
    }

    /// The name of the coin or currency trading as `ticker` on an exchange. The coin directories
    /// come first: `MNT` there is a coin, not the tugrik.
    fn coin(&self, ticker: &str) -> Option<String> {
        self.coins
            .by_symbol(ticker)
            .and_then(|coin| coin.name.clone())
            .or_else(|| self.listed.get(&ticker.to_uppercase()).cloned())
            .or_else(|| currency_name(ticker).map(str::to_owned))
    }
}

/// The top coins by market cap. Blocks, and may wait for a rate-limit slot.
pub fn load_coins() -> Arc<CoinIndex> {
    coin_index::load().0
}

/// The names the venues that publish them list with their markets, as `(ticker, name)` pairs from
/// their day-long market lists; the first venue to name a ticker keeps it.
pub fn listed(names: impl IntoIterator<Item = (String, String)>) -> Arc<Listed> {
    let mut listed = Listed::new();
    for (ticker, name) in names {
        if let Some(name) = sanitize(&name) {
            listed.entry(ticker).or_insert(name);
        }
    }
    Arc::new(listed)
}

/// `wrapped-bitcoin` → `Wrapped Bitcoin`.
fn title_case(id: &str) -> String {
    id.split('-')
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn directory() -> Directory {
        Directory {
            coins: Arc::new(CoinIndex::of(&[
                ("bitcoin", "btc", "Bitcoin"),
                ("mantle", "mnt", "Mantle"),
            ])),
            listed: Arc::new(Listed::from([("PEPE".to_owned(), "Pepe".to_owned())])),
        }
    }

    fn names(result: SearchResult) -> (Option<String>, Option<String>) {
        let names = directory().names(&result);
        (names.base, names.quote)
    }

    fn pair(source: DataSource, symbol: &str, base: &str, quote: &str) -> SearchResult {
        SearchResult::new(source, symbol, symbol).pair(base, quote)
    }

    fn some(text: &str) -> Option<String> {
        Some(text.to_owned())
    }

    #[test]
    fn an_exchange_without_names_borrows_them_by_ticker() {
        use DataSource::Binance;
        assert_eq!(
            names(pair(Binance, "BTCUSDT", "BTC", "USDT")),
            (some("Bitcoin"), some("Tether"))
        );
        assert_eq!(
            names(pair(Binance, "PEPEEUR", "PEPE", "EUR")),
            (some("Pepe"), some("Euro"))
        );
        assert_eq!(
            names(pair(Binance, "MNTUSDT", "MNT", "USDT")).0,
            some("Mantle")
        );
        // A recent from before pairs were stored still names itself.
        assert_eq!(
            names(SearchResult::new(Binance, "BTCUSDT", "BTCUSDT")),
            (some("Bitcoin"), some("Tether"))
        );
    }

    #[test]
    fn a_provider_s_own_name_wins() {
        let result =
            pair(DataSource::Gate, "BTC_USDT", "BTC", "USDT").named(Some("Big Coin"), None);
        assert_eq!(names(result).0, some("Big Coin"));
    }

    #[test]
    fn a_pool_a_stock_and_forex_never_borrow_a_coin_s_name() {
        assert_eq!(
            names(pair(DataSource::DexScreener, "BTC/USDC", "BTC", "USDC")),
            (None, None)
        );
        assert_eq!(
            names(SearchResult::new(
                DataSource::Alpaca,
                "BTC — Grayscale Bitcoin Mini Trust",
                "BTC"
            )),
            (some("Grayscale Bitcoin Mini Trust"), None)
        );
        assert_eq!(
            names(pair(DataSource::Oanda, "EUR_USD", "EUR", "USD")),
            (some("Euro"), some("US Dollar"))
        );
        assert_eq!(
            names(pair(DataSource::Oanda, "BTC_USD", "BTC", "USD")).0,
            None
        );
    }

    #[test]
    fn a_stock_and_a_coin_id_are_named_without_a_search() {
        assert_eq!(
            names(SearchResult::new(DataSource::Alpaca, "AAPL", "AAPL")).0,
            some("Apple Inc.")
        );
        assert_eq!(
            names(SearchResult::new(DataSource::CoinGecko, "BTC", "bitcoin")).0,
            some("Bitcoin")
        );
        assert_eq!(
            names(SearchResult::new(
                DataSource::CoinGecko,
                "WBTC",
                "wrapped-bitcoin"
            ))
            .0,
            some("Wrapped Bitcoin")
        );
    }

    #[test]
    fn a_stock_searched_for_keeps_its_company_for_the_chart_that_later_carries_only_its_ticker() {
        remember_stock_companies(&[
            SearchResult::new(DataSource::Yahoo, "ZZQX — Zed Quartz Inc.", "ZZQX"),
            SearchResult::new(DataSource::Binance, "ZZBTC — Not A Stock", "ZZBTC"),
        ]);
        assert_eq!(stock_company("zzqx").as_deref(), Some("Zed Quartz Inc."));
        assert_eq!(stock_company("ZZBTC"), None);
        // Without a search, a well-known company still has its name.
        assert_eq!(stock_company("aapl").as_deref(), Some("Apple Inc."));
    }

    #[test]
    fn a_stock_already_named_is_answered_at_once_and_asks_nothing() {
        remember_stock_companies(&[SearchResult::new(
            DataSource::Yahoo,
            "ZZNM — Zed Named Inc.",
            "ZZNM",
        )]);
        assert_eq!(
            stock_company_or_lookup("zznm", None).as_deref(),
            Some("Zed Named Inc.")
        );
        assert!(degenview_market_core::lock::lock(&LOOKUPS).is_empty());
    }
}
