//! Coinbase's product list: every product that is online, and the search over it.

use super::{BASE_URL, Coinbase};
use crate::catalog::search::{self, ListedMarket};
use crate::error::ProviderError;
use crate::ports::http::Request;
use crate::venue::price_steps::PriceSteps;
use crate::venue::search::{Found, SymbolSearch};
use degenview_market_core::DataSource;
use serde::{Deserialize, Serialize};
use serde_json::Value;

impl SymbolSearch for Coinbase {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        search::find(query, || self.catalog.get(|| self.download_products()))
    }
}

/// One tradable product from `/products`: all the search needs of it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Product {
    id: String,
    base: String,
    quote: String,
    /// The smallest step its price moves in, as written.
    #[serde(default)]
    tick: Option<String>,
}

impl ListedMarket for Product {
    const SOURCE: DataSource = DataSource::Coinbase;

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

impl Coinbase {
    fn download_products(&self) -> Result<Vec<Product>, ProviderError> {
        let body = self.http.fetch(
            DataSource::Coinbase,
            &Request::get(&format!("{BASE_URL}/products")),
        )?;
        parse_products(&body)
    }
}

fn parse_products(body: &str) -> Result<Vec<Product>, ProviderError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| ProviderError::malformed(DataSource::Coinbase, error))?;
    Ok(value
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|product| product.get("status").and_then(Value::as_str) == Some("online"))
        .filter(|product| product.get("trading_disabled").and_then(Value::as_bool) != Some(true))
        .filter_map(|product| {
            Some(Product {
                id: product.get("id")?.as_str()?.to_owned(),
                base: product.get("base_currency")?.as_str()?.to_owned(),
                quote: product.get("quote_currency")?.as_str()?.to_owned(),
                tick: search::step_field(product, "quote_increment"),
            })
        })
        .collect())
}

impl PriceSteps for Coinbase {
    fn price_step(&self, symbol: &str) -> Result<Option<f64>, ProviderError> {
        search::price_step(&self.catalog, symbol, || self.download_products())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::search::HITS;
    use crate::ports::fakes::Rig;
    use crate::venue::search::{Cut, Order};
    use std::sync::Arc;

    fn venue(rig: &Rig) -> Coinbase {
        Coinbase::new(&rig.context())
    }

    #[test]
    fn the_product_list_is_downloaded_once_a_day_and_searched_locally() {
        let rig = Rig::new();
        rig.http.on(
            "/products",
            r#"[{"id":"BTC-USD","base_currency":"BTC","quote_currency":"USD","status":"online"},
                {"id":"OLD-USD","base_currency":"OLD","quote_currency":"USD","status":"delisted"}]"#,
        );
        let found = venue(&rig).search_tickers("btc usd").expect("hits").hits;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].symbol, "BTC-USD");
        venue(&rig).search_tickers("btc").expect("hits");
        assert_eq!(
            rig.http.urls(),
            ["https://api.exchange.coinbase.com/products"]
        );
    }

    #[test]
    fn the_catalog_keeps_only_online_enabled_products() {
        let body = r#"[
            {"id":"BTC-USD","base_currency":"BTC","quote_currency":"USD","status":"online"},
            {"id":"OLD-USD","base_currency":"OLD","quote_currency":"USD","status":"delisted"},
            {"id":"HALT-USD","base_currency":"HALT","quote_currency":"USD","status":"online","trading_disabled":true},
            {"id":"BAD","status":"online"}
        ]"#;
        let products = parse_products(body).expect("products");
        assert_eq!(products.len(), 1);
        assert_eq!(products[0].id, "BTC-USD");
        assert_eq!(
            (products[0].base.as_str(), products[0].quote.as_str()),
            ("BTC", "USD")
        );
        assert!(parse_products("{").is_err());
    }

    #[test]
    fn a_product_is_found_however_it_is_separated() {
        let products = vec![
            Product {
                tick: None,
                id: "BTC-USDT".into(),
                base: "BTC".into(),
                quote: "USDT".into(),
            },
            Product {
                tick: None,
                id: "ETH-BTC".into(),
                base: "ETH".into(),
                quote: "BTC".into(),
            },
        ];
        let products = Arc::new(products);
        let ask = |query: &str| {
            search::find(query, || Ok(Arc::clone(&products)))
                .unwrap()
                .hits
        };
        for query in ["btc-usdt", "BTCUSDT", "btc/usdt", "BTC USDT"] {
            let found = ask(query);
            assert_eq!(found.len(), 1, "{query}");
            assert_eq!(found[0].source, DataSource::Coinbase);
            assert_eq!(found[0].symbol, "BTC-USDT");
            assert_eq!(found[0].base.as_deref(), Some("BTC"));
            assert_eq!(found[0].quote.as_deref(), Some("USDT"));
        }
        assert_eq!(ask("BTC").len(), 2);
    }

    #[test]
    fn its_hits_are_for_the_app_to_rank_with_usd_as_the_main_quote_and_cut_to_twenty() {
        let rig = Rig::new();
        rig.http.on(
            "/products",
            r#"[{"id":"ETH-BTC","base_currency":"ETH","quote_currency":"BTC","status":"online"},
                {"id":"WBTC-USD","base_currency":"WBTC","quote_currency":"USD","status":"online"},
                {"id":"BTC-EUR","base_currency":"BTC","quote_currency":"EUR","status":"online"},
                {"id":"BTC-USD","base_currency":"BTC","quote_currency":"USD","status":"online"}]"#,
        );
        let search = venue(&rig);
        let found = search.search_tickers("btc").expect("hits");
        assert_eq!(found.order, Order::ranked("BTC"));
        assert_eq!(found.cut, Cut::First(HITS));
        assert_eq!(found.hits.len(), 4);
    }
}
