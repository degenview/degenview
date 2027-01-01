//! Coin and company artwork, resolved the way the Swift app's `IconResolver` does: a chain of
//! sources, widest coverage last, with a positive and a negative cache.
//!
//! 1. the cached answer for `(source, ticker)`, positive or negative (a miss is remembered for
//!    a day, so a card that has none does not re-walk the chain every frame);
//! 2. a snapshot of the top coins by market cap, indexed by symbol *and* by coin id;
//! 3. a source-specific lookup (CoinGecko by coin id, DEXScreener by pair address);
//! 4. CoinGecko `/search`, which reaches every coin it lists;
//! 5. a static icon set, for long-established symbols the APIs could not place.
//!
//! Answers are persisted (`cache::lookup`, namespace `icon_url`): a relaunch knows each market's
//! artwork — and each clean miss — without walking the chain again, so `get_url` answers on the
//! first frame. A stored artwork older than `URL_TTL` is used as it is and re-resolved in the
//! background; a *failed* lookup is never stored. The image bytes behind a URL are cached
//! separately (`image::loader`).
//!
//! Equities (every stock source: Alpaca, Yahoo), and the perpetuals an exchange lists as
//! something other than a coin, are kept out of every coin-oriented step: an absent logo must become a
//! monogram, never a plausible but wrong crypto match. Polymarket artwork is looked up by
//! token; the other prediction markets have none. Callers draw a monogram until `get_url` has an answer.
//!
//! Lookups run a few at a time (`work_queue::ICONS`): a list asks about thousands of markets, and
//! a thread for each would run the process out of them. The markets on screen go first, and what
//! only CoinGecko can answer waits apart, so it holds up no logo that is known at once.

use crate::service::cache::lookup::{self, Hit, LookupCache};
use crate::service::discovery::coin_index;
use crate::service::work_queue;
use degenview_market::venue::coins::CoinDirectory;
use degenview_market_core::DataSource;
use degenview_market_core::lock::lock;
use degenview_market_core::market::crypto_cap::Art;
use degenview_market_core::market::emblem::Mark;
use degenview_market_core::market::grammar::biquote::Class;
use degenview_market_core::market::yahoo_listing;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const STATIC_CDN: &str =
    "https://raw.githubusercontent.com/spothq/cryptocurrency-icons/master/128/color";
/// Company artwork by ticker, widest first (ETFs, share classes and newer listings such as
/// Anthropic's `ANT`; 41 of 41 sampled tickers, 2026-12-02). A 404 for a ticker it does not know.
const STOCK_CDN: &str = "https://financialmodelingprep.com/image-stock";
/// What `STOCK_CDN` lacks or if it goes away: 29 of the same 41, no ETF or share class.
const STOCK_FALLBACK_CDN: &str = "https://raw.githubusercontent.com/nvstly/icons/main/ticker_icons";
const DEXSCREENER: &str = "https://api.dexscreener.com/latest/dex";
/// Round country flags (HatScripts/circle-flags, MIT), at the commit they were checked at.
const FLAGS: &str = "https://raw.githubusercontent.com/HatScripts/circle-flags/0f94d537e974943ed747e05f9f2c97b4320f85b4/flags";
/// The coins the forex sources quote beside their currencies.
const FOREX_COINS: [&str; 4] = ["bch", "btc", "eth", "ltc"];

/// Persisted answers: `(source, ticker) → artwork URL`.
const URL_NAMESPACE: &str = "icon_url";
/// The lookup namespaces this module reads on its first frame; `cache::control::launch` loads
/// them before then.
pub const NAMESPACES: [&str; 2] = [URL_NAMESPACE, coin_index::NAMESPACE];
/// How long a found artwork is trusted before it is re-resolved in the background.
const URL_TTL: Duration = Duration::from_secs(30 * 86_400);
/// How long an exhausted lookup is remembered before the chain runs again.
const NEGATIVE_TTL: Duration = Duration::from_secs(86_400);
/// How soon a lookup that *failed* (offline, rate-limited) is tried again. A clean miss waits
/// out `NEGATIVE_TTL`; a failure says nothing about whether the coin has artwork.
const FAILURE_RETRY: Duration = Duration::from_secs(180);
/// Longest string still plausibly a ticker; anything longer is a contract address.
const MAX_SYMBOL_LENGTH: usize = 12;

