//! Coinbase's prices for a watchlist. It has no multi-product price call: `/products/{id}/stats` is
//! one small request per product.

use super::{BASE_URL, Coinbase, PRODUCT_STATUSES};
use crate::model::exchange::Market;
use crate::model::watchlist::quote::{SourceQuote, VolumeKind};
use crate::model::{DataSource, VenueSymbol};
use crate::service::ProviderError;
use crate::service::market::error::Scope;
use crate::service::market::ports::http::{Request, Retry};
use crate::service::market::venue::quotes::{Fetched, Outcome, QuoteRequest, QuoteSource};
use crate::service::market::venue::ticker::{CONSECUTIVE_FAILURES, number, symbols_of};
use serde_json::Value;
use std::time::Duration;

impl QuoteSource for Coinbase {
    fn batch_size(&self, _: Market) -> usize {
        20
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        Ok(self.fetch(requests).into())
    }
}

impl Coinbase {
    fn fetch(&self, requests: &[QuoteRequest]) -> Outcome {
        // No multi-product price call; `/stats` is one small request per product, paced under
        // the exchange's public limit. A product that fails is reported, and the rest still answer.
        let mut outcome = Outcome::default();
        let mut streak = 0;
        for (index, request) in requests.iter().enumerate() {
            if index > 0 {
                std::thread::sleep(Duration::from_millis(125));
            }
            let id = VenueSymbol::new(DataSource::Coinbase, &request.symbol);
            let id = id.as_str();
            let url = format!("{BASE_URL}/products/{id}/stats");
            let get = Request::get(&url)
                .retry(Retry::Never)
                .statuses(PRODUCT_STATUSES);
            match self.http.fetch(DataSource::Coinbase, &get) {
                Ok(body) => {
                    streak = 0;
                    if let Some(quote) = parse_stats(&body, id, self.clock.now_ms()) {
                        outcome.quotes.insert(request.symbol.clone(), quote);
                    }
                }
                Err(failure) if failure.kind.scope() == Scope::Symbol => {
                    streak = 0;
                    outcome.rejected.insert(request.symbol.clone());
                }
                Err(failure) => {
                    let stop = failure.is_rate_limited() || {
                        streak += 1;
                        streak >= CONSECUTIVE_FAILURES
                    };
                    let upto = if stop { requests.len() } else { index + 1 };
                    outcome
                        .failed
                        .push((symbols_of(&requests[index..upto]), failure));
                    if stop {
                        break;
                    }
                }
            }
        }
        outcome
    }
}

/// 24h volume as a dollar turnover where the product is dollar-quoted, otherwise in base
/// units. Coinbase reports base volume only, so turnover is that volume priced at the last trade.
pub(super) fn volume(product_id: &str, base_volume: f64, price: f64) -> (f64, VolumeKind) {
    let quote = product_id.rsplit('-').next().unwrap_or("").to_uppercase();
    if ["USD", "USDC", "USDT"].contains(&quote.as_str()) {
        (base_volume * price, VolumeKind::QuoteCurrency)
    } else {
        (base_volume, VolumeKind::Base)
    }
}

