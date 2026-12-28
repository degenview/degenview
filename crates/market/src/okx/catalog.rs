//! OKX's market list: every spot market that is live, and the search over it.

use super::wire::data_rows;
use super::{BASE_URL, Okx};
use crate::catalog::search::{self, ListedMarket};
use crate::error::{Asked, ProviderError};
use crate::venue::price_steps::PriceSteps;
use crate::venue::search::{Found, SymbolSearch};
use degenview_market_core::DataSource;
use serde::{Deserialize, Serialize};
use serde_json::Value;

impl SymbolSearch for Okx {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        search::find(query, || self.catalog.get(|| self.download_pairs()))
    }
}

/// One tradable spot market from `/public/instruments`: all the search needs of it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Pair {
    id: String,
    base: String,
    quote: String,
    /// The smallest step its price moves in, as written.
    #[serde(default)]
    tick: Option<String>,
}

impl ListedMarket for Pair {
    const SOURCE: DataSource = DataSource::Okx;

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

impl Okx {
    fn download_pairs(&self) -> Result<Vec<Pair>, ProviderError> {
        parse_pairs(&self.get(&format!("{BASE_URL}/public/instruments?instType=SPOT"))?)
    }
}

fn parse_pairs(body: &str) -> Result<Vec<Pair>, ProviderError> {
    Ok(data_rows(body, Asked::List)?
        .iter()
        .filter(|row| row.get("state").and_then(Value::as_str) == Some("live"))
        .filter_map(|row| {
            let field = |key: &str| row.get(key)?.as_str().filter(|text| !text.is_empty());
            Some(Pair {
                id: field("instId")?.to_owned(),
                base: field("baseCcy")?.to_owned(),
                quote: field("quoteCcy")?.to_owned(),
                tick: field("tickSz").map(str::to_owned),
            })
        })
        .collect())
}

impl PriceSteps for Okx {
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

    fn venue(rig: &Rig) -> Okx {
        Okx::new(&rig.context())
    }

    #[test]
    fn the_market_list_is_downloaded_once_a_day_and_searched_locally() {
        let rig = Rig::new();
        rig.http.on(
            "/public/instruments?instType=SPOT",
            r#"{"code":"0","data":[
                {"instId":"BTC-USDT","state":"live","baseCcy":"BTC","quoteCcy":"USDT"},
                {"instId":"OLD-USDT","state":"suspend","baseCcy":"OLD","quoteCcy":"USDT"}]}"#,
        );
        let okx = venue(&rig);
        let found = okx.search_tickers("btcusdt").expect("hits").hits;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].symbol, "BTC-USDT");
        okx.search_tickers("old").expect("hits");
        venue(&rig).search_tickers("btc").expect("hits");
        assert_eq!(rig.http.urls().len(), 1);
    }

    #[test]
    fn the_catalog_keeps_only_live_markets_with_all_their_fields() {
        let body = r#"{"code":"0","data":[
            {"instId":"BTC-USDT","state":"live","baseCcy":"BTC","quoteCcy":"USDT"},
            {"instId":"OLD-USDT","state":"suspend","baseCcy":"OLD","quoteCcy":"USDT"},
            {"instId":"NOQUOTE","state":"live","baseCcy":"X","quoteCcy":""}
        ]}"#;
        let pairs = parse_pairs(body).expect("pairs");
        assert_eq!(pairs.len(), 1);
        assert_eq!(
            (
                pairs[0].id.as_str(),
                pairs[0].base.as_str(),
                pairs[0].quote.as_str()
            ),
            ("BTC-USDT", "BTC", "USDT")
        );
        assert!(parse_pairs("not json").is_err());
    }

    #[test]
    fn a_pair_is_found_however_it_is_separated() {
        let pairs = vec![
            Pair {
                tick: None,
                id: "BTC-USDT".into(),
                base: "BTC".into(),
                quote: "USDT".into(),
            },
            Pair {
                tick: None,
                id: "ETH-BTC".into(),
                base: "ETH".into(),
                quote: "BTC".into(),
            },
        ];
        let pairs = Arc::new(pairs);
        for query in ["btcusdt", "BTC-USDT", "btc/usdt", "BTC USDT"] {
            let found = search::find(query, || Ok(Arc::clone(&pairs))).unwrap().hits;
            assert_eq!(found.len(), 1, "{query}");
            assert_eq!(found[0].source, DataSource::Okx);
            assert_eq!(found[0].symbol, "BTC-USDT");
            assert_eq!(found[0].base.as_deref(), Some("BTC"));
            assert_eq!(found[0].quote.as_deref(), Some("USDT"));
        }
        let all = search::find("BTC", || Ok(Arc::clone(&pairs))).unwrap().hits;
        assert_eq!(all.len(), 2);
    }

    #[test]
    fn a_list_the_exchange_refuses_backs_the_source_off() {
        let body = r#"{"code":"51001","msg":"Instrument ID doesn't exist.","data":[]}"#;
        assert!(
            parse_pairs(body).is_err_and(|error| error.kind.scope() == crate::error::Scope::Source)
        );
    }

    #[test]
    fn its_hits_are_for_the_app_to_rank_with_usdt_as_the_main_quote_and_cut_to_twenty() {
        let rig = Rig::new();
        rig.http.on(
            "/public/instruments?instType=SPOT",
            r#"{"code":"0","data":[
                {"instId":"ETH-BTC","state":"live","baseCcy":"ETH","quoteCcy":"BTC"},
                {"instId":"WBTC-USDT","state":"live","baseCcy":"WBTC","quoteCcy":"USDT"},
                {"instId":"BTC-EUR","state":"live","baseCcy":"BTC","quoteCcy":"EUR"},
                {"instId":"BTC-USDT","state":"live","baseCcy":"BTC","quoteCcy":"USDT"}]}"#,
        );
        let search = venue(&rig);
        let found = search.search_tickers("btc").expect("hits");
        assert_eq!(found.order, Order::ranked("BTC"));
        assert_eq!(found.cut, Cut::First(HITS));
        assert_eq!(found.hits.len(), 4);
    }
}