#[derive(Default)]
struct Entry {
    url: Option<String>,
    resolving: bool,
    /// Not asked again before this: a day after a clean miss, a few minutes after a failure.
    retry_after: Option<Instant>,
    /// The persisted answer has been looked at.
    seeded: bool,
    /// `url` came from storage past `URL_TTL`: show it, but resolve again.
    revalidate: bool,
}

fn cache() -> &'static Mutex<HashMap<String, Entry>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Entry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn key(source: DataSource, ticker: &str) -> String {
    let key = format!("{}:{}", source.watchlist_slug(), ticker.to_lowercase());
    // Answers stored without asking the listing gave a stock a coin's picture.
    if source.may_be_traditional(ticker) {
        key + "#listed"
    } else {
        key
    }
}

/// Reads the persisted answer into a fresh entry, once.
fn seed(entry: &mut Entry, key: &str, store: &LookupCache) {
    entry.seeded = true;
    let stored = store.get::<Option<String>>(URL_NAMESPACE, key, URL_TTL);
    match stored {
        Some(Hit {
            value: Some(url),
            fresh,
            ..
        }) => {
            entry.url = Some(url);
            entry.revalidate = !fresh;
        }
        Some(Hit {
            value: None, age, ..
        }) if age < NEGATIVE_TTL => {
            entry.retry_after = Some(Instant::now() + (NEGATIVE_TTL - age));
        }
        _ => {}
    }
}

/// The picture of the flag a mark of an emblem is drawn with, where it has one.
pub fn flag_url(mark: Mark) -> Option<String> {
    Some(format!("{FLAGS}/{}.svg", mark.flag()?))
}

/// The flag of the country with the two-letter `code`, in lower case.
pub fn country_flag_url(code: &str) -> String {
    format!(
        "{FLAGS}/{}.svg",
        degenview_market_core::market::emblem::country_flag(code)
    )
}

/// The cached icon URL for a market, or `None` if unresolved (callers draw a monogram).
pub fn get_url(source: DataSource, ticker: &str) -> Option<String> {
    // Also what an earlier version stored for such a market: another market's artwork.
    if has_no_artwork(source, ticker) {
        return None;
    }
    let cache_key = key(source, ticker);
    let mut guard = cache().lock().ok()?;
    let entry = guard.entry(cache_key.clone()).or_default();
    if !entry.seeded {
        seed(entry, &cache_key, lookup::shared());
    }
    entry.url.clone()
}

/// Whether anything has asked for this market's artwork: what was never drawn has not.
#[cfg(test)]
pub(crate) fn was_asked_for(source: DataSource, ticker: &str) -> bool {
    lock(cache()).contains_key(&key(source, ticker))
}

/// Ensure an icon is resolving in the background; the URL appears via `get_url`. The base
/// asset is read off the ticker (`SEIUSDT` → `sei`).
pub fn request(source: DataSource, ticker: &str) {
    request_with_base(source, ticker, &base_symbol(source, ticker));
}

/// Like `request`, for callers that know the market's base asset already (a portfolio asset's
/// ticker, while its `ticker` is the provider's own id: a CoinGecko coin id, a DEX pair address).
pub fn request_with_base(source: DataSource, ticker: &str, base: &str) {
    let cache_key = key(source, ticker);
    {
        let mut guard = lock(cache());
        let entry = guard.entry(cache_key.clone()).or_default();
        if entry.resolving {
            // Asked every frame it is drawn, so what is on screen is looked up first.
            work_queue::ICONS.ask_again(&cache_key);
            return;
        }
        if !entry.seeded {
            seed(entry, &cache_key, lookup::shared());
        }
        if entry.url.is_some() && !entry.revalidate {
            return;
        }
        if entry
            .retry_after
            .is_some_and(|after| Instant::now() < after)
        {
            return;
        }
        entry.resolving = true;
    }

    let base = source
        .multiple_of(ticker)
        .unwrap_or_else(|| base.to_owned())
        .to_lowercase();
    let ticker = ticker.to_owned();
    look_up(cache_key, move || resolve(source, &ticker, &base));
}

/// Runs `resolve` for the entry under `cache_key` when an icon worker is free, and records what
/// it found.
fn look_up(cache_key: String, resolve: impl FnOnce() -> Chain + Send + 'static) {
    work_queue::ICONS.submit(cache_key.clone(), move || match resolve() {
        Chain::Ended(answer) => {
            record(&cache_key, answer);
            None
        }
        Chain::AskCoinGecko(rest) => Some(Box::new(move || record(&cache_key, rest()))),
    });
}

