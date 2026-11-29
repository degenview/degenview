//! Alpaca's asset list: every tradable US equity, and the search over it.

use super::Alpaca;
use super::wire::ACCOUNT_STATUSES;
use crate::model::DataSource;
use crate::service::market::catalog::search::WIDE_HITS;
use crate::service::market::error::ProviderError;
use crate::service::market::ports::http::Request;
use crate::service::market::venue::search::SearchResult;
use crate::service::market::venue::search::{Cut, Found, SymbolSearch};
use serde::{Deserialize, Serialize};
use serde_json::Value;

impl SymbolSearch for Alpaca {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        // Credentials first: with none saved, a cached list must not make search seem available.
        let (key, secret) = self.keys()?;
        let assets = self.catalog.get(|| self.download_assets(&key, &secret))?;

        let needle = query.trim().to_uppercase();
        let results: Vec<SearchResult> = assets
            .iter()
            .filter(|asset| {
                asset.symbol.to_uppercase().contains(&needle)
                    || asset.name.to_uppercase().contains(&needle)
            })
            .map(|asset| {
                SearchResult::new(
                    crate::model::DataSource::Alpaca,
                    format!(
                        "{}{}{}",
                        asset.symbol,
                        crate::service::market::venue::search::NAME_SEPARATOR,
                        asset.name
                    ),
                    asset.symbol.clone(),
                )
            })
            .collect();
        Ok(Found::ranked(results, needle, Cut::First(WIDE_HITS)))
    }
}

/// One tradable US equity from `/v2/assets`: all the search needs of it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Asset {
    symbol: String,
    name: String,
}

impl Alpaca {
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
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::market::alpaca::tests::{KEY_HEADERS, headers_of, venue};
    use crate::service::market::ports::fakes::Rig;
    use crate::service::market::venue::search::{Cut, Order};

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
        let sent = rig.http.sent();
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
    fn its_hits_are_ranked_by_the_company_and_cut_to_thirty() {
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
        let shown: Vec<String> = crate::service::search_in(&alpaca, "apple")
            .expect("hits")
            .into_iter()
            .map(|hit| hit.full_symbol)
            .collect();
        assert_eq!(shown, ["AAPL", "PAPL"]);
    }
}
