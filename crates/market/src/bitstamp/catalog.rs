//! Bitstamp's market list (`/markets/`) and the search over it.

use super::wire::LIST_STATUSES;
use super::{BASE_URL, Bitstamp};
use crate::catalog::search::{self, ListedMarket};
use crate::error::ProviderError;
use crate::venue::price_steps::PriceSteps;
use crate::venue::search::{Found, SymbolSearch};
use degenview_market_core::DataSource;
use serde::{Deserialize, Serialize};
use serde_json::Value;

impl SymbolSearch for Bitstamp {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        search::find(query, || self.catalog.get(|| self.download_pairs()))
    }
}

impl Bitstamp {
    fn download_pairs(&self) -> Result<Vec<Pair>, ProviderError> {
        parse_pairs(&self.get(&format!("{BASE_URL}/markets/"), LIST_STATUSES)?)
    }
}

/// One spot market: all the search needs of it.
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
    const SOURCE: DataSource = DataSource::Bitstamp;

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

/// `[{"market_symbol":"btceur","base_currency":"BTC","counter_currency":"EUR","market_type":
/// "SPOT","trading":"Enabled","description":"Bitcoin / Euro",…}]`. The perpetuals share the list.
fn parse_pairs(body: &str) -> Result<Vec<Pair>, ProviderError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| ProviderError::malformed(DataSource::Bitstamp, error))?;
    Ok(value
        .as_array()
        .ok_or_else(|| ProviderError::malformed(DataSource::Bitstamp, "expected a market list"))?
        .iter()
        .filter_map(|row| {
            let field = |key: &str| row.get(key)?.as_str().filter(|text| !text.is_empty());
            if field("market_type")? != "SPOT" || field("trading")? != "Enabled" {
                return None;
            }
            let names = field("description").and_then(|text| text.split_once(" / "));
            Some(Pair {
                id: field("market_symbol")?.to_uppercase(),
                base: field("base_currency")?.to_owned(),
                quote: field("counter_currency")?.to_owned(),
                base_name: names.map(|(base, _)| base.to_owned()),
                quote_name: names.map(|(_, quote)| quote.to_owned()),
                tick: search::step_of_places(row, "counter_decimals"),
            })
        })
        .collect())
}

impl PriceSteps for Bitstamp {
    fn price_step(&self, symbol: &str) -> Result<Option<f64>, ProviderError> {
        search::price_step(&self.catalog, symbol, || self.download_pairs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;

    const MARKETS: &str = r#"[
        {"market_symbol":"btcusd","base_currency":"BTC","counter_currency":"USD",
         "market_type":"SPOT","trading":"Enabled","description":"Bitcoin / U.S. dollar"},
        {"market_symbol":"btcusd-perp","base_currency":"BTC","counter_currency":"USD",
         "market_type":"PERPETUAL","trading":"Enabled","description":"Bitcoin / U.S. dollar Perpetual"},
        {"market_symbol":"btcold","base_currency":"BTC","counter_currency":"OLD",
         "market_type":"SPOT","trading":"Disabled","description":"Bitcoin / Old"}
    ]"#;

    #[test]
    fn the_list_is_the_spot_markets_that_trade_with_their_names() {
        let rig = Rig::new();
        rig.http.on("/markets/", MARKETS);
        let venue = Bitstamp::new(&rig.context());
        let found = venue.search_tickers("btc/usd").expect("hits").hits;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].symbol, "BTCUSD");
        assert_eq!(
            (found[0].base.as_deref(), found[0].quote.as_deref()),
            (Some("BTC"), Some("USD"))
        );
        assert_eq!(venue.search_tickers("btc").expect("hits").hits.len(), 1);
        assert_eq!(rig.http.urls().len(), 1, "downloaded once");
    }

    #[test]
    fn what_is_not_a_market_list_is_malformed() {
        assert!(parse_pairs("not json").is_err());
        assert!(parse_pairs(r#"{"code":"x"}"#).is_err());
    }
}
