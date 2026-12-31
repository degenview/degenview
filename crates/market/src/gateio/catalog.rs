//! Gate.io's market list: every spot market that is tradable, and the search over it.

use super::wire::LIST_STATUSES;
use super::{BASE_URL, Gate};
use crate::catalog::search::{self, ListedMarket};
use crate::error::ProviderError;
use crate::venue::price_steps::PriceSteps;
use crate::venue::search::{Found, NamedAssets, SymbolSearch};
use degenview_market_core::DataSource;
use serde::{Deserialize, Serialize};
use serde_json::Value;

impl SymbolSearch for Gate {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        search::find(query, || self.catalog.get(|| self.download_pairs()))
    }
}

impl NamedAssets for Gate {
    fn fetch_asset_names(&self) -> Vec<(String, String)> {
        search::asset_names(|| self.catalog.get(|| self.download_pairs()))
    }
}

/// One tradable spot market from `currency_pairs`: all the search needs of it.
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
    const SOURCE: DataSource = DataSource::Gate;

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

impl Gate {
    fn download_pairs(&self) -> Result<Vec<Pair>, ProviderError> {
        parse_pairs(&self.get(&format!("{BASE_URL}/currency_pairs"), LIST_STATUSES)?)
    }
}

fn parse_pairs(body: &str) -> Result<Vec<Pair>, ProviderError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| ProviderError::malformed(DataSource::Gate, error))?;
    Ok(value
        .as_array()
        .ok_or_else(|| ProviderError::malformed(DataSource::Gate, "expected a market list"))?
        .iter()
        .filter(|row| row.get("trade_status").and_then(Value::as_str) == Some("tradable"))
        .filter_map(|row| {
            let field = |key: &str| row.get(key)?.as_str().filter(|text| !text.is_empty());
            Some(Pair {
                id: field("id")?.to_owned(),
                base: field("base")?.to_owned(),
                quote: field("quote")?.to_owned(),
                base_name: field("base_name").map(str::to_owned),
                quote_name: field("quote_name").map(str::to_owned),
                tick: search::step_of_places(row, "precision"),
            })
        })
        .collect())
}

impl PriceSteps for Gate {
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

    fn venue(rig: &Rig) -> Gate {
        Gate::new(&rig.context())
    }

    #[test]
    fn the_market_list_is_downloaded_once_a_day_and_names_the_assets() {
        let rig = Rig::new();
        rig.http.on(
            "/currency_pairs",
            r#"[{"id":"BTC_USDT","base":"BTC","quote":"USDT","base_name":"Bitcoin","trade_status":"tradable"},
                {"id":"OLD_USDT","base":"OLD","quote":"USDT","trade_status":"untradable"}]"#,
        );
        let found = venue(&rig).search_tickers("btc usdt").expect("hits").hits;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].symbol, "BTC_USDT");
        assert_eq!(
            venue(&rig).fetch_asset_names(),
            [("BTC".to_owned(), "Bitcoin".to_owned())]
        );
        assert_eq!(rig.http.urls().len(), 1);
    }

    #[test]
    fn the_catalog_keeps_only_tradable_markets() {
        let body = r#"[
            {"id":"BTC_USDT","base":"BTC","quote":"USDT","trade_status":"tradable"},
            {"id":"OLD_USDT","base":"OLD","quote":"USDT","trade_status":"untradable"},
            {"id":"SELL_USDT","base":"SELL","quote":"USDT","trade_status":"sellable"},
            {"id":"NOQUOTE","base":"X","quote":"","trade_status":"tradable"}
        ]"#;
        let pairs = parse_pairs(body).expect("pairs");
        assert_eq!(pairs.len(), 1);
        assert_eq!(
            (
                pairs[0].id.as_str(),
                pairs[0].base.as_str(),
                pairs[0].quote.as_str()
            ),
            ("BTC_USDT", "BTC", "USDT")
        );
        assert!(parse_pairs("not json").is_err());
        assert!(parse_pairs("{}").is_err());
    }

    #[test]
    fn a_pair_is_found_however_it_is_separated() {
        let pairs = vec![
            Pair {
                tick: None,
                id: "BTC_USDT".into(),
                base: "BTC".into(),
                quote: "USDT".into(),
                base_name: None,
                quote_name: None,
            },
            Pair {
                tick: None,
                id: "ETH_BTC".into(),
                base: "ETH".into(),
                quote: "BTC".into(),
                base_name: None,
                quote_name: None,
            },
        ];
        let pairs = Arc::new(pairs);
        let ask = |query: &str| search::find(query, || Ok(Arc::clone(&pairs))).unwrap().hits;
        for query in ["btcusdt", "BTC_USDT", "btc/usdt", "BTC USDT", "btc-usdt"] {
            let found = ask(query);
            assert_eq!(found.len(), 1, "{query}");
            assert_eq!(found[0].source, DataSource::Gate);
            assert_eq!(found[0].symbol, "BTC_USDT");
            assert_eq!(found[0].base.as_deref(), Some("BTC"));
            assert_eq!(found[0].quote.as_deref(), Some("USDT"));
        }
        assert_eq!(ask("BTC").len(), 2);
    }

    #[test]
    fn its_hits_are_for_the_app_to_rank_with_usdt_as_the_main_quote_and_cut_to_twenty() {
        let rig = Rig::new();
        rig.http.on(
            "/currency_pairs",
            r#"[{"id":"ETH_BTC","base":"ETH","quote":"BTC","trade_status":"tradable"},
                {"id":"WBTC_USDT","base":"WBTC","quote":"USDT","trade_status":"tradable"},
                {"id":"BTC_EUR","base":"BTC","quote":"EUR","trade_status":"tradable"},
                {"id":"BTC_USDT","base":"BTC","quote":"USDT","trade_status":"tradable"}]"#,
        );
        let search = venue(&rig);
        let found = search.search_tickers("btc").expect("hits");
        assert_eq!(found.order, Order::ranked("BTC"));
        assert_eq!(found.cut, Cut::First(HITS));
        assert_eq!(found.hits.len(), 4);
    }
}
