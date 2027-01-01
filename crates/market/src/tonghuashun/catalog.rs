//! Tonghuashun's market lists and the search over them. `/api/meta/tickers/search` answers a
//! keyword directly; `/api/meta/tickers/list` pages the full code table for asset names and
//! listings. A list is downloaded once a day and searched locally.

use super::Tonghuashun;
use super::wire::LIST_STATUSES;
use crate::catalog::search::WIDE_HITS;
use crate::error::ProviderError;
use crate::ports::http::Retry;
use crate::url::encode_component;
use crate::venue::search::{Found, NamedAssets, SearchResult, StockListing, SymbolSearch};
use crate::venue::ticker::json;
use degenview_market_core::DataSource;
use degenview_market_core::market::asset_name::company_name;
use degenview_market_core::market::search_text::normalize;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

/// One market as the search endpoint lists it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Listed {
    /// The full thscode: `600519.SH`, `000001.SZ`, `399001.SZ`.
    pub(super) thscode: String,
    /// The exchange-free ticker: `600519`, `000001`, `399001`.
    pub(super) ticker: String,
    /// The display name: `贵州茅台`, `中国平安`.
    pub(super) name: String,
    /// The exchange suffix: `SH`, `SZ`, `BJ`.
    pub(super) exchange: Option<String>,
    /// The normalised asset type: `a-share`, `a-share-index`, …
    pub(super) asset_type: String,
}

impl Listed {
    fn matches(&self, needle: &str, upper: &str) -> bool {
        normalize(&self.thscode).contains(needle)
            || normalize(&self.ticker).contains(needle)
            || self.name.to_uppercase().contains(upper)
    }

    fn hit(&self) -> SearchResult {
        SearchResult::new(DataSource::Tonghuashun, &self.thscode, &self.thscode)
            .named(Some(&self.name), None)
    }
}

impl SymbolSearch for Tonghuashun {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        let key = self.key()?;
        let needle = normalize(query);
        if needle.is_empty() {
            return Ok(Found::none());
        }
        let upper = query.trim().to_uppercase();
        // Every asset type the lists name is returned: the venue decides the kind from
        // `asset_type`, not from the query. Forex and anything else are refused later,
        // never sent to the wrong endpoint.
        let path = format!(
            "/api/meta/tickers/search?q={}&limit=50",
            encode_component(query.trim())
        );
        let body = self.api.get(&key, &path, LIST_STATUSES, Retry::Transient)?;
        let value = json(DataSource::Tonghuashun, &body)?;
        let data = value
            .get("data")
            .and_then(Value::as_object)
            .ok_or_else(|| {
                ProviderError::malformed(DataSource::Tonghuashun, "expected a data object")
            })?;
        let rows = data.get("item").and_then(Value::as_array).ok_or_else(|| {
            ProviderError::malformed(DataSource::Tonghuashun, "expected a ticker list")
        })?;
        let mut hits = Vec::new();
        for row in rows {
            let thscode = row.get("thscode").and_then(Value::as_str).unwrap_or("");
            if thscode.is_empty() {
                continue;
            }
            let name = row.get("name").and_then(Value::as_str).unwrap_or("");
            let exchange = row.get("exchange").and_then(Value::as_str);
            let asset_type = row.get("asset_type").and_then(Value::as_str).unwrap_or("");
            let listed = Listed {
                thscode: thscode.to_owned(),
                ticker: row
                    .get("ticker")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                name: name.to_owned(),
                exchange: exchange.map(str::to_owned),
                asset_type: asset_type.to_owned(),
            };
            if listed.matches(&needle, &upper) {
                hits.push(listed.hit());
            }
        }
        Ok(Found::ranked(
            hits,
            needle,
            crate::venue::search::Cut::First(WIDE_HITS),
        ))
    }
}

impl NamedAssets for Tonghuashun {
    fn fetch_asset_names(&self) -> Vec<(String, String)> {
        let Ok(key) = self.key() else {
            return Vec::new();
        };
        let Ok(markets) = self.catalog.get(|| self.download(&key)) else {
            return Vec::new();
        };
        markets
            .iter()
            .map(|market| (market.ticker.to_uppercase(), market.name.clone()))
            .collect()
    }
}

impl Tonghuashun {
    /// What Tonghuashun lists `ticker` as: the company and the exchange it trades on.
    pub fn stock_listing(&self, ticker: &str) -> Result<Option<StockListing>, ProviderError> {
        let key = self.key()?;
        let markets = self.catalog.get(|| self.download(&key))?;
        Ok(markets
            .iter()
            .find(|market| market.ticker.eq_ignore_ascii_case(ticker.trim()))
            .map(|market| StockListing {
                company: company_name(&market.name),
                exchange: market.exchange.clone(),
            }))
    }

