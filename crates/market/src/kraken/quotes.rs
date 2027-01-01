//! Kraken's prices for a watchlist. `/Ticker?pair=…` answers the pairs asked for in one request.

use super::wire::result_of;
use super::{BASE_URL, Kraken};
use crate::error::{Asked, ProviderError};
use crate::ports::http::{Request, Retry};
use crate::url::encode_component;
use crate::venue::quotes::{Fetched, QuoteRequest, QuoteSource};
use crate::venue::ticker::{DOLLAR_QUOTES, number};
use degenview_market_core::DataSource;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::quote::{SourceQuote, VolumeKind};
use std::collections::HashMap;

impl QuoteSource for Kraken {
    fn batch_size(&self, _: Market) -> usize {
        100
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        // One unknown pair refuses the whole call: the engine bisects for it.
        let pairs: Vec<String> = requests
            .iter()
            .map(|request| encode_component(request.symbol.as_str()))
            .collect();
        // No wait for Kraken's one-a-second slot here: a round joins every source's request before
        // anything is applied, so a sleeping Kraken call (up to `ISOLATION_BUDGET` of them while a
        // refused pair is isolated) would hold back every other source's prices. A round is one call
        // and Kraken's own refusal backs the source off.
        let body = self.http.fetch(
            DataSource::Kraken,
            &Request::get(&format!("{BASE_URL}/Ticker?pair={}", pairs.join(",")))
                .retry(Retry::Never),
        )?;
        parse(&body, requests, self.clock.now_ms()).map(Fetched::from_quotes)
    }
}

/// 24h volume as a dollar turnover where the pair is dollar-quoted, otherwise in base units.
/// Kraken reports the base volume and the 24h vwap, so turnover is their product.
pub(super) fn volume(pair: &str, base_volume: f64, vwap: f64) -> (f64, VolumeKind) {
    let pair = pair.to_uppercase();
    if vwap > 0.0 && DOLLAR_QUOTES.iter().any(|quote| pair.ends_with(quote)) {
        (base_volume * vwap, VolumeKind::QuoteCurrency)
    } else {
        (base_volume, VolumeKind::Base)
    }
}

