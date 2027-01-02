//! Binance's lists of tradable markets, one per market kind, and the search over them.

use super::Binance;
use super::endpoints::{Endpoints, endpoints};
use crate::catalog::search;
use crate::error::ProviderError;
use crate::ports::http::Request;
use crate::venue::price_steps::PriceSteps;
use crate::venue::search::{Found, SearchResult, TraditionalListings};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::grammar::perpetual::{join_market, split_market};
use degenview_market_core::market::search_text::normalize;
use degenview_market_core::market::traditional::TraditionalAsset;
use degenview_market_core::{DataSource, InstrumentId, Listing};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

impl Binance {
    /// The hits of both markets ([`search::both_markets`]). `BTC-USDT` and `btc/usdt` find
    /// `BTCUSDT`: Binance writes no separator.
    pub(super) fn search(&self, query: &str) -> Result<Found, ProviderError> {
        crate::open_interest::search(query, |query| self.search_pairs(query))
    }

    fn search_pairs(&self, query: &str) -> Result<Found, ProviderError> {
        let needle = normalize(query);
        search::both_markets(query, |market| {
            let endpoints = endpoints(market);
            let pairs = self
                .catalog(market)
                .get(|| self.download_pairs(endpoints))?;
            Ok(matching_pairs(&pairs, &needle, market))
        })
    }

    /// The price step of `pair` on `market`, from its list of markets; `None` for a pair the list
    /// does not hold, though it was looked at anew where it could have missed a listing. A list
    /// that could not be brought up to date is an error for such a pair.
    pub(crate) fn tick_size(
        &self,
        market: Market,
        pair: &str,
    ) -> Result<Option<String>, ProviderError> {
        let endpoints = endpoints(market);
        let pairs = self.catalog(market).get_listing(
            |listed| listed.symbol == pair && listed.tick.is_some(),
            || self.download_pairs(endpoints),
        )?;
        Ok(step_of(&pairs, pair))
    }

    fn download_pairs(&self, endpoints: &Endpoints) -> Result<Vec<Pair>, ProviderError> {
        // Spot's whole list weighs 20, the futures API's 1.
        let weight = if endpoints.listing == Listing::BINANCE_PERPETUAL {
            1
        } else {
            20
        };
        let body = self.http.fetch(
            endpoints.listing,
            &Request::get(endpoints.exchange_info_url)
                .max_body_bytes(EXCHANGE_INFO_MAX_BYTES)
                .statuses(super::RATE_STATUSES)
                .paced(super::pace(endpoints.listing, weight)),
        )?;
        parse_pairs(endpoints.listing, &body, endpoints.lists)
    }
}

impl PriceSteps for Binance {
    fn price_step(&self, symbol: &str) -> Result<Option<f64>, ProviderError> {
        let (pair, market) = split_market(symbol);
        let endpoints = endpoints(market);
        let pairs = self.catalog(market).get_listing_paced(
            |listed| listed.symbol == pair && listed.tick.is_some(),
            || self.download_pairs(endpoints),
        )?;
        Ok(step_of(&pairs, pair).and_then(|tick| search::parse_step(&tick)))
    }
}

impl TraditionalListings for Binance {
    fn traditional_listings(&self) -> Result<HashMap<String, TraditionalAsset>, ProviderError> {
        let endpoints = endpoints(Market::Perpetual);
        let pairs = self
            .catalog(Market::Perpetual)
            .get(|| self.download_pairs(endpoints))?;
        Ok(pairs
            .iter()
            .filter_map(|pair| {
                let symbol = join_market(&pair.symbol, Market::Perpetual);
                Some((symbol, pair.traditional.clone()?))
            })
            .collect())
    }

    fn traditional_listing(&self, symbol: &str) -> Result<Option<TraditionalAsset>, ProviderError> {
        let (pair, market) = split_market(symbol);
        if market != Market::Perpetual {
            return Ok(None);
        }
        let endpoints = endpoints(market);
        let pairs = self.catalog(market).get_listing(
            |listed| listed.symbol == pair,
            || self.download_pairs(endpoints),
        )?;
        Ok(pairs
            .iter()
            .find(|listed| listed.symbol == pair)
            .and_then(|listed| listed.traditional.clone()))
    }
}

