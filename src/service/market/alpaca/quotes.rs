//! Alpaca's prices for a watchlist. `/v2/stocks/snapshots` answers every symbol asked for in one
//! request, signed with the user's keys.

use super::wire::MARKET_STATUSES;
use super::{Alpaca, BARS_URL};
use crate::model::DataSource;
use crate::model::exchange::Market;
use crate::model::market::quote::{SourceQuote, VolumeKind};
use crate::service::market::error::ProviderError;
use crate::service::market::ports::http::{Request, Retry};
use crate::service::market::venue::quotes::{Fetched, QuoteRequest, QuoteSource};
use crate::service::market::venue::ticker::{json, number};
use serde_json::Value;
use std::collections::HashMap;

impl QuoteSource for Alpaca {
    fn batch_size(&self, _: Market) -> usize {
        200
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        let (key, secret) = self.keys()?;
        let symbols = requests
            .iter()
            .map(|request| request.symbol.as_str())
            .collect::<Vec<_>>()
            .join(",");
        let url = format!("{BARS_URL}/snapshots?symbols={symbols}&feed=iex");
        // The caller owns backoff: a refused round is not asked again.
        let body = self.http.fetch(
            DataSource::Alpaca,
            &Request::get(&url)
                .headers(&[("APCA-API-KEY-ID", &key), ("APCA-API-SECRET-KEY", &secret)])
                .retry(Retry::Never)
                .statuses(MARKET_STATUSES),
        )?;
        parse(&body, requests).map(Fetched::from_quotes)
    }
}

/// `/v2/stocks/snapshots`: the latest trade, and the previous session's close as the
/// day-change reference. The daily bar stands in while a symbol has no trade yet.
fn parse(
    body: &str,
    requests: &[QuoteRequest],
) -> Result<HashMap<String, SourceQuote>, ProviderError> {
    let value = json(DataSource::Alpaca, body)?;
    let snapshots = value.as_object().ok_or_else(|| {
        ProviderError::malformed(DataSource::Alpaca, "expected a snapshot object")
    })?;
    let mut quotes = HashMap::new();
    for request in requests {
        let Some(snapshot) = snapshots.get(request.symbol.as_str()) else {
            continue;
        };
        let Some(price) = number(snapshot.pointer("/latestTrade/p"))
            .or_else(|| number(snapshot.pointer("/dailyBar/c")))
            .filter(|price| *price > 0.0)
        else {
            continue;
        };
        let volume = number(snapshot.pointer("/dailyBar/v"));
        quotes.insert(
            request.symbol.as_str().to_owned(),
            SourceQuote {
                price,
                previous_day_price: number(snapshot.pointer("/prevDailyBar/c")),
                volume_24h: volume,
                volume_kind: volume.map(|_| VolumeKind::Shares),
                timestamp_ms: snapshot
                    .pointer("/latestTrade/t")
                    .and_then(Value::as_str)
                    .and_then(crate::calendar::parse_iso8601),
            },
        );
    }
    Ok(quotes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::market::error::{ErrorKind, Scope};
    use crate::service::market::ports::fakes::{Rig, Sent};
    use crate::service::market::ports::http::Error;
    use crate::service::market::venue::quotes::Outcome;

    #[test]
    fn prefers_the_latest_trade_and_falls_back_to_the_daily_bar() {
        let body = r#"{
            "AAPL":{"latestTrade":{"p":190.5,"t":"2024-01-15T15:00:00Z"},"dailyBar":{"c":190,"v":1000},"prevDailyBar":{"c":188}},
            "TSLA":{"dailyBar":{"c":200,"v":5}},
            "ZERO":{"latestTrade":{"p":0}}
        }"#;
        let quotes = parse(
            body,
            &[
                QuoteRequest::plain(crate::model::DataSource::Alpaca, "aapl"),
                QuoteRequest::plain(crate::model::DataSource::Alpaca, "TSLA"),
                QuoteRequest::plain(crate::model::DataSource::Alpaca, "ZERO"),
                QuoteRequest::plain(crate::model::DataSource::Alpaca, "MISSING"),
            ],
        )
        .unwrap();
        assert_eq!(quotes.len(), 2);
        let aapl = &quotes["AAPL"];
        assert_eq!((aapl.price, aapl.previous_day_price), (190.5, Some(188.0)));
        assert_eq!(aapl.volume_kind, Some(VolumeKind::Shares));
        assert_eq!(aapl.timestamp_ms, Some(1_705_330_800_000));
        assert_eq!(quotes["TSLA"].price, 200.0);
        assert_eq!(quotes["TSLA"].previous_day_price, None);
    }

    const SNAPSHOTS: &str = r#"{"AAPL":{"latestTrade":{"p":190.5,"t":"2024-01-15T15:00:00Z"},"dailyBar":{"c":190,"v":1000},"prevDailyBar":{"c":188}}}"#;

    fn fetch(rig: &Rig) -> Result<Outcome, ProviderError> {
        Alpaca::new(&rig.context())
            .fetch_quotes(
                Market::Spot,
                &[
                    QuoteRequest::plain(crate::model::DataSource::Alpaca, "aapl"),
                    QuoteRequest::plain(crate::model::DataSource::Alpaca, "TSLA"),
                ],
            )
            .map(|fetched| fetched.outcome)
    }

    #[test]
    fn a_round_is_one_signed_request_for_every_symbol_that_is_never_asked_again() {
        let rig = Rig::new();
        rig.credentials.save_alpaca("key-id", "secret");
        rig.http.on("/v2/stocks/snapshots", SNAPSHOTS);
        let outcome = fetch(&rig).expect("priced");
        assert_eq!(outcome.quotes["AAPL"].price, 190.5);
        assert_eq!(
            rig.http.sent(),
            [Sent {
                url: "https://data.alpaca.markets/v2/stocks/snapshots?symbols=AAPL,TSLA&feed=iex"
                    .to_owned(),
                headers: vec![
                    ("APCA-API-KEY-ID".to_owned(), "key-id".to_owned()),
                    ("APCA-API-SECRET-KEY".to_owned(), "secret".to_owned()),
                ],
                retry: Retry::Never,
                max_body_bytes: None,
                pace: None,
            }]
        );
        assert_eq!(rig.credentials.alpaca_lookups(), 1);
    }

    #[test]
    fn without_keys_nothing_is_asked() {
        let rig = Rig::new();
        assert_eq!(fetch(&rig).unwrap_err().kind, ErrorKind::MissingKey);
        assert!(rig.http.sent().is_empty());
    }

    #[test]
    fn a_400_names_an_unknown_symbol_and_the_keys_and_a_limit_are_the_sources() {
        let kind = |status: u16| {
            let rig = Rig::new();
            rig.credentials.save_alpaca("key-id", "secret");
            rig.http.fail("/v2/stocks/snapshots", Error::Status(status));
            fetch(&rig).unwrap_err().kind
        };
        assert_eq!(kind(400).scope(), Scope::Symbol);
        assert_eq!(kind(401), ErrorKind::Unauthorized);
        assert_eq!(kind(403), ErrorKind::Unauthorized);
        assert_eq!(kind(429), ErrorKind::RateLimited);
        assert_eq!(kind(404).scope(), Scope::Source);
    }
}
