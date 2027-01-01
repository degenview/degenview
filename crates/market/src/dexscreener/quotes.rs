//! DexScreener's prices for a watchlist: pools priced by address, one request per network for up
//! to 30 of them, and the network of a pool saved without one.

use super::{BASE_URL, DexScreener};
use crate::error::{ErrorKind, ProviderError};
use crate::ports::http::{Request, Retry};
use crate::url::encode_pool;
use crate::venue::quotes::{Fetched, Outcome, PoolChains, QuoteRequest, QuoteSource};
use crate::venue::ticker::{from_change_percent, number};
use degenview_market_core::DataSource;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::quote::{SourceQuote, VolumeKind};
use serde_json::Value;
use std::collections::HashMap;

/// How many DEX pools one request prices.
const BATCH: usize = 30;

impl QuoteSource for DexScreener {
    fn batch_size(&self, _: Market) -> usize {
        BATCH
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        // One request per chain for up to 30 pools each. Pairs without a known chain are left out.
        let mut by_chain: Vec<(&str, Vec<&QuoteRequest>)> = Vec::new();
        for request in requests {
            if let Some(chain) = request.chain.as_deref().filter(|chain| *chain != "unknown") {
                match by_chain.iter_mut().find(|(name, _)| *name == chain) {
                    Some((_, pairs)) => pairs.push(request),
                    None => by_chain.push((chain, vec![request])),
                }
            }
        }
        let mut outcome = Outcome::default();
        let mut limited = false;
        for (chain, pairs) in by_chain {
            for page in pairs.chunks(BATCH) {
                let names: Vec<String> = page
                    .iter()
                    .map(|request| request.symbol.as_str().to_owned())
                    .collect();
                if limited {
                    outcome.failed.push((
                        names,
                        ProviderError::new(DataSource::DexScreener, ErrorKind::RateLimited),
                    ));
                    continue;
                }
                let addresses: Vec<String> = names.iter().map(|name| encode_pool(name)).collect();
                let addresses = addresses.join(",");
                let url = format!("{BASE_URL}/pairs/{chain}/{addresses}");
                // The caller owns backoff: a refused round is not asked again.
                match self.http.fetch(
                    DataSource::DexScreener,
                    &Request::get(&url).retry(Retry::Never),
                ) {
                    Ok(body) => {
                        outcome
                            .quotes
                            .extend(parse_pairs(&body, page, self.clock.now_ms()))
                    }
                    Err(failure) => {
                        limited = failure.is_rate_limited();
                        outcome.failed.push((names, failure));
                    }
                }
            }
        }
        Ok(outcome.into())
    }
}

impl PoolChains for DexScreener {
    fn resolve_chain(&self, address: &str) -> Option<String> {
        let body = self
            .http
            .fetch(
                DataSource::DexScreener,
                &Request::get(&format!("{BASE_URL}/search?q={}", encode_pool(address)))
                    .retry(Retry::Never),
            )
            .ok()?;
        parse_chain(&body, address)
    }
}

/// `{"pairs":[{"pairAddress","priceUsd","priceChange":{"h24"},"volume":{"h24"}}]}`.
fn parse_pairs(
    body: &str,
    requests: &[&QuoteRequest],
    now_ms: i64,
) -> HashMap<String, SourceQuote> {
    let Ok(value) = serde_json::from_str::<Value>(body) else {
        return HashMap::new();
    };
    let pairs: HashMap<String, &Value> = value
        .get("pairs")
        .and_then(Value::as_array)
        .map(|pairs| {
            pairs
                .iter()
                .filter_map(|pair| Some((pair.get("pairAddress")?.as_str()?.to_lowercase(), pair)))
                .collect()
        })
        .unwrap_or_default();
    let mut quotes = HashMap::new();
    for request in requests {
        let Some(pair) = pairs.get(&request.symbol.as_str().to_lowercase()) else {
            continue;
        };
        let Some(price) = number(pair.get("priceUsd")).filter(|price| *price > 0.0) else {
            continue;
        };
        let mut quote = from_change_percent(price, number(pair.pointer("/priceChange/h24")));
        quote.volume_24h = number(pair.pointer("/volume/h24"));
        quote.volume_kind = quote.volume_24h.map(|_| VolumeKind::QuoteCurrency);
        quote.timestamp_ms = Some(now_ms);
        quotes.insert(request.symbol.as_str().to_owned(), quote);
    }
    quotes
}