/// `/products/{id}/stats`: `{"open","high","low","last","volume"}` as strings.
fn parse_stats(body: &str, product_id: &str, now_ms: i64) -> Option<SourceQuote> {
    let value: Value = serde_json::from_str(body).ok()?;
    let price = number(value.get("last")).filter(|price| *price > 0.0)?;
    let mut quote = SourceQuote {
        price,
        previous_day_price: number(value.get("open")),
        timestamp_ms: Some(now_ms),
        ..SourceQuote::default()
    };
    if let Some(base) = number(value.get("volume")) {
        let (volume, kind) = volume(product_id, base, price);
        quote.volume_24h = Some(volume);
        quote.volume_kind = Some(kind);
    }
    Some(quote)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::market::error::ErrorKind;
    use crate::service::market::ports::fakes::{Rig, Sent};
    use crate::service::market::ports::http::Error;

    const NOW: i64 = Rig::NOON;

    #[test]
    fn stats_price_volume_in_dollars_only_for_dollar_pairs() {
        let body = r#"{"open":"100","high":"120","low":"90","last":"110","volume":"50"}"#;
        let usd = parse_stats(body, "BTC-USD", NOW).unwrap();
        assert_eq!((usd.price, usd.previous_day_price), (110.0, Some(100.0)));
        assert_eq!(
            (usd.volume_24h, usd.volume_kind),
            (Some(5_500.0), Some(VolumeKind::QuoteCurrency))
        );
        let btc = parse_stats(body, "ETH-BTC", NOW).unwrap();
        assert_eq!(
            (btc.volume_24h, btc.volume_kind),
            (Some(50.0), Some(VolumeKind::Base))
        );
        assert!(parse_stats(r#"{"last":"0"}"#, "BTC-USD", NOW).is_none());
        assert!(parse_stats("nope", "BTC-USD", NOW).is_none());
    }

    const STATS: &str = r#"{"open":"100","high":"120","low":"90","last":"110","volume":"50"}"#;

    fn fetch(rig: &Rig, symbols: &[&str]) -> Outcome {
        let requests: Vec<QuoteRequest> = symbols.iter().map(|s| QuoteRequest::plain(s)).collect();
        Coinbase::new(&rig.context()).fetch(&requests)
    }

    #[test]
    fn a_product_is_one_stats_request_that_is_never_asked_again_and_stamped_by_the_clock() {
        let rig = Rig::new();
        rig.http.on("/products/BTC-USD/stats", STATS);
        let outcome = fetch(&rig, &["BTC-USD"]);
        assert_eq!(outcome.quotes["BTC-USD"].price, 110.0);
        assert_eq!(outcome.quotes["BTC-USD"].timestamp_ms, Some(NOW));
        assert_eq!(
            rig.http.sent(),
            [Sent {
                url: "https://api.exchange.coinbase.com/products/BTC-USD/stats".to_owned(),
                headers: Vec::new(),
                retry: Retry::Never,
                max_body_bytes: None,
                pace: None,
            }]
        );
    }

    #[test]
    fn a_404_is_a_product_it_does_not_list_and_the_others_still_answer() {
        let rig = Rig::new();
        rig.http
            .fail("/products/GONE-USD/stats", Error::Status(404));
        rig.http.on("/products/BTC-USD/stats", STATS);
        let outcome = fetch(&rig, &["GONE-USD", "BTC-USD"]);
        assert!(outcome.rejected.contains("GONE-USD"));
        assert_eq!(outcome.quotes["BTC-USD"].price, 110.0);
        assert!(outcome.failed.is_empty());
    }

    #[test]
    fn a_rate_limit_stops_the_round_and_names_the_products_left() {
        let rig = Rig::new();
        rig.http.fail("/products/BTC-USD/stats", Error::Status(429));
        let outcome = fetch(&rig, &["BTC-USD", "ETH-USD"]);
        assert_eq!(rig.http.urls().len(), 1, "nothing is asked after a limit");
        let [(symbols, failure)] = &outcome.failed[..] else {
            panic!("one failure: {:?}", outcome.failed);
        };
        assert_eq!(symbols, &["BTC-USD", "ETH-USD"]);
        assert_eq!(failure.kind, ErrorKind::RateLimited);
    }

    #[test]
    fn a_400_is_about_the_request_and_not_a_product() {
        let rig = Rig::new();
        rig.http.fail("/products/BTC-USD/stats", Error::Status(400));
        rig.http.fail("/products/ETH-USD/stats", Error::Status(403));
        let outcome = fetch(&rig, &["BTC-USD", "ETH-USD"]);
        assert!(outcome.rejected.is_empty());
        assert_eq!(outcome.failed.len(), 2);
    }
}
