//! Bybit's lists of trading markets, one per market kind, and the search over them. The perpetuals'
//! holds both their categories.

use super::wire::{Category, listing, result_of};
use super::{BASE_URL, Bybit};
use crate::catalog::search::{self, ListedMarket};
use crate::error::ProviderError;
use crate::venue::price_steps::PriceSteps;
use crate::venue::search::{Found, SymbolSearch, TraditionalListings};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::grammar::perpetual::{join_market, split_market};
use degenview_market_core::market::traditional::TraditionalAsset;
use degenview_market_core::{DataSource, InstrumentId};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

impl SymbolSearch for Bybit {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        crate::open_interest::search(query, |query| {
            search::both_markets(query, |market| {
                let list = || self.catalog(market).get(|| self.download_pairs(market));
                Ok(search::find(query, list)?.hits)
            })
        })
    }
}

/// One tradable market from `instruments-info`: all the search needs of it. `id` is the app's
/// name of it, which for a perpetual ends in `.P`.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Pair {
    id: String,
    base: String,
    quote: String,
    /// Set for a perpetual of a stock, fund, commodity or currency, not of a coin.
    #[serde(default)]
    traditional: Option<TraditionalAsset>,
    /// The smallest step its price moves in, as written.
    #[serde(default)]
    tick: Option<String>,
}

impl ListedMarket for Pair {
    const SOURCE: DataSource = DataSource::Bybit;

    fn id(&self) -> &str {
        &self.id
    }

    fn price_step(&self) -> Option<&str> {
        self.tick.as_deref()
    }

    fn sides(&self) -> Option<(&str, &str)> {
        Some((&self.base, &self.quote))
    }
}

/// The most pages of a category's list followed: each (509 spot, 950 linear, 23 inverse) fits one
/// page of 1,000.
const CATALOG_PAGES: usize = 10;

impl Bybit {
    fn download_pairs(&self, market: Market) -> Result<Vec<Pair>, ProviderError> {
        let mut pairs = Vec::new();
        for &category in Category::all(market) {
            let mut cursor = String::new();
            for _ in 0..CATALOG_PAGES {
                let name = category.name();
                let url = format!("{BASE_URL}/instruments-info?category={name}&limit=1000{cursor}");
                let (page, next) = parse_pairs(category, market, &self.get(market, &url)?)?;
                pairs.extend(page);
                match next {
                    Some(next) => cursor = format!("&cursor={next}"),
                    None => break,
                }
            }
        }
        Ok(pairs)
    }
}

impl TraditionalListings for Bybit {
    fn traditional_listings(&self) -> Result<HashMap<String, TraditionalAsset>, ProviderError> {
        let pairs = self
            .catalog(Market::Perpetual)
            .get(|| self.download_pairs(Market::Perpetual))?;
        Ok(pairs
            .iter()
            .filter_map(|pair| Some((pair.id.clone(), pair.traditional.clone()?)))
            .collect())
    }

    fn traditional_listing(&self, symbol: &str) -> Result<Option<TraditionalAsset>, ProviderError> {
        if split_market(symbol).1 != Market::Perpetual {
            return Ok(None);
        }
        let pairs = self.catalog(Market::Perpetual).get_listing(
            |listed| listed.id == symbol,
            || self.download_pairs(Market::Perpetual),
        )?;
        Ok(pairs
            .iter()
            .find(|listed| listed.id == symbol)
            .and_then(|listed| listed.traditional.clone()))
    }
}

/// A perpetual of `category` with a name the app can write and would ask for in that category. The
/// lists also hold dated futures, and the linear one the USDC perpetuals Bybit calls `BTCPERP`,
/// which the app would read as another market.
fn is_nameable_perpetual(category: Category, row: &Value) -> bool {
    let contract = match category {
        Category::Spot => return false,
        Category::Linear => "LinearPerpetual",
        Category::Inverse => "InversePerpetual",
    };
    row.get("contractType").and_then(Value::as_str) == Some(contract)
        && row
            .get("symbol")
            .and_then(Value::as_str)
            .is_some_and(|pair| {
                let symbol = join_market(pair, Market::Perpetual);
                InstrumentId::new(DataSource::Bybit, symbol.as_str()).canonical_symbol() == symbol
                    && Category::of(Market::Perpetual, pair) == category
            })
}