fn record(cache_key: &str, (url, failed): Answer) {
    if let Ok(mut guard) = cache().lock()
        && let Some(entry) = guard.get_mut(cache_key)
    {
        finish(entry, cache_key, url, failed, lookup::shared());
    }
}

/// Records what the chain found. An entry that is gone — the cache was cleared while the lookup
/// ran — is not brought back by the answer.
fn finish(entry: &mut Entry, key: &str, url: Option<String>, failed: bool, store: &LookupCache) {
    entry.resolving = false;
    entry.revalidate = false;
    match url {
        Some(url) => {
            store.put(URL_NAMESPACE, key, &Some(&url));
            entry.url = Some(url);
        }
        // Re-resolving a stored artwork found nothing now: keep showing it.
        None if entry.url.is_some() => {}
        None => {
            entry.retry_after =
                Some(Instant::now() + if failed { FAILURE_RETRY } else { NEGATIVE_TTL });
            // Only a clean miss is an answer; a failure says nothing about the coin.
            if !failed {
                store.put(URL_NAMESPACE, key, &None::<String>);
            }
        }
    }
}

/// Forgets everything held in memory (after the disk cache was cleared). Markets on screen
/// resolve again on their next frame.
pub fn clear_memory() {
    if let Ok(mut guard) = cache().lock() {
        guard.clear();
    }
    if let Ok(mut lookups) = symbol_lookups().lock() {
        lookups.clear();
    }
    coin_index::clear();
}

/// The symbol reduced to its base asset, used by the symbol-keyed steps of the chain.
fn base_symbol(source: DataSource, symbol: &str) -> String {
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
        | DataSource::Hyperliquid
        | DataSource::Biquote
        | DataSource::TwelveData
        | DataSource::DxFeed
        | DataSource::MetaTrader => source.base_asset(symbol).to_lowercase(),
        _ => symbol.to_lowercase(),
    }
}

/// A forex source's market that is no coin. A grain or a bond of one would otherwise take the
/// artwork of a coin that happens to share its name.
fn has_no_artwork(source: DataSource, ticker: &str) -> bool {
    source.is_forex() && !FOREX_COINS.contains(&source.base_asset(ticker).to_lowercase().as_str())
}

// MARK: Chain

/// The artwork for a market and whether a step *failed* on the way (so the miss is not final).
type Answer = (Option<String>, bool);

/// How far the chain got on what answers at once.
enum Chain {
    Ended(Answer),
    /// Only CoinGecko can still say, at a request every few seconds.
    AskCoinGecko(Box<dyn FnOnce() -> Answer + Send>),
}

impl From<Answer> for Chain {
    fn from(answer: Answer) -> Self {
        Self::Ended(answer)
    }
}

