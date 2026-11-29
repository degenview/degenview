//! CoinGecko's search: the coins that match a query.

use super::{BASE_URL, CoinGecko};
use crate::model::DataSource;
use crate::service::market::error::ProviderError;
use crate::service::market::ports::http::Request;
use crate::service::market::ports::http::Retry;
use crate::service::market::url::encode_component;
use crate::service::market::venue::search::SearchResult;
use crate::service::market::venue::search::{Cut, Found, Order, SymbolSearch};
use serde_json::Value;

/// How many coins a search keeps, in the order CoinGecko answered.
const HITS: usize = 20;

impl SymbolSearch for CoinGecko {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Ok(Found::none());
        }
        let url = search_url(&q);
        let body = self.http.fetch(
            DataSource::CoinGecko,
            &Request::get(&url).retry(Retry::Never),
        )?;
        let value: Value = serde_json::from_str(&body)
            .map_err(|error| ProviderError::malformed(DataSource::CoinGecko, error))?;
        let mut results = Vec::new();
        for coin in value
            .get("coins")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            let (Some(id), Some(symbol)) = (
                coin.get("id").and_then(Value::as_str),
                coin.get("symbol").and_then(Value::as_str),
            ) else {
                continue;
            };
            results.push(
                SearchResult::new(DataSource::CoinGecko, symbol.to_uppercase(), id)
                    .named(coin.get("name").and_then(Value::as_str), None),
            );
        }
        Ok(Found {
            hits: results,
            order: Order::Answered,
            cut: Cut::First(HITS),
        })
    }
}

/// The search address for an already trimmed, lower-cased query.
fn search_url(query: &str) -> String {
    format!("{BASE_URL}/search?query={}", encode_component(query))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::market::ports::fakes::Rig;
    use crate::service::market::venue::search::{Cut, Order, shown};

    fn venue(rig: &Rig) -> CoinGecko {
        CoinGecko::new(&rig.context())
    }

    #[test]
    fn search_is_one_unpaced_request_and_names_the_coin() {
        let rig = Rig::new();
        rig.http.on(
            "/search?query=bitcoin",
            r#"{"coins":[{"id":"bitcoin","symbol":"btc","name":"Bitcoin"}]}"#,
        );
        let found = venue(&rig).search_tickers(" Bitcoin ").expect("hits").hits;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].symbol, "BTC");
        assert_eq!(found[0].full_symbol, "bitcoin");
        assert_eq!(found[0].names.base.as_deref(), Some("Bitcoin"));
        assert_eq!(rig.http.sent()[0].pace, None);
    }

    #[test]
    fn a_query_outside_ascii_is_escaped_in_the_search_address() {
        assert_eq!(
            search_url("比特币 & co"),
            format!("{BASE_URL}/search?query=%E6%AF%94%E7%89%B9%E5%B8%81%20%26%20co")
        );
    }

    #[test]
    fn its_own_order_stands_and_the_first_twenty_coins_are_kept() {
        let coins: Vec<String> = (0..25)
            .map(|n| format!(r#"{{"id":"coin-{n}","symbol":"c{n}","name":"Coin {n}"}}"#))
            .collect();
        let rig = Rig::new();
        let body = format!(r#"{{"coins":[{}]}}"#, coins.join(","));
        rig.http
            .on("/search?query=coin", &body)
            .on("/search?query=coin", &body);
        let coingecko = venue(&rig);
        let found = coingecko.search_tickers("coin").expect("hits");
        assert_eq!(
            (found.order, found.cut),
            (Order::Answered, Cut::First(HITS))
        );
        let shown = shown(&coingecko, "coin");
        assert_eq!(shown.len(), 20);
        assert_eq!(shown[..2], ["C0", "C1"]);
        assert_eq!(shown[19], "C19");
    }
}