/// The network of the pair whose address is `address`, from a DEXScreener search.
fn parse_chain(body: &str, address: &str) -> Option<String> {
    let value: Value = serde_json::from_str(body).ok()?;
    value
        .get("pairs")?
        .as_array()?
        .iter()
        .find(|pair| {
            pair.get("pairAddress")
                .and_then(Value::as_str)
                .is_some_and(|candidate| candidate.eq_ignore_ascii_case(address))
        })?
        .get("chainId")?
        .as_str()
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::{Rig, Sent};
    use crate::ports::http::Error;
    use degenview_market_core::VenueSymbol;

    const NOW: i64 = Rig::NOON;

    fn on_solana(address: &str) -> QuoteRequest {
        QuoteRequest {
            symbol: VenueSymbol::new(DataSource::DexScreener, address),
            chain: Some("solana".to_owned()),
        }
    }

    #[test]
    fn pairs_match_by_address_ignoring_case() {
        let body = r#"{"pairs":[{"pairAddress":"0xAbC","priceUsd":"0.5","priceChange":{"h24":-50},"volume":{"h24":1234.5}}]}"#;
        let wanted = on_solana("0xabc");
        let other = on_solana("0xdef");
        let quotes = parse_pairs(body, &[&wanted, &other], NOW);
        assert_eq!(quotes.len(), 1);
        let quote = &quotes["0xabc"];
        assert_eq!(quote.price, 0.5);
        assert!((quote.previous_day_price.unwrap() - 1.0).abs() < 1e-9);
        assert_eq!(quote.volume_24h, Some(1234.5));
        assert_eq!(quote.timestamp_ms, Some(NOW));
        assert!(parse_pairs("garbage", &[&wanted], NOW).is_empty());
        assert!(parse_pairs(r#"{"pairs":null}"#, &[&wanted], NOW).is_empty());
    }

    #[test]
    fn chain_comes_from_the_matching_pair() {
        let body = r#"{"pairs":[
            {"pairAddress":"0x111","chainId":"ethereum"},
            {"pairAddress":"0xAAA","chainId":"base"}]}"#;
        assert_eq!(parse_chain(body, "0xaaa").as_deref(), Some("base"));
        assert_eq!(parse_chain(body, "0x999"), None);
        assert_eq!(parse_chain("{}", "0x1"), None);
    }

    const PAIRS: &str = r#"{"pairs":[{"pairAddress":"0xabc","priceUsd":"0.5","priceChange":{"h24":-50},"volume":{"h24":10}}]}"#;

    #[test]
    fn a_round_is_one_request_a_network_that_is_never_asked_again() {
        let rig = Rig::new();
        rig.http.on("/pairs/solana/0xabc,0xdef", PAIRS);
        let mut unknown = on_solana("0x999");
        unknown.chain = Some("unknown".to_owned());
        let outcome = DexScreener::new(&rig.context())
            .fetch_quotes(
                Market::Spot,
                &[on_solana("0xabc"), on_solana("0xdef"), unknown],
            )
            .expect("priced")
            .outcome;
        assert_eq!(outcome.quotes["0xabc"].price, 0.5);
        assert_eq!(
            rig.http.sent(),
            [Sent {
                url: "https://api.dexscreener.com/latest/dex/pairs/solana/0xabc,0xdef".to_owned(),
                headers: Vec::new(),
                retry: Retry::Never,
                max_body_bytes: None,
                pace: None,
                body: None,
            }]
        );
    }

    #[test]
    fn after_a_rate_limit_the_pools_not_yet_asked_fail_with_it_and_nothing_more_is_asked() {
        let rig = Rig::new();
        rig.http.fail("/pairs/solana/", Error::Status(429));
        let requests: Vec<QuoteRequest> = (0..BATCH + 1)
            .map(|index| on_solana(&format!("0x{index:03}")))
            .collect();
        let outcome = DexScreener::new(&rig.context())
            .fetch_quotes(Market::Spot, &requests)
            .expect("settled")
            .outcome;
        assert_eq!(rig.http.urls().len(), 1);
        assert_eq!(outcome.failed.len(), 2);
        assert!(
            outcome
                .failed
                .iter()
                .all(|(_, failure)| failure.is_rate_limited())
        );
    }

    #[test]
    fn a_pool_without_a_network_is_found_by_its_address_in_a_search() {
        let rig = Rig::new();
        rig.http.on(
            "/search?q=0xAAA",
            r#"{"pairs":[{"pairAddress":"0xaaa","chainId":"base"}]}"#,
        );
        let venue = DexScreener::new(&rig.context());
        assert_eq!(venue.resolve_chain("0xAAA").as_deref(), Some("base"));
        assert_eq!(rig.http.sent()[0].retry, Retry::Never);
        assert_eq!(
            venue.resolve_chain("0xBBB"),
            None,
            "a failed look-up has no network"
        );
    }
}
