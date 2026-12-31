//! KuCoin's market list: every spot market that is trading, and the search over it. The list
//! names no assets, so their full names come from the currency list beside it.

use super::{BASE_URL, KuCoin};
use crate::catalog::search::{self, ListedMarket};
use crate::error::{Asked, ProviderError};
use crate::ports::http::Retry;
use crate::venue::price_steps::PriceSteps;
use crate::venue::search::{Found, NamedAssets, SymbolSearch};
use degenview_market_core::DataSource;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

impl SymbolSearch for KuCoin {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        search::find(query, || self.catalog.get(|| self.download_pairs()))
    }
}

impl NamedAssets for KuCoin {
    fn fetch_asset_names(&self) -> Vec<(String, String)> {
        search::asset_names(|| self.catalog.get(|| self.download_pairs()))
    }
}

/// One trading spot market: all the search needs of it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Pair {
    id: String,
    base: String,
    quote: String,
    #[serde(default)]
    base_name: Option<String>,
    #[serde(default)]
    quote_name: Option<String>,
    /// The smallest step its price moves in, as written.
    #[serde(default)]
    tick: Option<String>,
}

impl ListedMarket for Pair {
    const SOURCE: DataSource = DataSource::KuCoin;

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
        (self.base_name.as_deref(), self.quote_name.as_deref())
    }
}

impl KuCoin {
    fn download_pairs(&self) -> Result<Vec<Pair>, ProviderError> {
        let symbols = self.data(
            &format!("{BASE_URL}/v2/symbols"),
            Asked::List,
            Retry::Transient,
        )?;
        // The names only label the hits: without them the markets are still all there.
        let names = self
            .data(
                &format!("{BASE_URL}/v3/currencies"),
                Asked::List,
                Retry::Transient,
            )
            .map(|currencies| full_names(&currencies))
            .unwrap_or_default();
        pairs(&symbols, &names)
    }
}

/// The full name of each currency, by its code.
fn full_names(currencies: &Value) -> HashMap<String, String> {
    currencies
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let field = |key: &str| row.get(key)?.as_str().filter(|text| !text.is_empty());
            Some((field("currency")?.to_owned(), field("fullName")?.to_owned()))
        })
        .collect()
}

fn pairs(symbols: &Value, names: &HashMap<String, String>) -> Result<Vec<Pair>, ProviderError> {
    Ok(symbols
        .as_array()
        .ok_or_else(|| ProviderError::malformed(DataSource::KuCoin, "expected a market list"))?
        .iter()
        .filter(|row| row.get("enableTrading").and_then(Value::as_bool) == Some(true))
        .filter_map(|row| {
            let field = |key: &str| row.get(key)?.as_str().filter(|text| !text.is_empty());
            let base = field("baseCurrency")?.to_owned();
            let quote = field("quoteCurrency")?.to_owned();
            Some(Pair {
                // `symbol` is what every request takes; `name` is only how a renamed one is shown.
                id: field("symbol")?.to_owned(),
                base_name: names.get(&base).cloned(),
                quote_name: names.get(&quote).cloned(),
                base,
                quote,
                tick: field("priceIncrement").map(str::to_owned),
            })
        })
        .collect())
}

impl PriceSteps for KuCoin {
    fn price_step(&self, symbol: &str) -> Result<Option<f64>, ProviderError> {
        search::price_step(&self.catalog, symbol, || self.download_pairs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::search::HITS;
    use crate::ports::fakes::Rig;
    use crate::ports::http::Error;
    use crate::venue::search::{Cut, Order};

    const SYMBOLS: &str = r#"{"code":"200000","data":[
        {"symbol":"BTC-USDT","name":"BTC-USDT","baseCurrency":"BTC","quoteCurrency":"USDT","enableTrading":true},
        {"symbol":"ETH-BTC","name":"ETH-BTC","baseCurrency":"ETH","quoteCurrency":"BTC","enableTrading":true},
        {"symbol":"OLD-USDT","name":"OLD-USDT","baseCurrency":"OLD","quoteCurrency":"USDT","enableTrading":false}
    ]}"#;

    #[test]
    fn the_market_list_is_downloaded_once_a_day_and_names_the_assets() {
        let rig = Rig::new();
        rig.http.on("/v2/symbols", SYMBOLS);
        rig.http.on(
            "/v3/currencies",
            r#"{"code":"200000","data":[{"currency":"BTC","name":"BTC","fullName":"Bitcoin"}]}"#,
        );
        let venue = KuCoin::new(&rig.context());
        let found = venue.search_tickers("btc usdt").expect("hits");
        assert_eq!(found.hits.len(), 1);
        assert_eq!(found.hits[0].symbol, "BTC-USDT");
        assert_eq!(found.hits[0].source, DataSource::KuCoin);
        assert_eq!(found.order, Order::ranked("BTCUSDT"));
        assert_eq!(found.cut, Cut::First(HITS));
        assert_eq!(
            venue.fetch_asset_names(),
            [("BTC".to_owned(), "Bitcoin".to_owned())]
        );
        // A market that does not trade is not offered.
        assert!(venue.search_tickers("old").expect("hits").hits.is_empty());
        assert_eq!(rig.http.urls().len(), 2);
    }

    #[test]
    fn the_markets_are_listed_without_their_names() {
        let rig = Rig::new();
        rig.http.on("/v2/symbols", SYMBOLS);
        rig.http.fail("/v3/currencies", Error::Status(500));
        let venue = KuCoin::new(&rig.context());
        assert_eq!(venue.search_tickers("btc").expect("hits").hits.len(), 2);
        assert!(venue.fetch_asset_names().is_empty());
    }

    #[test]
    fn a_refused_or_odd_market_list_is_an_error() {
        for body in [r#"{"code":"429000"}"#, r#"{"code":"200000","data":{}}"#] {
            let rig = Rig::new();
            rig.http.on("/v2/symbols", body);
            rig.http
                .on("/v3/currencies", r#"{"code":"200000","data":[]}"#);
            assert!(
                KuCoin::new(&rig.context()).search_tickers("btc").is_err(),
                "{body}"
            );
        }
    }
}