/// What a row whose `symbolType` is not a coin's is. A share or fund of the US market
/// (`marketRegion`) carries its ticker there, which need not be its base (`CATSTOCK` is `CAT`).
fn traditional_asset<'a>(field: &impl Fn(&str) -> Option<&'a str>) -> Option<TraditionalAsset> {
    let listed_fund_or_share = match field("symbolType")? {
        "stock" | "ETF" => true,
        "commodity" | "forex" => false,
        _ => return None,
    };
    Some(TraditionalAsset {
        us_ticker: (listed_fund_or_share && field("marketRegion") == Some("US"))
            .then(|| field("underlyingTicker"))
            .flatten()
            .map(str::to_owned),
        name: field("fullName").map(str::to_owned),
    })
}

/// The trading markets of a page of the list of a category of `market` and the cursor of the next
/// one, if there is one.
fn parse_pairs(
    category: Category,
    market: Market,
    body: &str,
) -> Result<(Vec<Pair>, Option<String>), ProviderError> {
    let result = result_of(market, body)?;
    let pairs = result
        .get("list")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::malformed(listing(market), "expected a market list"))?
        .iter()
        .filter(|row| row.get("status").and_then(Value::as_str) == Some("Trading"))
        .filter(|row| category == Category::Spot || is_nameable_perpetual(category, row))
        .filter_map(|row| {
            let field = |key: &str| row.get(key)?.as_str().filter(|text| !text.is_empty());
            Some(Pair {
                id: join_market(field("symbol")?, market),
                base: field("baseCoin")?.to_owned(),
                quote: field("quoteCoin")?.to_owned(),
                traditional: traditional_asset(&field),
                tick: row
                    .get("priceFilter")
                    .and_then(|filter| search::step_field(filter, "tickSize")),
            })
        })
        .collect();
    let next = result
        .get("nextPageCursor")
        .and_then(Value::as_str)
        .filter(|cursor| !cursor.is_empty())
        .map(str::to_owned);
    Ok((pairs, next))
}

