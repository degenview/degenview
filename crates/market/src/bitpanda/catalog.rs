//! Fusion's market list and the search over it: `/pairs` names every market, `/assets` what each
//! coin is called.

use super::Bitpanda;
use super::wire::LIST_STATUSES;
use crate::catalog::search::{self, ListedMarket};
use crate::error::ProviderError;
use crate::ports::http::Retry;
use crate::venue::price_steps::PriceSteps;
use crate::venue::search::{Found, NamedAssets, SymbolSearch};
use crate::venue::ticker::json;
use degenview_market_core::DataSource;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

impl SymbolSearch for Bitpanda {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        // The key first: with none saved, a cached list must not make search seem available.
        let key = self.key()?;
        search::find(query, || self.catalog.get(|| self.download_pairs(&key)))
    }
}

impl NamedAssets for Bitpanda {
    fn fetch_asset_names(&self) -> Vec<(String, String)> {
        let Ok(key) = self.key() else {
            return Vec::new();
        };
        search::asset_names(|| self.catalog.get(|| self.download_pairs(&key)))
    }
}

/// One market: all the search needs of it.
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
    const SOURCE: DataSource = DataSource::Bitpanda;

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

impl Bitpanda {
    fn download_pairs(&self, key: &str) -> Result<Vec<Pair>, ProviderError> {
        let list = |path: &str| -> Result<Vec<Value>, ProviderError> {
            let body = self.api.get(key, path, LIST_STATUSES, Retry::Transient)?;
            match json(DataSource::Bitpanda, &body)? {
                Value::Array(rows) => Ok(rows),
                _ => Err(ProviderError::malformed(
                    DataSource::Bitpanda,
                    "expected a list",
                )),
            }
        };
        let pairs = list("/pairs")?;
        let names: HashMap<String, String> = list("/assets")?
            .iter()
            .filter_map(|asset| Some((text(asset, "symbol")?, text(asset, "name")?)))
            .collect();
        Ok(pairs.iter().filter_map(|row| pair(row, &names)).collect())
    }
}

fn text(row: &Value, key: &str) -> Option<String> {
    row.get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

fn pair(row: &Value, names: &HashMap<String, String>) -> Option<Pair> {
    let id = text(row, "pair")?;
    let base = text(row, "baseAsset")?;
    let base_name = names.get(&base).cloned();
    Some(Pair {
        quote: text(row, "quoteAsset")?,
        id,
        base,
        base_name,
        tick: search::step_field(row, "tickSize"),
    })
}

impl PriceSteps for Bitpanda {
    fn price_step(&self, symbol: &str) -> Result<Option<f64>, ProviderError> {
        let key = self.key()?;
        search::price_step(&self.catalog, symbol, || self.download_pairs(&key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorKind;
    use crate::ports::fakes::Rig;

    const PAIRS: &str = r#"[
        {"pair":"BTC-EUR","baseAsset":"BTC","quoteAsset":"EUR","tickSize":"0.01"},
        {"pair":"ETH-BTC","baseAsset":"ETH","quoteAsset":"BTC"}
    ]"#;
    const ASSETS: &str = r#"[{"symbol":"BTC","name":"Bitcoin","type":"crypto"}]"#;

    #[test]
    fn markets_are_found_by_either_spelling_and_coins_are_named() {
        let rig = Rig::new();
        rig.credentials.save_bitpanda("k");
        rig.http.on("/pairs", PAIRS).on("/assets", ASSETS);
        let venue = Bitpanda::new(&rig.context());
        let found = venue.search_tickers("btceur").expect("hits");
        assert_eq!(found.hits.len(), 1);
        assert_eq!(found.hits[0].full_symbol, "BTC-EUR");
        assert_eq!(
            venue.fetch_asset_names(),
            [("BTC".to_owned(), "Bitcoin".to_owned())]
        );
        assert_eq!(rig.http.urls().len(), 2, "the list is downloaded once");
    }

    #[test]
    fn without_a_key_search_says_so() {
        let rig = Rig::new();
        let venue = Bitpanda::new(&rig.context());
        let error = venue.search_tickers("btc").expect_err("no key");
        assert_eq!(error.kind, ErrorKind::MissingKey);
        assert!(venue.fetch_asset_names().is_empty());
        assert!(rig.http.urls().is_empty());
    }
}