fn resolve(source: DataSource, ticker: &str, base: &str) -> Chain {
    // A Polymarket token names its own artwork; Kalshi has none.
    if source == DataSource::Polymarket {
        return match crate::service::wiring::venues()
            .polymarket
            .artwork_for_token(ticker)
        {
            Ok(url) => (url, false).into(),
            Err(()) => (None, true).into(),
        };
    }
    // The other prediction markets have no coin behind them, a CoinMarketCap card is an index, and
    // a formula is no one asset.
    if source.is_prediction_market()
        || matches!(source, DataSource::CoinMarketCap | DataSource::Formula)
    {
        return (None, false).into();
    }
    // A market cap has no artwork; a dominance is a share of one coin, whose artwork it wears.
    if source == DataSource::CryptoCap {
        return match source.crypto_cap(ticker).map(|cap| cap.art) {
            Some(Art::Coin(coin)) => resolve(
                DataSource::Binance,
                &format!("{coin}USDT"),
                &coin.to_lowercase(),
            ),
            _ => (None, false).into(),
        };
    }
    // A Vietnamese or a Russian share has no artwork service: a coin sharing its ticker would lend
    // it the coin's picture, and a US logo service would fetch the wrong company. A synthetic
    // index has nothing behind it: its emblem is put together.
    if matches!(
        source,
        DataSource::Vci | DataSource::Moex | DataSource::Deriv
    ) {
        return (None, false).into();
    }
    if has_no_artwork(source, ticker) {
        return (None, false).into();
    }
    if source.trades_us_session() {
        return stock_icon(&company_ticker(source, ticker)).into();
    }
    match source.market_class(ticker) {
        Some(Class::Stock | Class::Fund) => return stock_icon(ticker).into(),
        // No coin and no company stands behind a currency pair, an index, a future or an option.
        Some(Class::Forex | Class::Index | Class::Future | Class::Option) => {
            return (None, false).into();
        }
        Some(Class::Crypto) | None => {}
    }
    // A share or a commodity under a coin's ticker would take that coin's artwork.
    if source.is_builder_market(ticker) {
        return (None, false).into();
    }
    // Nor does a perpetual its exchange lists as a stock, commodity or currency: only the listing
    // tells it from a coin's, and while that cannot be had neither picture is safe.
    if source.may_be_traditional(ticker)
        && let Some(listings) = crate::service::for_source(source).traditional()
    {
        match listings.traditional_listing(ticker) {
            Ok(Some(asset)) => {
                return asset
                    .us_ticker
                    .map_or((None, false), |ticker| stock_icon(&ticker))
                    .into();
            }
            Ok(None) => {}
            Err(_) => return (None, true).into(),
        }
    }
    let mut symbol = base.to_owned();
    let mut failed = false;

    // 1. Market snapshot: Binance/Coinbase base symbols and top-ranked coin ids.
    let (coins, coins_failed) = coin_index::load();
    failed |= coins_failed;
    let by_source = match source {
        DataSource::CoinGecko => coins.by_id(ticker).or_else(|| coins.by_symbol(&symbol)),
        _ => coins.by_symbol(&symbol),
    };
    if let Some(coin) = by_source {
        return (Some(coin.image.clone()), false).into();
    }

    // 2. Source-specific lookups.
    if source == DataSource::DexScreener {
        match dex_pair_icon(ticker) {
            Ok(Some(pair)) => {
                if let Some(url) = pair.image {
                    return (Some(url), false).into();
                }
                // The pair handed back a real ticker, so the symbol-keyed steps below have
                // something usable instead of a contract address.
                if let Some(resolved) = pair.base_symbol
                    && !resolved.is_empty()
                {
                    symbol = resolved.to_lowercase();
                    if let Some(coin) = coins.by_symbol(&symbol) {
                        return (Some(coin.image.clone()), false).into();
                    }
                }
            }
            Ok(None) => {}
            Err(()) => failed = true,
        }
    }

    let coin_id = (source == DataSource::CoinGecko).then(|| ticker.to_owned());
    if coin_id.is_none() && !is_plausible_symbol(&symbol) {
        return (None, failed).into();
    }
    Chain::AskCoinGecko(Box::new(move || {
        if let Some(id) = coin_id {
            match coingecko_icon_by_id(&id) {
                Ok(Some(url)) => return (Some(url), false),
                Ok(None) => {}
                Err(()) => failed = true,
            }
        }
        if !is_plausible_symbol(&symbol) {
            return (None, failed);
        }
        // 3 and 4 are shared by every market of the same base asset.
        let (url, symbol_failed) = resolve_symbol(&symbol);
        (url, failed || symbol_failed)
    }))
}

/// Symbol-shaped enough to be worth spending a search on.
fn is_plausible_symbol(symbol: &str) -> bool {
    !symbol.is_empty()
        && symbol.chars().count() <= MAX_SYMBOL_LENGTH
        && symbol.chars().all(char::is_alphanumeric)
}

// MARK: Symbol lookups (search, static set)

enum Lookup {
    Pending,
    /// The answer, and when to ask again if it was none.
    Done(Option<String>, Instant),
}

fn symbol_lookups() -> &'static Mutex<HashMap<String, Lookup>> {
    static LOOKUPS: OnceLock<Mutex<HashMap<String, Lookup>>> = OnceLock::new();
    LOOKUPS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// CoinGecko search, then the static set, once per base symbol: a hundred markets of one coin
