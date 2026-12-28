//! Kraken's market list: every market that is online, and the search over it.

use super::wire::result_of;
use super::{BASE_URL, Kraken};
use crate::catalog::search::{self, ListedMarket};
use crate::error::{Asked, ProviderError};
use crate::venue::price_steps::PriceSteps;
use crate::venue::search::{Found, SymbolSearch};
use degenview_market_core::{DataSource, VenueSymbol};
use serde::{Deserialize, Serialize};
use serde_json::Value;

impl SymbolSearch for Kraken {
    /// `BTC/USD`, `btc-usd`, `BTCUSD` and the legacy `XBTUSD` are one query.
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        search::find(query, || self.catalog.get(|| self.download_pairs()))
    }
}

/// One tradable market from `AssetPairs`: all the search needs of it.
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
    const SOURCE: DataSource = DataSource::Kraken;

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

impl Kraken {
    fn download_pairs(&self) -> Result<Vec<Pair>, ProviderError> {
        parse_pairs(&self.get(&format!("{BASE_URL}/AssetPairs"))?)
    }
}

/// `wsname` is `XBT/USD`: the market as `BTC/USD`, which is how every Kraken API spells it.
fn parse_pairs(body: &str) -> Result<Vec<Pair>, ProviderError> {
    let result = result_of(body, Asked::List)?;
    let pairs = result
        .as_object()
        .ok_or_else(|| ProviderError::malformed(DataSource::Kraken, "expected a pair list"))?;
    Ok(pairs
        .values()
        .filter(|pair| pair.get("status").and_then(Value::as_str) == Some("online"))
        .filter_map(|pair| {
            let id = VenueSymbol::new(DataSource::Kraken, pair.get("wsname")?.as_str()?)
                .as_str()
                .to_owned();
            let (base, quote) = id.split_once('/')?;
            let (base, quote) = (base.to_owned(), quote.to_owned());
            (!base.is_empty() && !quote.is_empty() && !quote.contains('/')).then_some(Pair {
                id,
                base,
                quote,
                // Not `tick_size`: on a handful of markets it is ten times what they trade in.
                tick: search::step_of_places(pair, "pair_decimals"),
            })
        })
        .collect())
}

impl PriceSteps for Kraken {
    fn price_step(&self, symbol: &str) -> Result<Option<f64>, ProviderError> {
        search::price_step(&self.catalog, symbol, || self.download_pairs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorKind;
    use crate::kraken::INFO;
    use crate::ports::fakes::Rig;
    use crate::venue::search::Order;
    use std::sync::Arc;

    fn venue(rig: &Rig) -> Kraken {
        Kraken::new(&rig.context())
    }

    #[test]
    fn the_market_list_is_downloaded_once_a_day_and_searched_by_the_common_names() {
        let rig = Rig::new();
        rig.http.on(
            "/AssetPairs",
            r#"{"error":[],"result":{
                "XXBTZUSD":{"wsname":"XBT/USD","status":"online"},
                "OLDUSD":{"wsname":"OLD/USD","status":"cancel_only"}}}"#,
        );
        let kraken = venue(&rig);
        let found = kraken.search_tickers("xbtusd").expect("hits").hits;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].symbol, "BTC/USD");
        venue(&rig).search_tickers("btc").expect("hits");
        let sent = rig.http.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].pace, INFO.pace);
    }

    #[test]
    fn a_search_by_the_legacy_name_looks_for_the_common_name() {
        let rig = Rig::new();
        rig.http.on(
            "/AssetPairs",
            r#"{"error":[],"result":{
                "TBTCUSD":{"wsname":"TBTC/USD","status":"online"},
                "WBTCUSD":{"wsname":"WBTC/USD","status":"online"},
                "SNXXBT":{"wsname":"SNX/XBT","status":"online"},
                "XXBTZEUR":{"wsname":"XBT/EUR","status":"online"},
                "XXBTZUSD":{"wsname":"XBT/USD","status":"online"}}}"#,
        );
        let kraken = venue(&rig);
        let looked_for = |query| kraken.search_tickers(query).expect("hits").order;
        assert_eq!(looked_for("xbt"), Order::ranked("BTC"));
        assert_eq!(looked_for("btc"), looked_for("xbt"));
        assert_eq!(looked_for("xbtusd"), looked_for("btc/usd"));
        assert_eq!(looked_for("snxxbt"), looked_for("snx/btc"));
    }

    #[test]
    fn legacy_letters_inside_a_listed_name_are_not_rewritten() {
        let rig = Rig::new();
        rig.http.on(
            "/AssetPairs",
            r#"{"error":[],"result":{
                "AIXBTUSD":{"wsname":"AIXBT/USD","status":"online"},
                "DAIXBT":{"wsname":"DAI/XBT","status":"online"},
                "SNXXBT":{"wsname":"SNX/XBT","status":"online"},
                "XXBTZUSD":{"wsname":"XBT/USD","status":"online"}}}"#,
        );
        let kraken = venue(&rig);
        let found = |query| {
            let hits = kraken.search_tickers(query).expect("hits").hits;
            hits.into_iter().map(|hit| hit.symbol).collect::<Vec<_>>()
        };
        assert_eq!(found("aixbt"), ["AIXBT/USD"]);
        assert_eq!(found("aixbt/usd"), ["AIXBT/USD"]);
        assert_eq!(found("snx/btc"), ["SNX/BTC"]);
        assert_eq!(found("xbt/usd"), ["BTC/USD"]);
    }

    #[test]
    fn the_catalog_keeps_only_online_markets_under_their_common_names() {
        let body = r#"{"error":[],"result":{
            "XXBTZUSD":{"wsname":"XBT/USD","status":"online"},
            "XDGUSD":{"wsname":"XDG/USD","status":"online"},
            "OLDUSD":{"wsname":"OLD/USD","status":"cancel_only"},
            "NOWS":{"status":"online"}
        }}"#;
        let mut ids: Vec<String> = parse_pairs(body)
            .expect("pairs")
            .into_iter()
            .map(|pair| format!("{} {} {}", pair.id, pair.base, pair.quote))
            .collect();
        ids.sort();
        assert_eq!(ids, ["BTC/USD BTC USD", "DOGE/USD DOGE USD"]);
        assert!(parse_pairs("not json").is_err());
    }

    #[test]
    fn a_pair_is_found_however_it_is_separated_or_spelled() {
        let pairs = vec![
            Pair {
                tick: None,
                id: "BTC/USD".into(),
                base: "BTC".into(),
                quote: "USD".into(),
            },
            Pair {
                tick: None,
                id: "ETH/BTC".into(),
                base: "ETH".into(),
                quote: "BTC".into(),
            },
        ];
        let pairs = Arc::new(pairs);
        let ask = |query: &str| search::find(query, || Ok(Arc::clone(&pairs))).unwrap().hits;
        for query in ["btcusd", "BTC/USD", "btc-usd", "BTC USD", "xbtusd"] {
            let found = ask(query);
            assert_eq!(found.len(), 1, "{query}");
            assert_eq!(found[0].source, DataSource::Kraken);
            assert_eq!(found[0].symbol, "BTC/USD");
            assert_eq!(found[0].base.as_deref(), Some("BTC"));
            assert_eq!(found[0].quote.as_deref(), Some("USD"));
        }
        assert_eq!(ask("BTC").len(), 2);
    }

    #[test]
    fn a_pair_list_the_exchange_refuses_is_no_unknown_pair() {
        let body = r#"{"error":["EQuery:Unknown asset pair"]}"#;
        assert!(parse_pairs(body).is_err_and(|error| error.kind != ErrorKind::UnknownSymbol));
    }
}
