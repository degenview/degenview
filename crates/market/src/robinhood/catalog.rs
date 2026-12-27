//! Robinhood's market list and the search over it. `currency_pairs` names every pair it knows;
//! those that can be traded and are not only shown are listed, with the asset's name.

use super::{PAIRS_URL, Robinhood, STATUSES};
use crate::catalog::search::{self, ListedMarket};
use crate::error::ProviderError;
use crate::ports::http::{Request, Retry};
use crate::venue::price_steps::PriceSteps;
use crate::venue::search::{Found, NamedAssets, SymbolSearch};
use crate::venue::ticker::json;
use degenview_market_core::DataSource;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// More pages than the list has ever had (it is one): a list that does not end is not followed.
const MAX_PAGES: usize = 5;

impl SymbolSearch for Robinhood {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        search::find(query, || self.catalog.get(|| self.download_pairs()))
    }
}

impl NamedAssets for Robinhood {
    fn fetch_asset_names(&self) -> Vec<(String, String)> {
        search::asset_names(|| self.catalog.get(|| self.download_pairs()))
    }
}

/// One tradable market: all the search needs of it.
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
    const SOURCE: DataSource = DataSource::Robinhood;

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

impl Robinhood {
    fn download_pairs(&self) -> Result<Vec<Pair>, ProviderError> {
        let malformed =
            || ProviderError::malformed(DataSource::Robinhood, "expected a market list");
        let mut markets = Vec::new();
        let mut url = PAIRS_URL.to_owned();
        for _ in 0..MAX_PAGES {
            let request = Request::get(&url)
                .statuses(STATUSES)
                .retry(Retry::Transient);
            let body = self.http.fetch(DataSource::Robinhood, &request)?;
            let page = json(DataSource::Robinhood, &body)?;
            let rows = page
                .get("results")
                .and_then(Value::as_array)
                .ok_or_else(malformed)?;
            markets.extend(rows.iter().filter_map(pair));
            match page.get("next").and_then(Value::as_str) {
                // Only its own list is followed.
                Some(next) if next.starts_with(PAIRS_URL) => url = next.to_owned(),
                Some(_) => return Err(malformed()),
                None => return Ok(markets),
            }
        }
        Err(malformed())
    }
}

fn pair(row: &Value) -> Option<Pair> {
    let text = |value: Option<&Value>| {
        value
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    if row.get("tradability").and_then(Value::as_str) != Some("tradable")
        || row.get("display_only").and_then(Value::as_bool) == Some(true)
    {
        return None;
    }
    let id = text(row.get("symbol"))?;
    let (base, quote) = id.split_once('-')?;
    Some(Pair {
        base: base.to_owned(),
        quote: quote.to_owned(),
        base_name: text(
            row.get("asset_currency")
                .and_then(|asset| asset.get("name")),
        ),
        id,
        tick: search::step_field(row, "min_order_price_increment"),
    })
}

impl PriceSteps for Robinhood {
    fn price_step(&self, symbol: &str) -> Result<Option<f64>, ProviderError> {
        search::price_step(&self.catalog, symbol, || self.download_pairs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;

    const PAIRS: &str = r#"{"next":null,"results":[
        {"symbol":"BTC-USD","tradability":"tradable","display_only":false,"asset_currency":{"code":"BTC","name":"Bitcoin"}},
        {"symbol":"OLD-USD","tradability":"untradable","display_only":false,"asset_currency":{"name":"Old"}},
        {"symbol":"SHOW-USD","tradability":"tradable","display_only":true,"asset_currency":{"name":"Shown"}}
    ]}"#;

    #[test]
    fn only_markets_that_can_be_traded_are_listed_with_their_names() {
        let rig = Rig::new();
        rig.http.on("currency_pairs", PAIRS);
        let venue = Robinhood::new(&rig.context());
        let hits = |query: &str| {
            venue
                .search_tickers(query)
                .expect("hits")
                .hits
                .iter()
                .map(|hit| hit.full_symbol.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(hits("btcusd"), ["BTC-USD"]);
        assert!(hits("old").is_empty());
        assert!(hits("show").is_empty());
        assert_eq!(
            venue.fetch_asset_names(),
            [("BTC".to_owned(), "Bitcoin".to_owned())]
        );
        assert_eq!(rig.http.urls(), [PAIRS_URL]);
    }

    #[test]
    fn a_list_that_points_elsewhere_is_not_followed() {
        let rig = Rig::new();
        rig.http.on(
            "currency_pairs",
            r#"{"next":"https://example.com/more","results":[]}"#,
        );
        assert!(
            Robinhood::new(&rig.context())
                .search_tickers("btc")
                .is_err()
        );
        assert_eq!(rig.http.urls().len(), 1);
    }
}
