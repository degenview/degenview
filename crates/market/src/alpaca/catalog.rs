//! Alpaca's asset list: every tradable US equity, and the search over it.

use super::Alpaca;
use super::funds::is_fund;
use super::wire::ACCOUNT_STATUSES;
use crate::catalog::search::WIDE_HITS;
use crate::error::ProviderError;
use crate::ports::http::Request;
use crate::venue::search::{Cut, Found, SearchResult, StockListing, SymbolSearch};
use degenview_market_core::DataSource;
use degenview_market_core::market::asset_name::company_name;
use degenview_market_core::market::option;
use serde::{Deserialize, Serialize};
use serde_json::Value;

impl SymbolSearch for Alpaca {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        // Credentials first: with none saved, a cached list must not make search seem available.
        let (key, secret) = self.keys()?;
        let needle = query.trim().to_uppercase();
        // A contract typed whole is one market, in no list of assets.
        if let Some(contract) = option::parse(&needle) {
            let label = format!(
                "{needle}{}{}",
                crate::venue::search::NAME_SEPARATOR,
                contract.name()
            );
            let result = SearchResult::new(DataSource::Alpaca, label, needle.clone());
            return Ok(Found::ranked(vec![result], needle, Cut::First(1)));
        }
        let assets = self.catalog.get(|| self.download_assets(&key, &secret))?;
        let funds = self.funds();

        let results: Vec<SearchResult> = assets
            .iter()
            .filter(|asset| {
                asset.symbol.to_uppercase().contains(&needle)
                    || asset.name.to_uppercase().contains(&needle)
            })
            .map(|asset| {
                SearchResult::new(
                    degenview_market_core::DataSource::Alpaca,
                    format!(
                        "{}{}{}",
                        asset.symbol,
                        crate::venue::search::NAME_SEPARATOR,
                        company_name(&asset.name)
                    ),
                    asset.symbol.clone(),
                )
                .fund(is_fund(&funds, &asset.symbol))
            })
            .collect();
        Ok(Found::ranked(results, needle, Cut::First(WIDE_HITS)))
    }
}

/// One tradable US equity from `/v2/assets`: all the search and a chart's header need of it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Asset {
    symbol: String,
    name: String,
    /// Alpaca's code for the exchange (`NASDAQ`, `ARCA`). A list cached before it was kept has none
    /// until it is next downloaded.
    #[serde(default)]
    exchange: Option<String>,
}

/// How TradingView names the exchange behind one of Alpaca's codes (measured on its legend:
/// SPY, Alpaca's `ARCA`, and B2Gold, Alpaca's `AMEX`, both read `AMEX`; `NASDAQ`, `NYSE` and
/// `OTC` read as they are).
fn exchange_name(code: &str) -> String {
    match code.trim().to_ascii_uppercase().as_str() {
        "ARCA" => "AMEX".to_owned(),
        other => other.to_owned(),
    }
}

impl Alpaca {
    /// What Alpaca lists `ticker` as, from the asset list searches use (downloaded at most once a
    /// day). `None` for a ticker it does not list.
    pub fn stock_listing(&self, ticker: &str) -> Result<Option<StockListing>, ProviderError> {
        let (key, secret) = self.keys()?;
        let assets = self.catalog.get(|| self.download_assets(&key, &secret))?;
        Ok(assets
            .iter()
            .find(|asset| asset.symbol.eq_ignore_ascii_case(ticker.trim()))
            .map(|asset| StockListing {
                company: company_name(&asset.name),
                exchange: asset
                    .exchange
                    .as_deref()
                    .filter(|code| !code.trim().is_empty())
                    .map(exchange_name),
            }))
    }

    fn download_assets(&self, key: &str, secret: &str) -> Result<Vec<Asset>, ProviderError> {
        let url = "https://paper-api.alpaca.markets/v2/assets?status=active&asset_class=us_equity";
        let body = self.http.fetch(
            DataSource::Alpaca,
            &Request::get(url)
                .headers(&[("APCA-API-KEY-ID", key), ("APCA-API-SECRET-KEY", secret)])
                .max_body_bytes(32 * 1024 * 1024)
                .statuses(ACCOUNT_STATUSES),
        )?;
        parse_assets(&body)
    }
}

