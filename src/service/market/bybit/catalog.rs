//! Bybit's market list: every spot market that is trading, and the search over it.

use super::wire::result_of;
use super::{BASE_URL, Bybit};
use crate::model::DataSource;
use crate::service::market::catalog::search::{self, ListedMarket};
use crate::service::market::error::ProviderError;
use crate::service::market::venue::search::{Found, SymbolSearch};
use serde::{Deserialize, Serialize};
use serde_json::Value;

impl SymbolSearch for Bybit {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        search::find(query, || self.catalog.get(|| self.download_pairs()))
    }
}

/// One tradable spot market from `instruments-info`: all the search needs of it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Pair {
    id: String,
    base: String,
    quote: String,
}

impl ListedMarket for Pair {
    const SOURCE: DataSource = DataSource::Bybit;

    fn id(&self) -> &str {
        &self.id
    }

    fn sides(&self) -> Option<(&str, &str)> {
        Some((&self.base, &self.quote))
    }
}

/// The most pages of the market list followed: 509 markets fit one page of 1,000.
const CATALOG_PAGES: usize = 10;

impl Bybit {
    fn download_pairs(&self) -> Result<Vec<Pair>, ProviderError> {
        let mut pairs = Vec::new();
        let mut cursor = String::new();
        for _ in 0..CATALOG_PAGES {
            let url = format!("{BASE_URL}/instruments-info?category=spot&limit=1000{cursor}");
            let (page, next) = parse_pairs(&self.get(&url)?)?;
            pairs.extend(page);
            match next {
                Some(next) => cursor = format!("&cursor={next}"),
                None => break,
            }
        }
        Ok(pairs)
    }
}

/// The trading markets of a page and the cursor of the next one, if there is one.
fn parse_pairs(body: &str) -> Result<(Vec<Pair>, Option<String>), ProviderError> {
    let result = result_of(body)?;
    let pairs = result
        .get("list")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::malformed(DataSource::Bybit, "expected a market list"))?
        .iter()
        .filter(|row| row.get("status").and_then(Value::as_str) == Some("Trading"))
        .filter_map(|row| {
            let field = |key: &str| row.get(key)?.as_str().filter(|text| !text.is_empty());
            Some(Pair {
                id: field("symbol")?.to_owned(),
                base: field("baseCoin")?.to_owned(),
                quote: field("quoteCoin")?.to_owned(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::market::catalog::search::HITS;
    use crate::service::market::ports::fakes::Rig;
    use crate::service::market::venue::search::{Cut, Order, shown};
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
        let (pairs, next) = parse_pairs(body).expect("pairs");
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
        assert_eq!(parse_pairs(last).unwrap().1, None);
        assert!(parse_pairs("not json").is_err());
    }

    #[test]
    fn a_pair_is_found_however_it_is_separated() {
        let pairs = vec![
            Pair {
                id: "BTCUSDT".into(),
                base: "BTC".into(),
                quote: "USDT".into(),
            },
            Pair {
                id: "ETHBTC".into(),
                base: "ETH".into(),
                quote: "BTC".into(),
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
        let bybit = venue(&rig);
        let found = bybit.search_tickers("btc").expect("hits").hits;
        assert_eq!(
            found
                .iter()
                .map(|hit| hit.symbol.as_str())
                .collect::<Vec<_>>(),
            ["BTCUSDT", "ETHBTC"]
        );
        assert_eq!(rig.http.urls().len(), 2);
        // A second search, and one after a relaunch, are answered from what was kept.
        bybit.search_tickers("eth").expect("hits");
        venue(&rig).search_tickers("eth").expect("hits");
        assert_eq!(rig.http.urls().len(), 2);
    }

    #[test]
    fn its_hits_are_ranked_with_usdt_as_the_main_quote_and_cut_to_twenty() {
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
        assert_eq!(found.cut, Cut::First(HITS));
        assert_eq!(
            shown(&search, "btc"),
            ["BTCUSDT", "BTCEUR", "WBTCUSDT", "ETHBTC"]
        );
    }
}