/// `/Ticker?pair=BTC/USD,…`: the last trade `c[0]`, the 24h volume `v[1]` and vwap `p[1]`. Its
/// `o` is the UTC day's open, not what the price was a day ago, and Kraken's REST has no rolling
/// 24h open, so no change is reported: the ticker socket's `change` gives it, and the engine keeps
/// that reference for a REST refresh of a market the socket has gone quiet about. A refusal of the
/// call is the provider's own code.
fn parse(
    body: &str,
    requests: &[QuoteRequest],
    now_ms: i64,
) -> Result<HashMap<String, SourceQuote>, ProviderError> {
    let result = result_of(body, Asked::Markets)?;
    let tickers = result
        .as_object()
        .ok_or_else(|| ProviderError::malformed(DataSource::Kraken, "expected a ticker list"))?;
    let mut quotes = HashMap::new();
    for request in requests {
        let Some(ticker) = tickers.get(request.symbol.as_str()) else {
            continue;
        };
        let pair = |key: &str, index: usize| number(ticker.get(key)?.get(index));
        let Some(price) = pair("c", 0).filter(|price| *price > 0.0) else {
            continue;
        };
        let mut quote = SourceQuote {
            price,
            timestamp_ms: Some(now_ms),
            ..SourceQuote::default()
        };
        if let (Some(base), Some(vwap)) = (pair("v", 1), pair("p", 1)) {
            let (volume, kind) = volume(request.symbol.as_str(), base, vwap);
            quote.volume_24h = Some(volume);
            quote.volume_kind = Some(kind);
        }
        quotes.insert(request.symbol.as_str().to_owned(), quote);
    }
    Ok(quotes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorKind;
    use crate::ports::fakes::{Rig, Sent};
    use crate::ports::http::Error;

    #[test]
    fn answers_by_the_pairs_asked_for_with_the_open_and_the_24h_volume() {
        let body = r#"{"error":[],"result":{
            "BTC/USD":{"c":["64297.1","0.0003"],"o":"64813.7","v":["1383.5","4526.9"],"p":["64571.4","64719.4"]},
            "ETH/BTC":{"c":["0.05","1"],"o":"0.049","v":["10","2000"],"p":["0.05","0.05"]},
            "DEAD/USD":{"c":["0","0"],"o":"1","v":["1","1"],"p":["1","1"]}
        }}"#;
        let quotes = parse(
            body,
            &[
                QuoteRequest::plain(degenview_market_core::DataSource::Kraken, "BTC/USD"),
                QuoteRequest::plain(degenview_market_core::DataSource::Kraken, "ETH/BTC"),
                QuoteRequest::plain(degenview_market_core::DataSource::Kraken, "DEAD/USD"),
                QuoteRequest::plain(degenview_market_core::DataSource::Kraken, "MISSING/USD"),
            ],
            Rig::NOON,
        )
        .unwrap();
        assert_eq!(quotes.len(), 2, "priceless and unlisted pairs are left out");
        let btc = &quotes["BTC/USD"];
        assert_eq!(btc.price, 64_297.1);
        // `o` is the UTC day's open, not what the price was a day ago: no change is reported.
        assert_eq!(btc.previous_day_price, None);
        assert_eq!(btc.timestamp_ms, Some(Rig::NOON));
        assert_eq!(
            (btc.volume_24h, btc.volume_kind),
            (Some(4526.9 * 64_719.4), Some(VolumeKind::QuoteCurrency))
        );
        // A pair quoted in a coin reports the units traded.
        let eth = &quotes["ETH/BTC"];
        assert_eq!(
            (eth.volume_24h, eth.volume_kind),
            (Some(2_000.0), Some(VolumeKind::Base))
        );
    }

    #[test]
    fn refusals_are_told_apart_by_their_code() {
        let refused =
            |code: &str| parse(&format!(r#"{{"error":["{code}"]}}"#), &[], 0).unwrap_err();
        let kind = |code: &str| refused(code).kind;
        assert_eq!(kind("EQuery:Unknown asset pair"), ErrorKind::UnknownSymbol);
        assert_eq!(kind("EAPI:Rate limit exceeded"), ErrorKind::RateLimited);
        assert_eq!(kind("EGeneral:Too many requests"), ErrorKind::RateLimited);
        assert_eq!(
            kind("EService:Unavailable"),
            ErrorKind::Refused(Some("Unavailable".to_owned()))
        );
        assert!(parse("not json", &[], 0).is_err());
        assert!(parse(r#"{"error":[]}"#, &[], 0).is_err());
    }

    const TICKER: &str = r#"{"error":[],"result":{"BTC/USD":{"c":["64297.1","0.0003"],"v":["1","2"],"p":["3","4"]}}}"#;

    #[test]
    fn a_round_is_one_ticker_request_with_no_wait_for_the_hosts_slot_and_no_retry() {
        let rig = Rig::new();
        rig.http.on("/Ticker", TICKER);
        let outcome = Kraken::new(&rig.context())
            .fetch_quotes(
                Market::Spot,
                &[
                    QuoteRequest::plain(degenview_market_core::DataSource::Kraken, "BTC/USD"),
                    QuoteRequest::plain(degenview_market_core::DataSource::Kraken, "ETH/USD"),
                ],
            )
            .expect("priced")
            .outcome;
        assert_eq!(outcome.quotes["BTC/USD"].price, 64_297.1);
        assert_eq!(
            rig.http.sent(),
            [Sent {
                url: "https://api.kraken.com/0/public/Ticker?pair=BTC%2FUSD,ETH%2FUSD".to_owned(),
                headers: Vec::new(),
                retry: Retry::Never,
                max_body_bytes: None,
                pace: None,
                body: None,
            }]
        );
    }

    #[test]
    fn a_400_is_about_the_request_and_a_429_is_a_limit() {
        let kind = |status: u16| {
            let rig = Rig::new();
            rig.http.fail("/Ticker", Error::Status(status));
            Kraken::new(&rig.context())
                .fetch_quotes(
                    Market::Spot,
                    &[QuoteRequest::plain(
                        degenview_market_core::DataSource::Kraken,
                        "BTC/USD",
                    )],
                )
                .unwrap_err()
                .kind
        };
        assert_eq!(kind(400), ErrorKind::Transport(Error::Status(400)));
        assert_eq!(kind(429), ErrorKind::RateLimited);
    }

    #[test]
    fn pairs_are_percent_encoded_in_the_url() {
        let rig = Rig::new();
        rig.http.on("/Ticker", TICKER);
        Kraken::new(&rig.context())
            .fetch_quotes(
                Market::Spot,
                &[
                    QuoteRequest::plain(degenview_market_core::DataSource::Kraken, "BTC/USD"),
                    QuoteRequest::plain(degenview_market_core::DataSource::Kraken, "X#Y/Z"),
                ],
            )
            .expect("priced");
        let asked = rig.http.urls().into_iter().next().expect("a quote request");
        assert!(
            asked.contains("pair=BTC%2FUSD,X%23Y%2FZ"),
            "pairs must be encoded: {asked}"
        );
        assert!(
            !asked.contains("X#Y/Z"),
            "raw # must not start a fragment: {asked}"
        );
    }
}
