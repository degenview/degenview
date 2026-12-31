//! Bitvavo's market list (`/markets`), the names of its assets (`/assets`) and the search over
//! them.

use super::wire::LIST_STATUSES;
use super::{BASE_URL, Bitvavo};
use crate::catalog::search::{self, ListedMarket};
use crate::error::ProviderError;
use crate::venue::price_steps::PriceSteps;
use crate::venue::search::{Found, NamedAssets, SymbolSearch};
use degenview_market_core::DataSource;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

impl SymbolSearch for Bitvavo {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        search::find(query, || self.catalog.get(|| self.download_pairs()))
    }
}

impl NamedAssets for Bitvavo {
    fn fetch_asset_names(&self) -> Vec<(String, String)> {
        search::asset_names(|| self.catalog.get(|| self.download_pairs()))
    }
}

/// One open market: all the search needs of it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Pair {
    id: String,
    base: String,
    quote: String,
    #[serde(default)]
    base_name: Option<String>,
    /// The smallest step its price moves in, as written.
    #[serde(default)]
    tick: Option<String>,
}

impl ListedMarket for Pair {
    const SOURCE: DataSource = DataSource::Bitvavo;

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
        (self.base_name.as_deref(), None)
    }
}

impl Bitvavo {
    /// The markets with their assets' names. The names are a request of their own, and a list
    /// without them is still a list.
    fn download_pairs(&self) -> Result<Vec<Pair>, ProviderError> {
        let mut pairs = parse_pairs(&self.get(&format!("{BASE_URL}/markets"), LIST_STATUSES)?)?;
        let names = self
            .get(&format!("{BASE_URL}/assets"), LIST_STATUSES)
            .map(|body| parse_names(&body))
            .unwrap_or_default();
        for pair in &mut pairs {
            pair.base_name = names.get(&pair.base).cloned();
        }
        Ok(pairs)
    }
}

/// `[{"market":"BTC-EUR","status":"trading","base":"BTC","quote":"EUR",…}]`. A market in an
/// auction trades again shortly; a halted one does not say when.
fn parse_pairs(body: &str) -> Result<Vec<Pair>, ProviderError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| ProviderError::malformed(DataSource::Bitvavo, error))?;
    Ok(value
        .as_array()
        .ok_or_else(|| ProviderError::malformed(DataSource::Bitvavo, "expected a market list"))?
        .iter()
        .filter(|row| row.get("status").and_then(Value::as_str) != Some("halted"))
        .filter_map(|row| {
            let field = |key: &str| row.get(key)?.as_str().filter(|text| !text.is_empty());
            Some(Pair {
                id: field("market")?.to_owned(),
                base: field("base")?.to_owned(),
                quote: field("quote")?.to_owned(),
                base_name: None,
                tick: field("tickSize").map(str::to_owned),
            })
        })
        .collect())
}

/// `[{"symbol":"BTC","name":"Bitcoin",…}]`, by symbol.
fn parse_names(body: &str) -> HashMap<String, String> {
    let rows: Vec<Value> = serde_json::from_str(body).unwrap_or_default();
    rows.iter()
        .filter_map(|row| {
            let field = |key: &str| row.get(key)?.as_str().filter(|text| !text.is_empty());
            Some((field("symbol")?.to_owned(), field("name")?.to_owned()))
        })
        .collect()
}

impl PriceSteps for Bitvavo {
    fn price_step(&self, symbol: &str) -> Result<Option<f64>, ProviderError> {
        search::price_step(&self.catalog, symbol, || self.download_pairs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;
    use crate::ports::http::Error;

    const MARKETS: &str = r#"[
        {"market":"BTC-EUR","status":"trading","base":"BTC","quote":"EUR","tickSize":"1.00"},
        {"market":"ETH-EUR","status":"auction","base":"ETH","quote":"EUR"},
        {"market":"OLD-EUR","status":"halted","base":"OLD","quote":"EUR"},
        {"market":"BAD","status":"trading","base":"BAD","quote":""}
    ]"#;

    fn venue(rig: &Rig) -> Bitvavo {
        Bitvavo::new(&rig.context())
    }

    #[test]
    fn the_list_is_the_markets_that_are_not_halted_with_their_assets_names() {
        let rig = Rig::new();
        rig.http.on("/markets", MARKETS);
        rig.http
            .on("/assets", r#"[{"symbol":"BTC","name":"Bitcoin"}]"#);
        let found = venue(&rig).search_tickers("eur").expect("hits").hits;
        let ids: Vec<&str> = found.iter().map(|hit| hit.symbol.as_str()).collect();
        assert_eq!(ids, ["BTC-EUR", "ETH-EUR"]);
        assert_eq!(
            (found[0].base.as_deref(), found[0].quote.as_deref()),
            (Some("BTC"), Some("EUR"))
        );
        assert_eq!(
            venue(&rig).fetch_asset_names(),
            [("BTC".to_owned(), "Bitcoin".to_owned())]
        );
        assert_eq!(rig.http.urls().len(), 2, "downloaded once");
    }

    #[test]
    fn a_list_whose_names_do_not_come_is_searched_without_them() {
        let rig = Rig::new();
        rig.http.on("/markets", MARKETS);
        rig.http.fail("/assets", Error::Status(500));
        let found = venue(&rig).search_tickers("btc-eur").expect("hits").hits;
        assert_eq!(found.len(), 1);
        assert!(venue(&rig).fetch_asset_names().is_empty());
    }

    #[test]
    fn what_is_not_a_market_list_is_malformed() {
        assert!(parse_pairs("not json").is_err());
        assert!(parse_pairs(r#"{"errorCode":105}"#).is_err());
    }
}
