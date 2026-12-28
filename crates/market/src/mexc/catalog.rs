//! MEXC's market list: every spot market that is enabled, and the search over it.

use super::wire::LIST_STATUSES;
use super::{BASE_URL, Mexc};
use crate::catalog::search::{self, ListedMarket};
use crate::error::ProviderError;
use crate::venue::price_steps::PriceSteps;
use crate::venue::search::{Found, NamedAssets, SymbolSearch};
use degenview_market_core::DataSource;
use serde::{Deserialize, Serialize};
use serde_json::Value;

impl SymbolSearch for Mexc {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        search::find(query, || self.catalog.get(|| self.download_pairs()))
    }
}

impl NamedAssets for Mexc {
    fn fetch_asset_names(&self) -> Vec<(String, String)> {
        search::asset_names(|| self.catalog.get(|| self.download_pairs()))
    }
}

/// One tradable spot market from `exchangeInfo`: all the search needs of it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Pair {
    id: String,
    base: String,
    quote: String,
    /// The base asset's full name.
    #[serde(default)]
    name: Option<String>,
    /// The smallest step its price moves in, as written.
    #[serde(default)]
    tick: Option<String>,
}

impl ListedMarket for Pair {
    const SOURCE: DataSource = DataSource::Mexc;

    fn id(&self) -> &str {
        &self.id
    }

    fn price_step(&self) -> Option<&str> {
        self.tick.as_deref()
    }

    fn sides(&self) -> Option<(&str, &str)> {
        Some((&self.base, &self.quote))
    }

    fn names(&self) -> (Option<&str>, Option<&str>) {
        (self.name.as_deref(), None)
    }
}

impl Mexc {
    fn download_pairs(&self) -> Result<Vec<Pair>, ProviderError> {
        parse_pairs(&self.get(&format!("{BASE_URL}/exchangeInfo"), LIST_STATUSES)?)
    }
}

/// The enabled spot markets. Its tokenised stocks and commodities (`GOLD(XAUT)USDC`) are not
/// letters and digits and are left out, like a symbol the app cannot name.
fn parse_pairs(body: &str) -> Result<Vec<Pair>, ProviderError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| ProviderError::malformed(DataSource::Mexc, error))?;
    Ok(value
        .get("symbols")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::malformed(DataSource::Mexc, "expected a symbol list"))?
        .iter()
        .filter(|row| {
            row.get("status").and_then(Value::as_str) == Some("1")
                && row.get("isSpotTradingAllowed").and_then(Value::as_bool) == Some(true)
        })
        .filter_map(|row| {
            let field = |key: &str| row.get(key)?.as_str().filter(|text| !text.is_empty());
            let id = field("symbol")?;
            if !id.chars().all(|c| c.is_ascii_alphanumeric()) {
                return None;
            }
            Some(Pair {
                id: id.to_owned(),
                base: field("baseAsset")?.to_owned(),
                quote: field("quoteAsset")?.to_owned(),
                name: field("fullName").map(str::to_owned),
                tick: search::step_of_places(row, "quotePrecision"),
            })
        })
        .collect())
}