fn parse_assets(body: &str) -> Result<Vec<Asset>, ProviderError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| ProviderError::malformed(DataSource::Alpaca, error))?;
    Ok(value
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|asset| asset.get("tradable").and_then(Value::as_bool) == Some(true))
        .filter_map(|asset| {
            Some(Asset {
                symbol: asset.get("symbol")?.as_str()?.to_owned(),
                name: asset.get("name")?.as_str()?.to_owned(),
                exchange: asset
                    .get("exchange")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alpaca::tests::{KEY_HEADERS, headers_of, venue};
    use crate::ports::fakes::Rig;
    use crate::venue::search::{Cut, Order};

    #[test]
    fn the_asset_list_is_downloaded_once_a_day_with_the_keys_and_a_limit_of_its_own() {
        let rig = Rig::new();
        rig.http.on(
            "/v2/assets?",
            r#"[{"symbol":"AAPL","name":"Apple Inc. Common Stock","tradable":true},
                {"symbol":"HALT","name":"Halted Corp","tradable":false}]"#,
        );
        let found = venue(&rig).search_tickers("apple").expect("hits").hits;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].full_symbol, "AAPL");
        venue(&rig).search_tickers("aapl").expect("hits");
        let sent: Vec<_> = rig
            .http
            .sent()
            .into_iter()
            .filter(|request| request.url.contains("/v2/assets"))
            .collect();
        assert_eq!(sent.len(), 1);
        assert_eq!(
            sent[0].url,
            "https://paper-api.alpaca.markets/v2/assets?status=active&asset_class=us_equity"
        );
        assert_eq!(headers_of(&sent[0]), KEY_HEADERS);
        assert_eq!(sent[0].max_body_bytes, Some(32 * 1024 * 1024));
    }

    #[test]
    fn the_catalog_keeps_only_tradable_named_assets() {
        let body = r#"[
            {"symbol":"AAPL","name":"Apple Inc. Common Stock","tradable":true},
            {"symbol":"HALT","name":"Halted Corp","tradable":false},
            {"symbol":"NONAME","tradable":true}
        ]"#;
        let assets = parse_assets(body).expect("assets");
        assert_eq!(assets.len(), 1);
        assert_eq!(assets[0].symbol, "AAPL");
        assert_eq!(assets[0].name, "Apple Inc. Common Stock");
        assert!(parse_assets("[").is_err());
    }

    #[test]
    fn its_hits_are_for_the_app_to_rank_by_the_company_and_cut_to_thirty_of_each_kind() {
        let rig = Rig::new();
        rig.http.on(
            "/v2/assets?",
            r#"[{"symbol":"PAPL","name":"Pineapple Holdings","tradable":true},
                {"symbol":"AAPL","name":"Apple Inc. Common Stock","tradable":true}]"#,
        );
        let alpaca = venue(&rig);
        let found = alpaca.search_tickers("  apple ").expect("hits");
        assert_eq!(found.order, Order::ranked("APPLE"));
        assert_eq!(found.cut, Cut::First(WIDE_HITS));
        assert_eq!(found.hits.len(), 2);
    }

    #[test]
    fn a_stock_is_listed_as_its_company_and_exchange() {
        let rig = Rig::new();
        rig.http.on(
            "/v2/assets?",
            r#"[{"symbol":"AAPL","name":"Apple Inc. Common Stock","exchange":"NASDAQ","tradable":true},
                {"symbol":"SPY","name":"SPDR S&P 500 ETF Trust","exchange":"ARCA","tradable":true},
                {"symbol":"OLD","name":"Old Corp Common Stock","tradable":true}]"#,
        );
        let alpaca = venue(&rig);
        let listing = |ticker| alpaca.stock_listing(ticker).expect("answers");
        assert_eq!(
            listing("aapl"),
            Some(StockListing {
                company: "Apple Inc.".to_owned(),
                exchange: Some("NASDAQ".to_owned()),
            })
        );
        assert_eq!(
            listing("SPY").and_then(|stock| stock.exchange).as_deref(),
            Some("AMEX"),
            "NYSE Arca is AMEX on TradingView"
        );
        assert_eq!(listing("OLD").map(|stock| stock.exchange), Some(None));
        assert_eq!(listing("ZZZZ"), None);
        assert_eq!(rig.http.sent().len(), 1, "one download serves every ticker");
    }

    #[test]
    fn without_keys_a_stock_has_no_listing() {
        let rig = Rig::new();
        let error = Alpaca::new(&rig.context())
            .stock_listing("AAPL")
            .expect_err("keys are needed");
        assert_eq!(error.kind, crate::error::ErrorKind::MissingKey);
        assert!(rig.http.sent().is_empty());
    }

    #[test]
    fn a_hit_names_the_company_without_its_security_kind() {
        let rig = Rig::new();
        rig.http.on(
            "/v2/assets?",
            r#"[{"symbol":"TSLA","name":"Tesla, Inc. Common Stock","tradable":true}]"#,
        );
        let found = venue(&rig).search_tickers("tsla").expect("hits").hits;
        assert_eq!(found[0].symbol, "TSLA — Tesla, Inc.");
        assert_eq!(found[0].company(), Some("Tesla, Inc."));
    }
}