    /// Every A-share and index, paged to the end: one request per 10,000 rows.
    pub(super) fn download(&self, key: &str) -> Result<Vec<Listed>, ProviderError> {
        let mut markets = Vec::new();
        let mut seen = HashSet::new();
        let mut offset: i64 = 0;
        loop {
            let path = format!("/api/meta/tickers/list?limit=10000&offset={offset}");
            let body = self.api.get(key, &path, LIST_STATUSES, Retry::Transient)?;
            let value = json(DataSource::Tonghuashun, &body)?;
            let data = value
                .get("data")
                .and_then(Value::as_object)
                .ok_or_else(|| {
                    ProviderError::malformed(DataSource::Tonghuashun, "expected a data object")
                })?;
            let rows = data.get("item").and_then(Value::as_array).ok_or_else(|| {
                ProviderError::malformed(DataSource::Tonghuashun, "expected a ticker list")
            })?;
            if rows.is_empty() {
                break;
            }
            for row in rows {
                let thscode = match row.get("thscode").and_then(Value::as_str) {
                    Some(thscode) if !thscode.is_empty() => thscode.to_owned(),
                    _ => continue,
                };
                if !seen.insert(thscode.clone()) {
                    continue;
                }
                let ticker = row
                    .get("ticker")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let name = row
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let exchange = row
                    .get("exchange")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let asset_type = row
                    .get("asset_type")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                markets.push(Listed {
                    thscode,
                    ticker,
                    name,
                    exchange,
                    asset_type,
                });
            }
            if rows.len() < 10000 {
                break;
            }
            offset += 10000;
        }
        Ok(markets)
    }
}

#[cfg(test)]
mod tests {
    use crate::error::ErrorKind;

    use super::*;
    use crate::ports::fakes::Rig;

    const SEARCH_ANSWER: &str = r#"{"code":0,"message":"success","data":{"timestamp":1716105600000,"item":[
        {"thscode":"601318.SH","ticker":"601318","name":"中国平安","exchange":"SH","asset_type":"a-share"},
        {"thscode":"399001.SZ","ticker":"399001","name":"深证成指","exchange":"SZ","asset_type":"a-share-index"}
    ]}}"#;

    fn venue(rig: &Rig) -> Tonghuashun {
        rig.credentials.save_tonghuashun("k");
        Tonghuashun::new(&rig.context())
    }

    #[test]
    fn shares_and_indices_are_found_by_ticker_or_name() {
        let rig = Rig::new();
        rig.http.on("/api/meta/tickers/search", SEARCH_ANSWER);
        rig.credentials.save_tonghuashun("k");
        let venue = venue(&rig);
        let symbols = |query: &str| -> Vec<String> {
            rig.http.on("/api/meta/tickers/search", SEARCH_ANSWER);
            venue
                .search_tickers(query)
                .expect("hits")
                .hits
                .into_iter()
                .map(|hit| hit.full_symbol)
                .collect()
        };
        assert_eq!(symbols("601318"), ["601318.SH"]);
        assert_eq!(symbols("平安"), ["601318.SH"]);
        assert_eq!(symbols("深证成指"), ["399001.SZ"]);
        assert_eq!(symbols("399001"), ["399001.SZ"]);
    }

    #[test]
    fn without_a_key_search_says_so_and_asks_nobody() {
        let rig = Rig::new();
        let venue = Tonghuashun::new(&rig.context());
        let error = venue.search_tickers("aapl").expect_err("no key");
        assert_eq!(error.kind, ErrorKind::MissingKey);
        assert!(rig.http.urls().is_empty());
    }

    #[test]
    fn the_search_query_is_percent_encoded_in_the_url() {
        let rig = Rig::new();
        rig.http.on("/api/meta/tickers/search", SEARCH_ANSWER);
        rig.credentials.save_tonghuashun("k");
        let venue = venue(&rig);
        venue.search_tickers("沪深").expect("hits");
        let asked = rig
            .http
            .urls()
            .into_iter()
            .find(|url| url.contains("/api/meta/tickers/search"))
            .expect("a search request");
        assert!(
            asked.contains("q=%E6%B2%AA%E6%B7%B1"),
            "Chinese query must be encoded: {asked}"
        );
        assert!(
            !asked.contains("沪深"),
            "no raw non-ASCII bytes in the address: {asked}"
        );
    }

    #[test]
    fn an_ampersand_in_the_query_is_encoded_not_a_parameter_separator() {
        let rig = Rig::new();
        rig.http.on("/api/meta/tickers/search", SEARCH_ANSWER);
        rig.credentials.save_tonghuashun("k");
        let venue = venue(&rig);
        venue.search_tickers("A&B").expect("hits");
        let asked = rig
            .http
            .urls()
            .into_iter()
            .find(|url| url.contains("/api/meta/tickers/search"))
            .expect("a search request");
        assert!(
            asked.contains("q=A%26B"),
            "ampersand must be encoded: {asked}"
        );
        assert!(
            !asked.contains("q=A&B"),
            "raw & must not split the query into two parameters: {asked}"
        );
    }
}