impl PriceSteps for Bybit {
    fn price_step(&self, symbol: &str) -> Result<Option<f64>, ProviderError> {
        let market = split_market(symbol).1;
        search::price_step(self.catalog(market), symbol, || self.download_pairs(market))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::search::HITS;
    use crate::ports::fakes::Rig;
    use crate::venue::search::{Cut, Order};
    use std::sync::Arc;

    fn venue(rig: &Rig) -> Bybit {
        Bybit::new(&rig.context())
    }

    #[test]
    fn the_catalog_keeps_only_trading_markets_and_follows_its_cursor() {
        let body = r#"{"retCode":0,"result":{"category":"spot","nextPageCursor":"page2","list":[
            {"symbol":"BTCUSDT","baseCoin":"BTC","quoteCoin":"USDT","status":"Trading"},
            {"symbol":"OLDUSDT","baseCoin":"OLD","quoteCoin":"USDT","status":"Closed"},
            {"symbol":"NOQUOTE","baseCoin":"X","quoteCoin":"","status":"Trading"}
        ]}}"#;
        let (pairs, next) = parse_pairs(Category::Spot, Market::Spot, body).expect("pairs");
        assert_eq!(pairs.len(), 1);
        assert_eq!(
            (
                pairs[0].id.as_str(),
                pairs[0].base.as_str(),
                pairs[0].quote.as_str()
            ),
            ("BTCUSDT", "BTC", "USDT")
        );
        assert_eq!(next.as_deref(), Some("page2"));
        let last = r#"{"retCode":0,"result":{"nextPageCursor":"","list":[]}}"#;
        assert_eq!(
            parse_pairs(Category::Spot, Market::Spot, last).unwrap().1,
            None
        );
        assert!(parse_pairs(Category::Spot, Market::Spot, "not json").is_err());
    }

    #[test]
    fn a_pair_is_found_however_it_is_separated() {
        let pairs = vec![
            Pair {
                tick: None,
                id: "BTCUSDT".into(),
                base: "BTC".into(),
                quote: "USDT".into(),
                traditional: None,
            },
            Pair {
                tick: None,
                id: "ETHBTC".into(),
                base: "ETH".into(),
                quote: "BTC".into(),
                traditional: None,
            },
        ];
        let pairs = Arc::new(pairs);
        let ask = |query: &str| search::find(query, || Ok(Arc::clone(&pairs))).unwrap().hits;
        for query in ["btcusdt", "BTC-USDT", "btc/usdt", "BTC USDT"] {
            let found = ask(query);
            assert_eq!(found.len(), 1, "{query}");
            assert_eq!(found[0].source, DataSource::Bybit);
            assert_eq!(found[0].symbol, "BTCUSDT");
            assert_eq!(found[0].base.as_deref(), Some("BTC"));
            assert_eq!(found[0].quote.as_deref(), Some("USDT"));
        }
        assert_eq!(ask("BTC").len(), 2);
    }

    #[test]
    fn the_market_list_follows_its_cursor_once_a_day_and_is_searched_locally() {
        let rig = Rig::new();
        rig.http.on(
            "instruments-info?category=spot&limit=1000&cursor=page2",
            r#"{"retCode":0,"result":{"nextPageCursor":"","list":[
                {"symbol":"ETHBTC","baseCoin":"ETH","quoteCoin":"BTC","status":"Trading"}]}}"#,
        );
        rig.http.on(
            "instruments-info?category=spot&limit=1000",
            r#"{"retCode":0,"result":{"nextPageCursor":"page2","list":[
                {"symbol":"BTCUSDT","baseCoin":"BTC","quoteCoin":"USDT","status":"Trading"}]}}"#,
        );
        rig.http.on(
            "instruments-info?category=linear&limit=1000",
            r#"{"retCode":0,"result":{"nextPageCursor":"","list":[
                {"symbol":"SOLUSDT","baseCoin":"SOL","quoteCoin":"USDT","status":"Trading","contractType":"LinearPerpetual"}]}}"#,
        );
        rig.http.on(
            "instruments-info?category=inverse&limit=1000",
            r#"{"retCode":0,"result":{"list":[]}}"#,
        );
        let bybit = venue(&rig);
        let found = bybit.search_tickers("btc").expect("hits").hits;
        assert_eq!(
            found
                .iter()
                .map(|hit| hit.symbol.as_str())
                .collect::<Vec<_>>(),
            ["BTCUSDT", "ETHBTC"]
        );
        assert_eq!(rig.http.urls().len(), 4);
        // A second search, and one after a relaunch, are answered from what was kept.
        bybit.search_tickers("eth").expect("hits");
        venue(&rig).search_tickers("eth").expect("hits");
        assert_eq!(rig.http.urls().len(), 4);
    }

    #[test]
    fn its_hits_are_for_the_app_to_rank_with_usdt_as_the_main_quote_and_cut_to_twenty_a_market() {
        let rig = Rig::new();
        rig.http.on(
            "instruments-info?category=spot&limit=1000",
            r#"{"retCode":0,"result":{"nextPageCursor":"","list":[
                {"symbol":"ETHBTC","baseCoin":"ETH","quoteCoin":"BTC","status":"Trading"},
                {"symbol":"WBTCUSDT","baseCoin":"WBTC","quoteCoin":"USDT","status":"Trading"},
                {"symbol":"BTCEUR","baseCoin":"BTC","quoteCoin":"EUR","status":"Trading"},
                {"symbol":"BTCUSDT","baseCoin":"BTC","quoteCoin":"USDT","status":"Trading"}]}}"#,
        );
        let search = venue(&rig);
        let found = search.search_tickers("btc").expect("hits");
        assert_eq!(found.order, Order::ranked("BTC"));
        assert_eq!(found.cut, Cut::OfEachMarket(HITS));
        assert_eq!(found.hits.len(), 4);
    }

    #[test]
    fn both_lists_are_searched_and_a_perpetual_is_named_with_its_suffix() {
        let rig = Rig::new();
        rig.http.on(
            "instruments-info?category=spot&limit=1000",
            r#"{"retCode":0,"result":{"list":[
                {"symbol":"BTCUSDT","baseCoin":"BTC","quoteCoin":"USDT","status":"Trading"}]}}"#,
        );
        rig.http.on(
            "instruments-info?category=linear&limit=1000",
            r#"{"retCode":0,"result":{"list":[
                {"symbol":"BTCUSDT","baseCoin":"BTC","quoteCoin":"USDT","status":"Trading","contractType":"LinearPerpetual"},
                {"symbol":"BTCPERP","baseCoin":"BTC","quoteCoin":"USDC","status":"Trading","contractType":"LinearPerpetual"},
                {"symbol":"BTCUSDT-26DEC26","baseCoin":"BTC","quoteCoin":"USDT","status":"Trading","contractType":"LinearFutures"}]}}"#,
        );
        rig.http.on(
            "instruments-info?category=inverse&limit=1000",
            r#"{"retCode":0,"result":{"list":[]}}"#,
        );
        let found = venue(&rig).search_tickers("btc").expect("hits").hits;
        let symbols: Vec<&str> = found.iter().map(|hit| hit.symbol.as_str()).collect();
        assert_eq!(symbols, ["BTCUSDT", "BTCUSDT.P"]);
        assert_eq!(found[1].market(), Market::Perpetual);
        assert_eq!(found[1].base_asset(), "BTC");
        let suffixed = venue(&rig).search_tickers("btcusdt.p").expect("hits").hits;
        assert_eq!(suffixed.len(), 1);
        assert_eq!(suffixed[0].symbol, "BTCUSDT.P");
    }

    #[test]
    fn a_perpetual_named_by_its_suffix_is_found_while_the_spot_list_is_down() {
        let rig = Rig::new();
        rig.http
            .fail("category=spot", crate::ports::http::Error::Status(503));
        rig.http.on(
            "instruments-info?category=linear&limit=1000",
            r#"{"retCode":0,"result":{"list":[
                {"symbol":"BTCUSDT","baseCoin":"BTC","quoteCoin":"USDT","status":"Trading","contractType":"LinearPerpetual"}]}}"#,
        );
        rig.http.on(
            "instruments-info?category=inverse&limit=1000",
            r#"{"retCode":0,"result":{"list":[]}}"#,
        );
        let found = venue(&rig).search_tickers("BTCUSDT.P").expect("hits").hits;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].symbol, "BTCUSDT.P");
        assert!(venue(&rig).search_tickers("btcusdt").is_err());
    }

    #[test]
    fn an_inverse_perpetual_is_listed_beside_the_linear_ones() {
        let rig = Rig::new();
        rig.http.on(
            "instruments-info?category=linear&limit=1000",
            r#"{"retCode":0,"result":{"list":[
                {"symbol":"BTCUSDT","baseCoin":"BTC","quoteCoin":"USDT","status":"Trading","contractType":"LinearPerpetual"}]}}"#,
        );
        rig.http.on(
            "instruments-info?category=inverse&limit=1000",
            r#"{"retCode":0,"result":{"list":[
                {"symbol":"BTCUSD","baseCoin":"BTC","quoteCoin":"USD","status":"Trading","contractType":"InversePerpetual"},
                {"symbol":"BTCUSDZ26","baseCoin":"BTC","quoteCoin":"USD","status":"Trading","contractType":"InverseFutures"}]}}"#,
        );
        let found = venue(&rig).search_tickers("BTCUSD.P").expect("hits").hits;
        let symbols: Vec<&str> = found.iter().map(|hit| hit.symbol.as_str()).collect();
        assert!(symbols.contains(&"BTCUSD.P"), "{symbols:?}");
        assert!(!symbols.iter().any(|symbol| symbol.contains("Z26")));
        let linear = venue(&rig).search_tickers("BTCUSDT.P").expect("hits").hits;
        assert_eq!(linear.len(), 1);
        assert_eq!(found[0].quote.as_deref(), Some("USD"));
    }

    #[test]
    fn a_perpetual_of_a_traditional_asset_is_told_from_a_coins() {
        let rig = Rig::new();
        rig.http.on(
            "instruments-info?category=linear&limit=1000",
            r#"{"retCode":0,"result":{"nextPageCursor":"","list":[
                {"symbol":"CATSTOCKUSDT","baseCoin":"CATSTOCK","quoteCoin":"USDT","status":"Trading","contractType":"LinearPerpetual","symbolType":"stock","fullName":"Caterpillar","marketRegion":"US","underlyingTicker":"CAT"},
                {"symbol":"BYDUSDT","baseCoin":"BYD","quoteCoin":"USDT","status":"Trading","contractType":"LinearPerpetual","symbolType":"stock","fullName":"BYD Company Limited","marketRegion":"HK","underlyingTicker":"01211"},
                {"symbol":"BTCUSDT","baseCoin":"BTC","quoteCoin":"USDT","status":"Trading","contractType":"LinearPerpetual","symbolType":""}]}}"#,
        );
        rig.http.on(
            "instruments-info?category=inverse&limit=1000",
            r#"{"retCode":0,"result":{"nextPageCursor":"","list":[]}}"#,
        );
        let venue = venue(&rig);
        let listed = |symbol| venue.traditional_listing(symbol).expect("listing");
        let caterpillar = listed("CATSTOCKUSDT.P").expect("a stock");
        assert_eq!(caterpillar.us_ticker.as_deref(), Some("CAT"));
        assert_eq!(caterpillar.name.as_deref(), Some("Caterpillar"));
        assert_eq!(listed("BYDUSDT.P").expect("a stock").us_ticker, None);
        assert_eq!(listed("BTCUSDT.P"), None);
    }
}