/// The listed markets whose name contains `needle` (letters and digits, upper case). A
/// perpetual's name ends in its suffix, so `btcusdt.p` finds it.
fn matching_pairs(pairs: &[Pair], needle: &str, market: Market) -> Vec<SearchResult> {
    pairs
        .iter()
        .filter_map(|pair| {
            let symbol = join_market(&pair.symbol, market);
            normalize(&symbol).contains(needle).then(|| {
                SearchResult::new(DataSource::Binance, symbol.clone(), symbol)
                    .pair(pair.base.clone(), pair.quote.clone())
            })
        })
        .collect()
}

/// One tradable market from `exchangeInfo`: all the search needs of it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Pair {
    symbol: String,
    base: String,
    quote: String,
    /// The smallest step the price moves in, as written.
    #[serde(default)]
    tick: Option<String>,
    /// Set for a perpetual of a stock, fund, commodity or currency, not of a coin.
    #[serde(default)]
    traditional: Option<TraditionalAsset>,
}

/// What a `TRADIFI_PERPETUAL` of `base` is. `underlyingType` `EQUITY` is a US listing, whose
/// ticker is the base; `HK_EQUITY`, `KR_EQUITY`, `COMMODITY` and the rest are not. The list names
/// none of them.
fn traditional_asset(entry: &Value, base: &str) -> TraditionalAsset {
    let kind = entry.get("underlyingType").and_then(Value::as_str);
    TraditionalAsset {
        us_ticker: (kind == Some("EQUITY")).then(|| base.to_owned()),
        name: None,
    }
}

/// What this one download may read: six times the spot list of today, so listings can grow
/// without breaking search. The shared 8 MiB limit stays for every other call.
const EXCHANGE_INFO_MAX_BYTES: u64 = 16 * 1024 * 1024;

fn price_step(entry: &Value) -> Option<String> {
    entry
        .get("filters")?
        .as_array()?
        .iter()
        .find(|filter| filter.get("filterType").and_then(Value::as_str) == Some("PRICE_FILTER"))?
        .get("tickSize")?
        .as_str()
        .map(str::to_owned)
}

fn step_of(pairs: &[Pair], symbol: &str) -> Option<String> {
    pairs
        .iter()
        .find(|pair| pair.symbol == symbol)?
        .tick
        .clone()
}

pub(super) fn is_trading(entry: &Value) -> bool {
    entry.get("status").and_then(Value::as_str) == Some("TRADING")
}

/// A trading perpetual, of a coin or of a traditional asset, not a dated future. One whose name
/// the app would read as something else (a quote it does not know) is left out
/// rather than offered and then asked for under another name.
pub(super) fn is_trading_perpetual(entry: &Value) -> bool {
    let perpetual = matches!(
        entry.get("contractType").and_then(Value::as_str),
        Some("PERPETUAL" | "TRADIFI_PERPETUAL")
    );
    let named = entry
        .get("symbol")
        .and_then(Value::as_str)
        .is_some_and(|pair| {
            let symbol = join_market(pair, Market::Perpetual);
            InstrumentId::new(DataSource::Binance, symbol.as_str()).canonical_symbol() == symbol
        });
    perpetual && named && is_trading(entry)
}