/// share a single search, the others wait for it. Also reports whether a step failed.
fn resolve_symbol(symbol: &str) -> (Option<String>, bool) {
    loop {
        {
            let Ok(mut lookups) = symbol_lookups().lock() else {
                return (None, true);
            };
            match lookups.get(symbol) {
                Some(Lookup::Done(url, _)) if url.is_some() => {
                    return (url.clone(), false);
                }
                Some(Lookup::Done(None, retry_after)) if Instant::now() < *retry_after => {
                    return (None, false);
                }
                Some(Lookup::Pending) => {}
                _ => {
                    lookups.insert(symbol.to_owned(), Lookup::Pending);
                    break;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    let searched = coingecko_search_icon(symbol);
    let found = match &searched {
        Ok(Some(url)) => Some(url.clone()),
        _ => static_icon(symbol),
    };
    // A failed search leaves the answer open: retried soon, not after a day.
    let failed = found.is_none() && searched.is_err();
    if let Ok(mut lookups) = symbol_lookups().lock() {
        let retry_after = Instant::now() + if failed { FAILURE_RETRY } else { NEGATIVE_TTL };
        lookups.insert(symbol.to_owned(), Lookup::Done(found.clone(), retry_after));
    }
    (found, failed)
}

/// The biggest coin CoinGecko lists under `base`, which reaches every listed coin.
fn coingecko_search_icon(base: &str) -> Result<Option<String>, ()> {
    coin_directory()?.artwork_for_symbol(base).map_err(|_| ())
}

/// What CoinGecko says about coins: its venue's, asked through the registry.
fn coin_directory() -> Result<&'static dyn CoinDirectory, ()> {
    crate::service::for_source(DataSource::CoinGecko)
        .coins()
        .ok_or(())
}

/// A plain file in a public repo: no API, no rate limit, 404 on miss. The 404 is checked here
/// so an unknown symbol never caches a broken image reference.
fn static_icon(symbol: &str) -> Option<String> {
    verified(format!("{STATIC_CDN}/{}.png", symbol.to_lowercase()))
}

/// The ticker whose company artwork a stock market is drawn with: an option's is its underlying's.
fn company_ticker(source: DataSource, ticker: &str) -> String {
    source
        .multiple_of(ticker)
        .unwrap_or_else(|| ticker.to_owned())
}

/// Company artwork for equities of any stock source, keyed by uppercase exchange ticker: the first
/// of two public sets that has one. The answer says whether a set could not be asked (or answered
/// with an error) and none had it, so that miss is retried soon rather than remembered for a day.
fn stock_icon(ticker: &str) -> (Option<String>, bool) {
    let ticker = ticker.trim().to_uppercase();
    if !is_stock_ticker(&ticker) {
        return (None, false);
    }
    first_found(
        [STOCK_CDN, STOCK_FALLBACK_CDN]
            .into_iter()
            .map(|cdn| probe(format!("{cdn}/{ticker}.png"))),
    )
}

/// The first artwork found, asking no further once there is one, and whether a probe failed on
/// the way (which matters only when none was found).
fn first_found(
    answers: impl IntoIterator<Item = Result<Option<String>, ()>>,
) -> (Option<String>, bool) {
    let mut failed = false;
    for answer in answers {
        match answer {
            Ok(Some(url)) => return (Some(url), false),
            Ok(None) => {}
            Err(()) => failed = true,
        }
    }
    (None, failed)
}

/// A stock ticker, as listed: letters and digits, with a share class after a `.` or `-` (`BRK.B`,
/// `BRK-B`). A listing outside the US (`yahoo_listing`) also has its exchange's suffix, after the
/// class or unit if it has one (`AP-UN.TO`). Stricter than `is_plausible_symbol`, which would
/// refuse the class.
fn is_stock_ticker(ticker: &str) -> bool {
    let parts = || ticker.split(['.', '-']);
    let words =
        parts().all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric()));
    words
        && (parts().count() <= 2 || yahoo_listing::find(ticker).is_some())
        && ticker.len() <= MAX_SYMBOL_LENGTH
}

/// Whether `url` serves an image: the URL if so, nothing for an answer that says there is none
/// (404, or 410 for one taken down), an error for anything else (a 403 that refuses the request,
/// a 5xx, a rate limit, no connection), which says nothing about the ticker.
fn probe(url: String) -> Result<Option<String>, ()> {
    verdict(crate::service::net::http::head_status(&url).ok(), url)
}

fn verdict(status: Option<u16>, url: String) -> Result<Option<String>, ()> {
    match status {
        Some(200) => Ok(Some(url)),
        Some(404 | 410) => Ok(None),
        _ => Err(()),
    }
}

fn verified(url: String) -> Option<String> {
    (crate::service::net::http::head_status(&url).ok()? == 200).then_some(url)
}

// MARK: Source-specific

/// A coin's artwork by CoinGecko id, for ids outside the snapshot.
fn coingecko_icon_by_id(id: &str) -> Result<Option<String>, ()> {
    coin_directory()?.artwork_of(id).map_err(|_| ())
}

struct DexPairIcon {
    image: Option<String>,
    base_symbol: Option<String>,
}

/// DEXScreener's own artwork for a pair, and the real ticker behind its address.
fn dex_pair_icon(address: &str) -> Result<Option<DexPairIcon>, ()> {
    let query = address.trim();
    if query.is_empty() {
        return Ok(None);
    }
    let url = format!("{DEXSCREENER}/search?q={query}");
    let body =
        crate::service::net::http::get_text(&url, &[], crate::service::net::http::Retry::Transient)
            .map_err(|_| ())?;
    Ok(parse_dex_pair(&body))
}

fn parse_dex_pair(body: &str) -> Option<DexPairIcon> {
    let value: Value = serde_json::from_str(body).ok()?;
    let pairs = value.get("pairs")?.as_array()?;
    let first = pairs.first()?;
    Some(DexPairIcon {
        image: pairs
            .iter()
            .find_map(|pair| pair.pointer("/info/imageUrl").and_then(Value::as_str))
            .map(str::to_owned),
        base_symbol: first
            .pointer("/baseToken/symbol")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_stored_before_perpetuals_asked_their_listing_is_not_read_again() {
        let old = |source: DataSource, ticker: &str| {
            format!("{}:{}", source.watchlist_slug(), ticker.to_lowercase())
        };
        let perpetual = "CATUSDT.P";
        assert_ne!(
            key(DataSource::Binance, perpetual),
            old(DataSource::Binance, perpetual)
        );
        assert_eq!(
            key(DataSource::Binance, "CATUSDT"),
            old(DataSource::Binance, "CATUSDT")
        );
    }

    #[test]
    fn an_option_is_drawn_with_the_artwork_of_what_it_is_on() {
        let of = |ticker| company_ticker(DataSource::Yahoo, ticker);
        assert_eq!(of("AAPL261218C00200000"), "AAPL");
        assert_eq!(of("BRK-B"), "BRK-B");
    }

    use crate::service::cache::disk::DiskCache;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicI64, Ordering};

    const DAY_MS: i64 = 86_400_000;

    /// A lookup cache in memory with a clock the test moves.
    fn store() -> (LookupCache, Arc<AtomicI64>) {
        let disk: &'static DiskCache = Box::leak(Box::new(DiskCache::disabled()));
        let clock = Arc::new(AtomicI64::new(1_000 * DAY_MS));
        let reader = Arc::clone(&clock);
        let store = LookupCache::for_tests(disk, Box::new(move || reader.load(Ordering::Relaxed)));
        (store, clock)
    }

    fn seeded(store: &LookupCache) -> Entry {
        let mut entry = Entry::default();
        seed(&mut entry, "binance:btcusdt", store);
        entry
    }

    #[test]
    fn a_stored_artwork_is_known_on_the_first_look() {
        let (store, clock) = store();
        store.put(URL_NAMESPACE, "binance:btcusdt", &Some("https://x/btc.png"));
        let entry = seeded(&store);
        assert_eq!(entry.url.as_deref(), Some("https://x/btc.png"));
        assert!(!entry.revalidate && entry.seeded);

        // Past `URL_TTL` it still shows, and is looked up again behind it.
        clock.fetch_add(31 * DAY_MS, Ordering::Relaxed);
        let entry = seeded(&store);
        assert_eq!(entry.url.as_deref(), Some("https://x/btc.png"));
        assert!(entry.revalidate);
    }

    #[test]
    fn a_stored_miss_holds_for_a_day_then_the_chain_runs_again() {
        let (store, clock) = store();
        store.put(URL_NAMESPACE, "binance:btcusdt", &None::<String>);
        clock.fetch_add(DAY_MS / 2, Ordering::Relaxed);
        let entry = seeded(&store);
        assert!(entry.url.is_none());
        assert!(
            entry
                .retry_after
                .is_some_and(|after| after > Instant::now())
        );

        clock.fetch_add(DAY_MS, Ordering::Relaxed);
        let entry = seeded(&store);
        assert!(entry.url.is_none() && entry.retry_after.is_none());
    }

    #[test]
    fn nothing_stored_leaves_the_entry_to_be_resolved() {
        let (store, _) = store();
        let entry = seeded(&store);
        assert!(entry.url.is_none() && entry.retry_after.is_none() && !entry.revalidate);
    }

    #[test]
    fn a_found_artwork_is_stored_and_a_clean_miss_too_but_a_failure_is_not() {
        let (store, _) = store();
        let mut found = Entry::default();
        finish(
            &mut found,
            "k:found",
            Some("https://x/a.png".into()),
            false,
            &store,
        );
        assert_eq!(found.url.as_deref(), Some("https://x/a.png"));
        let hit = store.get::<Option<String>>(URL_NAMESPACE, "k:found", URL_TTL);
        assert_eq!(hit.unwrap().value.as_deref(), Some("https://x/a.png"));

        let mut missed = Entry::default();
        finish(&mut missed, "k:missed", None, false, &store);
        assert!(missed.retry_after.is_some());
        let hit = store.get::<Option<String>>(URL_NAMESPACE, "k:missed", URL_TTL);
        assert_eq!(hit.unwrap().value, None);

        let mut failed = Entry::default();
        finish(&mut failed, "k:failed", None, true, &store);
        assert!(failed.retry_after.is_some(), "retried soon");
        assert!(
            store
                .get::<Option<String>>(URL_NAMESPACE, "k:failed", URL_TTL)
                .is_none()
        );
    }

    #[test]
    fn re_resolving_a_stored_artwork_that_now_finds_nothing_keeps_showing_it() {
        let (store, _) = store();
        let mut entry = Entry {
            url: Some("https://x/old.png".into()),
            revalidate: true,
            resolving: true,
            ..Entry::default()
        };
        finish(&mut entry, "k:old", None, false, &store);
        assert_eq!(entry.url.as_deref(), Some("https://x/old.png"));
        assert!(!entry.revalidate && !entry.resolving);
        assert!(
            store
                .get::<Option<String>>(URL_NAMESPACE, "k:old", URL_TTL)
                .is_none(),
            "the stored artwork is not overwritten by a miss"
        );

        finish(
            &mut entry,
            "k:old",
            Some("https://x/new.png".into()),
            false,
            &store,
        );
        assert_eq!(entry.url.as_deref(), Some("https://x/new.png"));
    }

    #[test]
    fn the_first_look_does_not_resolve_what_is_already_stored() {
        // The global store is memory-only under test: this is the public path end to end.
        let cache_key = key(DataSource::Binance, "PERSISTEDTESTUSDT");
        lookup::shared().put(URL_NAMESPACE, &cache_key, &Some("https://x/p.png"));
        assert_eq!(
            get_url(DataSource::Binance, "PERSISTEDTESTUSDT").as_deref(),
            Some("https://x/p.png")
        );
        request(DataSource::Binance, "PERSISTEDTESTUSDT");
        let guard = cache().lock().unwrap();
        // (Another test may have cleared the map meanwhile; either way nothing is resolving.)
        assert!(
            !guard.get(&cache_key).is_some_and(|entry| entry.resolving),
            "no lookup was started"
        );
    }

    #[test]
    fn artwork_once_stored_for_a_grain_is_no_longer_shown() {
        for (market, shown) in [("CORN_USD", false), ("BTC_USD", true)] {
            let cache_key = key(DataSource::Oanda, market);
            cache().lock().unwrap().insert(
                cache_key,
                Entry {
                    url: Some("https://x/coin.png".into()),
                    seeded: true,
                    ..Entry::default()
                },
            );
            assert_eq!(
                get_url(DataSource::Oanda, market).is_some(),
                shown,
                "{market}"
            );
        }
    }

    #[test]
    fn clearing_memory_forgets_what_was_resolved() {
        let cache_key = key(DataSource::Binance, "CLEARTESTUSDT");
        cache().lock().unwrap().insert(
            cache_key.clone(),
            Entry {
                url: Some("https://x/c.png".into()),
                seeded: true,
                ..Entry::default()
            },
        );
        clear_memory();
        assert!(!cache().lock().unwrap().contains_key(&cache_key));
    }

    #[test]
    fn binance_base_drops_any_known_quote() {
        for (symbol, base) in [
            ("BTCUSDT", "btc"),
            ("XRPBTC", "xrp"),
            ("SOLBNB", "sol"),
            ("ETHFDUSD", "eth"),
            ("SEIUSDT", "sei"),
        ] {
            assert_eq!(base_symbol(DataSource::Binance, symbol), base);
        }
        assert_eq!(base_symbol(DataSource::Coinbase, "SEI-USD"), "sei");
        assert_eq!(base_symbol(DataSource::Okx, "SEI-USDT"), "sei");
        assert_eq!(base_symbol(DataSource::Kraken, "SEI/USD"), "sei");
        assert_eq!(base_symbol(DataSource::Bybit, "SEIUSDT"), "sei");
        assert_eq!(base_symbol(DataSource::Gate, "SEI_USDT"), "sei");
        assert_eq!(base_symbol(DataSource::Mexc, "SEIUSDT"), "sei");
    }

    #[test]
    fn a_dex_pair_gives_its_artwork_and_the_real_ticker() {
        let body = r#"{"pairs":[
            {"baseToken":{"symbol":"MCADE"},"info":null},
            {"baseToken":{"symbol":"MCADE"},"info":{"imageUrl":"https://x/mcade.png"}}
        ]}"#;
        let pair = parse_dex_pair(body).expect("pair");
        assert_eq!(pair.image.as_deref(), Some("https://x/mcade.png"));
        assert_eq!(pair.base_symbol.as_deref(), Some("MCADE"));
        assert!(parse_dex_pair(r#"{"pairs":[]}"#).is_none());
        assert!(parse_dex_pair(r#"{"pairs":null}"#).is_none());
    }

    #[test]
    fn only_ticker_shaped_strings_are_searched() {
        assert!(is_plausible_symbol("sei"));
        assert!(is_plausible_symbol("mcade"));
        assert!(!is_plausible_symbol(""));
        assert!(!is_plausible_symbol("5zpyutju9ee6jfymdgok"));
        assert!(!is_plausible_symbol("so-l"));
    }

    #[test]
    fn a_share_class_is_a_stock_ticker_and_odd_text_is_not() {
        for ticker in ["AAPL", "BRK.B", "BRK-B", "CRWV", "BF.A"] {
            assert!(is_stock_ticker(ticker), "{ticker}");
        }
        for ticker in [
            "",
            ".B",
            "BRK.",
            "BRK.B.C",
            "BRK B",
            "BRK/B",
            "../x",
            "AAAAAAAAAAAAA",
        ] {
            assert!(!is_stock_ticker(ticker), "{ticker}");
        }
    }

    #[test]
    fn a_listing_abroad_keeps_its_class_or_unit_and_its_suffix() {
        for ticker in [
            "RY.TO",
            "BBD-B.TO",
            "AP-UN.TO",
            "ENB-PF-A.TO",
            "DLR-U.TO",
            "DEF.V",
            "DCAM.PA",
            "3USL.MI",
        ] {
            assert!(is_stock_ticker(ticker), "{ticker}");
        }
        // Only a supported suffix makes room for a second separator.
        for ticker in ["AP-UN.XX", "AP-UN-A", ".TO", "-UN.TO", "AP-.TO", "A/B-C.TO"] {
            assert!(!is_stock_ticker(ticker), "{ticker}");
        }
    }

    #[test]
    fn a_miss_is_final_only_when_no_set_failed() {
        let url = || Some("https://example.test/ANT.png".to_owned());
        assert_eq!(first_found([Ok(None), Ok(None)]), (None, false));
        // A set that could not answer, with the other saying none: retried soon, not cached.
        assert_eq!(first_found([Err(()), Ok(None)]), (None, true));
        assert_eq!(first_found([Ok(None), Err(())]), (None, true));
        // Any set having it is the answer, whatever the other did.
        assert_eq!(first_found([Err(()), Ok(url())]), (url(), false));
        let mut asked = 0;
        let found = first_found(std::iter::from_fn(|| {
            asked += 1;
            Some(Ok(url()))
        }));
        assert_eq!(found, (url(), false));
        assert_eq!(
            asked, 1,
            "the second set is not asked once the first has it"
        );
    }

    #[test]
    fn only_a_404_or_410_says_there_is_no_artwork() {
        let url = || "https://example.test/ANT.png".to_owned();
        assert_eq!(verdict(Some(200), url()), Ok(Some(url())));
        assert_eq!(verdict(Some(404), url()), Ok(None));
        assert_eq!(verdict(Some(410), url()), Ok(None));
        // A refusal, a server fault, a rate limit and no answer at all say nothing of the ticker.
        for status in [Some(403), Some(429), Some(500), Some(503), None] {
            assert_eq!(verdict(status, url()), Err(()), "{status:?}");
        }
    }

    #[test]
    fn lookups_for_a_long_list_share_a_few_threads() {
        const MARKETS: usize = 200;
        let (ran_on, threads) = std::sync::mpsc::channel();
        for market in 0..MARKETS {
            let ran_on = ran_on.clone();
            // No entry under this key, so the answer is dropped and nothing is stored.
            look_up(format!("test:{market}"), move || {
                let _ = ran_on.send(std::thread::current().id());
                (None, false).into()
            });
        }
        drop(ran_on);
        let threads: std::collections::HashSet<_> = threads.iter().collect();
        assert!(
            (1..=work_queue::ICON_LOOKUPS).contains(&threads.len()),
            "{MARKETS} lookups ran on {} threads",
            threads.len()
        );
    }
}