impl PriceSteps for Mexc {
    fn price_step(&self, symbol: &str) -> Result<Option<f64>, ProviderError> {
        search::price_step(&self.catalog, symbol, || self.download_pairs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::search::HITS;
    use crate::ports::fakes::Rig;
    use crate::venue::search::{Cut, Order};
    use std::sync::Arc;

    fn venue(rig: &Rig) -> Mexc {
        Mexc::new(&rig.context())
    }

    #[test]
    fn the_market_list_is_downloaded_once_a_day_and_names_the_assets() {
        let rig = Rig::new();
        rig.http.on(
            "/exchangeInfo",
            r#"{"symbols":[
                {"symbol":"BTCUSDT","status":"1","baseAsset":"BTC","quoteAsset":"USDT","isSpotTradingAllowed":true,"fullName":"Bitcoin"},
                {"symbol":"OLDUSDT","status":"2","baseAsset":"OLD","quoteAsset":"USDT","isSpotTradingAllowed":true}]}"#,
        );
        let mexc = venue(&rig);
        let found = mexc.search_tickers("btc-usdt").expect("hits").hits;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].symbol, "BTCUSDT");
        assert_eq!(
            venue(&rig).fetch_asset_names(),
            [("BTC".to_owned(), "Bitcoin".to_owned())]
        );
        assert_eq!(rig.http.urls().len(), 1);
    }

    #[test]
    fn the_catalog_keeps_only_enabled_spot_markets_with_a_plain_name() {
        let body = r#"{"symbols":[
            {"symbol":"BTCUSDT","status":"1","baseAsset":"BTC","quoteAsset":"USDT","isSpotTradingAllowed":true},
            {"symbol":"OLDUSDT","status":"2","baseAsset":"OLD","quoteAsset":"USDT","isSpotTradingAllowed":true},
            {"symbol":"NOSPOTUSDT","status":"1","baseAsset":"NOSPOT","quoteAsset":"USDT","isSpotTradingAllowed":false},
            {"symbol":"GOLD(XAUT)USDC","status":"1","baseAsset":"GOLD(XAUT)","quoteAsset":"USDC","isSpotTradingAllowed":true}
        ]}"#;
        let pairs = parse_pairs(body).expect("pairs");
        assert_eq!(pairs.len(), 1);
        assert_eq!(
            (
                pairs[0].id.as_str(),
                pairs[0].base.as_str(),
                pairs[0].quote.as_str()
            ),
            ("BTCUSDT", "BTC", "USDT")
        );
        assert!(parse_pairs("not json").is_err());
        assert!(parse_pairs("{}").is_err());
    }

    #[test]
    fn a_pair_is_found_however_it_is_separated() {
        let pairs = vec![
            Pair {
                tick: None,
                id: "BTCUSDT".into(),
                base: "BTC".into(),
                quote: "USDT".into(),
                name: None,
            },
            Pair {
                tick: None,
                id: "ETHBTC".into(),
                base: "ETH".into(),
                quote: "BTC".into(),
                name: None,
            },
        ];
        let pairs = Arc::new(pairs);
        let ask = |query: &str| search::find(query, || Ok(Arc::clone(&pairs))).unwrap().hits;
        for query in ["btcusdt", "BTC-USDT", "btc/usdt", "BTC USDT"] {
            let found = ask(query);
            assert_eq!(found.len(), 1, "{query}");
            assert_eq!(found[0].source, DataSource::Mexc);
            assert_eq!(found[0].symbol, "BTCUSDT");
            assert_eq!(found[0].base.as_deref(), Some("BTC"));
            assert_eq!(found[0].quote.as_deref(), Some("USDT"));
        }
        assert_eq!(ask("BTC").len(), 2);
    }

    #[test]
    fn its_hits_are_for_the_app_to_rank_with_usdt_as_the_main_quote_and_cut_to_twenty() {
        let rig = Rig::new();
        rig.http.on(
            "/exchangeInfo",
            r#"{"symbols":[
                {"symbol":"ETHBTC","status":"1","baseAsset":"ETH","quoteAsset":"BTC","isSpotTradingAllowed":true},
                {"symbol":"WBTCUSDT","status":"1","baseAsset":"WBTC","quoteAsset":"USDT","isSpotTradingAllowed":true},
                {"symbol":"BTCEUR","status":"1","baseAsset":"BTC","quoteAsset":"EUR","isSpotTradingAllowed":true},
                {"symbol":"BTCUSDT","status":"1","baseAsset":"BTC","quoteAsset":"USDT","isSpotTradingAllowed":true}]}"#,
        );
        let search = Mexc::new(&rig.context());
        let found = search.search_tickers("btc").expect("hits");
        assert_eq!(found.order, Order::ranked("BTC"));
        assert_eq!(found.cut, Cut::First(HITS));
        assert_eq!(found.hits.len(), 4);
    }
}