fn parse_pairs(
    listing: Listing,
    body: &str,
    lists: fn(&Value) -> bool,
) -> Result<Vec<Pair>, ProviderError> {
    let value: Value =
        serde_json::from_str(body).map_err(|error| ProviderError::malformed(listing, error))?;
    Ok(value
        .get("symbols")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|symbol| lists(symbol))
        .filter_map(|symbol| {
            let base = symbol.get("baseAsset")?.as_str()?;
            Some(Pair {
                symbol: symbol.get("symbol")?.as_str()?.to_owned(),
                base: base.to_owned(),
                quote: symbol.get("quoteAsset")?.as_str()?.to_owned(),
                tick: price_step(symbol),
                traditional: (symbol.get("contractType").and_then(Value::as_str)
                    == Some("TRADIFI_PERPETUAL"))
                .then(|| traditional_asset(symbol, base)),
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::search::HITS;
    use crate::error::ErrorKind;
    use crate::ports::fakes::Rig;
    use crate::ports::http::Error;
    use crate::venue::search::{Cut, Order, SymbolSearch};

    #[test]
    fn a_pair_is_found_however_it_is_separated() {
        let pairs = vec![
            Pair {
                symbol: "BTCUSDT".into(),
                base: "BTC".into(),
                quote: "USDT".into(),
                tick: None,
                traditional: None,
            },
            Pair {
                symbol: "ETHBTC".into(),
                base: "ETH".into(),
                quote: "BTC".into(),
                tick: None,
                traditional: None,
            },
        ];
        for query in ["btcusdt", "BTC-USDT", "btc/usdt", "BTC USDT"] {
            let found = matching_pairs(&pairs, &normalize(query), Market::Spot);
            assert_eq!(found.len(), 1, "{query}");
            assert_eq!(found[0].symbol, "BTCUSDT");
        }
        assert_eq!(matching_pairs(&pairs, "BTC", Market::Spot).len(), 2);
    }

    fn venue(rig: &Rig) -> Binance {
        Binance::new(&rig.context())
    }

    #[test]
    fn the_market_list_asks_for_trading_pairs_only_under_its_own_limit() {
        let rig = Rig::new();
        rig.http.on(
            "exchangeInfo",
            r#"{"symbols":[
                {"symbol":"BTCUSDT","status":"TRADING","baseAsset":"BTC","quoteAsset":"USDT"}
            ]}"#,
        );
        let pairs = venue(&rig)
            .download_pairs(endpoints(Market::Spot))
            .expect("pairs");
        assert_eq!(pairs.len(), 1);

        let sent = rig.http.sent();
        assert_eq!(sent.len(), 1);
        let (url, max_bytes) = (&sent[0].url, sent[0].max_body_bytes.expect("a limit"));
        assert!(url.starts_with("https://api.binance.com/api/v3/exchangeInfo?"));
        assert!(url.contains("symbolStatus=TRADING"));
        assert!(url.contains("showPermissionSets=false"));
        // Room for the list to grow past today's 2.6 MB, but not the shared limit's job.
        assert!(max_bytes > 8 * 1024 * 1024);
        assert!(max_bytes <= 32 * 1024 * 1024);

        // A too-large answer is still an error and not a partial list.
        let rig = Rig::new();
        rig.http
            .fail("exchangeInfo", Error::BodyTooLarge(EXCHANGE_INFO_MAX_BYTES));
        assert_eq!(
            venue(&rig)
                .download_pairs(endpoints(Market::Spot))
                .expect_err("fails"),
            ProviderError::http(
                Listing::spot(DataSource::Binance),
                Error::BodyTooLarge(EXCHANGE_INFO_MAX_BYTES)
            )
        );
    }

    #[test]
    fn a_400_to_the_market_list_names_no_unknown_market() {
        let rig = Rig::new();
        rig.http.fail("exchangeInfo", Error::Status(400));
        let refused = venue(&rig).download_pairs(endpoints(Market::Spot));
        assert_eq!(
            refused.expect_err("fails").kind,
            ErrorKind::Transport(Error::Status(400))
        );
    }

    #[test]
    fn both_lists_are_searched_and_each_is_downloaded_once_a_day() {
        let rig = Rig::new();
        rig.http.on(
            "api.binance.com/api/v3/exchangeInfo",
            r#"{"symbols":[
                {"symbol":"BTCUSDT","status":"TRADING","baseAsset":"BTC","quoteAsset":"USDT"}]}"#,
        );
        rig.http.on(
            "fapi.binance.com/fapi/v1/exchangeInfo",
            r#"{"symbols":[
                {"symbol":"BTCUSDT","status":"TRADING","contractType":"PERPETUAL","baseAsset":"BTC","quoteAsset":"USDT"}]}"#,
        );
        let binance = venue(&rig);
        let found = binance.search_tickers("btc").expect("hits").hits;
        let mut symbols: Vec<&str> = found.iter().map(|hit| hit.symbol.as_str()).collect();
        symbols.sort_unstable();
        assert_eq!(symbols, ["BTCUSDT", "BTCUSDT.P"]);
        binance.search_tickers("btc-usdt").expect("hits");
        venue(&rig).search_tickers("btc").expect("hits");
        assert_eq!(rig.http.urls().len(), 2);
    }

    #[test]
    fn a_price_step_comes_from_the_markets_own_list_which_is_not_asked_again_for_a_missing_pair() {
        let rig = Rig::new();
        rig.http.on(
            "fapi.binance.com/fapi/v1/exchangeInfo",
            r#"{"symbols":[
                {"symbol":"BTCUSDT","status":"TRADING","contractType":"PERPETUAL","baseAsset":"BTC","quoteAsset":"USDT",
                 "filters":[{"filterType":"PRICE_FILTER","tickSize":"0.10"}]}]}"#,
        );
        let binance = venue(&rig);
        assert_eq!(
            binance.tick_size(Market::Perpetual, "BTCUSDT"),
            Ok(Some("0.10".to_owned()))
        );
        // The list was just downloaded: what it lacks does not exist yet, and costs no request.
        assert_eq!(binance.tick_size(Market::Perpetual, "NEWUSDT"), Ok(None));
        assert_eq!(rig.http.urls().len(), 1);
    }

    #[test]
    fn the_catalog_keeps_only_trading_markets_with_all_their_fields() {
        let body = r#"{"symbols":[
            {"symbol":"BTCUSDT","status":"TRADING","baseAsset":"BTC","quoteAsset":"USDT"},
            {"symbol":"LUNAUSDT","status":"BREAK","baseAsset":"LUNA","quoteAsset":"USDT"},
            {"symbol":"NOQUOTE","status":"TRADING","baseAsset":"X"}
        ]}"#;
        let pairs =
            parse_pairs(Listing::spot(DataSource::Binance), body, is_trading).expect("pairs");
        assert_eq!(pairs.len(), 1);
        assert_eq!(
            (
                pairs[0].symbol.as_str(),
                pairs[0].base.as_str(),
                pairs[0].quote.as_str()
            ),
            ("BTCUSDT", "BTC", "USDT")
        );
        assert!(parse_pairs(Listing::spot(DataSource::Binance), "not json", is_trading).is_err());
        assert!(
            parse_pairs(Listing::spot(DataSource::Binance), "{}", is_trading)
                .expect("no symbols")
                .is_empty()
        );
    }

    #[test]
    fn a_perpetual_is_found_and_named_with_its_suffix() {
        let pairs = vec![Pair {
            symbol: "BTCUSDT".into(),
            base: "BTC".into(),
            quote: "USDT".into(),
            tick: None,
            traditional: None,
        }];
        for query in ["btc", "btcusdt", "BTCUSDT.P", "btc/usdt"] {
            let found = matching_pairs(&pairs, &normalize(query), Market::Perpetual);
            assert_eq!(found.len(), 1, "{query}");
            assert_eq!(found[0].full_symbol, "BTCUSDT.P");
            assert_eq!(found[0].market(), Market::Perpetual);
            assert_eq!(found[0].base_asset(), "BTC");
        }
        assert!(matching_pairs(&pairs, "BTCUSDTP", Market::Spot).is_empty());
    }

    #[test]
    fn the_futures_list_keeps_perpetuals_the_app_can_name() {
        let body = r#"{"symbols":[
            {"symbol":"BTCUSDT","status":"TRADING","contractType":"PERPETUAL","baseAsset":"BTC","quoteAsset":"USDT"},
            {"symbol":"TSLAUSDT","status":"TRADING","contractType":"TRADIFI_PERPETUAL","baseAsset":"TSLA","quoteAsset":"USDT"},
            {"symbol":"SUSDT","status":"TRADING","contractType":"PERPETUAL","baseAsset":"S","quoteAsset":"USDT"},
            {"symbol":"BTCUSDT_261225","status":"TRADING","contractType":"CURRENT_QUARTER","baseAsset":"BTC","quoteAsset":"USDT"},
            {"symbol":"LUNAUSDT","status":"SETTLING","contractType":"PERPETUAL","baseAsset":"LUNA","quoteAsset":"USDT"},
            {"symbol":"BTCXYZ","status":"TRADING","contractType":"PERPETUAL","baseAsset":"BTC","quoteAsset":"XYZ"}
        ]}"#;
        let pairs =
            parse_pairs(Listing::BINANCE_PERPETUAL, body, is_trading_perpetual).expect("pairs");
        let symbols: Vec<&str> = pairs.iter().map(|pair| pair.symbol.as_str()).collect();
        assert_eq!(symbols, ["BTCUSDT", "TSLAUSDT", "SUSDT"]);
    }

    #[test]
    fn the_price_step_is_the_named_markets_own() {
        let body = r#"{"symbols":[
            {"symbol":"ETHUSDT","status":"TRADING","contractType":"PERPETUAL","baseAsset":"ETH","quoteAsset":"USDT","filters":[{"filterType":"PRICE_FILTER","tickSize":"0.01"}]},
            {"symbol":"BTCUSDT","status":"TRADING","contractType":"PERPETUAL","baseAsset":"BTC","quoteAsset":"USDT","filters":[{"filterType":"LOT_SIZE"},{"filterType":"PRICE_FILTER","tickSize":"0.10"}]}
        ]}"#;
        let pairs =
            parse_pairs(Listing::BINANCE_PERPETUAL, body, is_trading_perpetual).expect("pairs");
        assert_eq!(step_of(&pairs, "BTCUSDT").as_deref(), Some("0.10"));
        assert_eq!(step_of(&pairs, "NOPEUSDT"), None);
    }

    #[test]
    fn an_unreadable_list_names_the_list_that_was_asked() {
        let perpetual = parse_pairs(Listing::BINANCE_PERPETUAL, "not json", is_trading_perpetual);
        assert_eq!(
            perpetual.expect_err("fails").venue,
            Listing::BINANCE_PERPETUAL
        );
    }

    #[test]
    fn the_hits_of_both_markets_are_for_the_app_to_rank_together_and_cut_to_twenty_each() {
        let rig = Rig::new();
        rig.http.on(
            "api.binance.com/api/v3/exchangeInfo",
            r#"{"symbols":[
                {"symbol":"ETHBTC","status":"TRADING","baseAsset":"ETH","quoteAsset":"BTC"},
                {"symbol":"WBTCUSDT","status":"TRADING","baseAsset":"WBTC","quoteAsset":"USDT"},
                {"symbol":"BTCEUR","status":"TRADING","baseAsset":"BTC","quoteAsset":"EUR"},
                {"symbol":"BTCUSDT","status":"TRADING","baseAsset":"BTC","quoteAsset":"USDT"}]}"#,
        );
        rig.http.on(
            "fapi.binance.com/fapi/v1/exchangeInfo",
            r#"{"symbols":[
                {"symbol":"BTCUSDC","status":"TRADING","contractType":"PERPETUAL","baseAsset":"BTC","quoteAsset":"USDC"},
                {"symbol":"BTCUSDT","status":"TRADING","contractType":"PERPETUAL","baseAsset":"BTC","quoteAsset":"USDT"}]}"#,
        );
        let binance = venue(&rig);
        let found = binance.search_tickers("btc-usdt").expect("hits");
        assert_eq!(found.order, Order::ranked("BTCUSDT"));
        assert_eq!(found.cut, Cut::OfEachMarket(HITS));
        assert!(!found.hits.is_empty());
    }

    #[test]
    fn a_perpetual_of_a_traditional_asset_is_told_from_a_coins() {
        let rig = Rig::new();
        rig.http.on(
            "exchangeInfo",
            r#"{"symbols":[
                {"symbol":"CATUSDT","status":"TRADING","contractType":"TRADIFI_PERPETUAL","underlyingType":"EQUITY","baseAsset":"CAT","quoteAsset":"USDT"},
                {"symbol":"BYDUSDT","status":"TRADING","contractType":"TRADIFI_PERPETUAL","underlyingType":"HK_EQUITY","baseAsset":"BYD","quoteAsset":"USDT"},
                {"symbol":"XAUUSDT","status":"TRADING","contractType":"TRADIFI_PERPETUAL","underlyingType":"COMMODITY","baseAsset":"XAU","quoteAsset":"USDT"},
                {"symbol":"BTCUSDT","status":"TRADING","contractType":"PERPETUAL","baseAsset":"BTC","quoteAsset":"USDT"}]}"#,
        );
        let venue = venue(&rig);
        let asset = |us_ticker: Option<&str>, name: Option<&str>| TraditionalAsset {
            us_ticker: us_ticker.map(str::to_owned),
            name: name.map(str::to_owned),
        };
        let listed = venue.traditional_listings().expect("listings");
        assert_eq!(
            listed,
            HashMap::from([
                ("CATUSDT.P".to_owned(), asset(Some("CAT"), None)),
                ("BYDUSDT.P".to_owned(), asset(None, None)),
                ("XAUUSDT.P".to_owned(), asset(None, None)),
            ])
        );
        assert_eq!(
            venue.traditional_listing("CATUSDT.P"),
            Ok(listed.get("CATUSDT.P").cloned())
        );
        assert_eq!(venue.traditional_listing("BTCUSDT.P"), Ok(None));
        assert_eq!(venue.traditional_listing("CATUSDT"), Ok(None));
    }
}
