//! Alpaca's prices for a watchlist. `/v2/stocks/snapshots` answers every symbol asked for in one
//! request, signed with the user's keys.

use super::wire::MARKET_STATUSES;
use super::{Alpaca, BARS_URL};
use crate::error::ProviderError;
use crate::ports::http::{Request, Retry};
use crate::venue::quotes::{Fetched, QuoteRequest, QuoteSource};
use crate::venue::ticker::{json, number};
use degenview_market_core::DataSource;
use degenview_market_core::calendar::parse_iso8601;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::quote::{SourceQuote, VolumeKind};
use degenview_market_core::market::session;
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

/// `/v2/stocks/snapshots`: the latest trade, and the close of the session before its day as the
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
        let trade_ms = time(snapshot.pointer("/latestTrade"));
        let Some((price, priced_ms)) = number(snapshot.pointer("/latestTrade/p"))
            .map(|price| (price, trade_ms))
            .or_else(|| {
                let bar = snapshot.pointer("/dailyBar");
                number(snapshot.pointer("/dailyBar/c")).map(|price| (price, time(bar)))
            })
            .filter(|(price, _)| *price > 0.0)
        else {
            continue;
        };
        let volume = number(snapshot.pointer("/dailyBar/v"));
        quotes.insert(
            request.symbol.as_str().to_owned(),
            SourceQuote {
                price,
                previous_day_price: priced_ms.and_then(|ms| close_before(snapshot, ms)),
                volume_24h: volume,
                volume_kind: volume.map(|_| VolumeKind::Shares),
                timestamp_ms: trade_ms,
            },
        );
    }
    Ok(quotes)
}

/// The `t` of a snapshot's trade or bar.
fn time(entry: Option<&Value>) -> Option<i64> {
    entry?.get("t")?.as_str().and_then(parse_iso8601)
}

/// The close of the newest session before the New York day of `price_ms`. A snapshot's
/// `dailyBar` is the newest session that has one, which is not today's before the open: which of
/// the two bars precedes the price is told by their days, not by their names.
fn close_before(snapshot: &Value, price_ms: i64) -> Option<f64> {
    let day = session::local_day(price_ms);
    let bar = ["/dailyBar", "/prevDailyBar"]
        .into_iter()
        .filter_map(|name| snapshot.pointer(name))
        .find(|bar| time(Some(bar)).is_some_and(|ms| session::local_day(ms) < day))?;
    number(bar.get("c"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::{ErrorKind, Scope};
    use crate::ports::fakes::{Rig, Sent};
    use crate::ports::http::Error;
    use crate::venue::quotes::Outcome;

    #[test]
    fn prefers_the_latest_trade_and_falls_back_to_the_daily_bar() {
        let body = r#"{
            "AAPL":{"latestTrade":{"p":190.5,"t":"2024-01-16T15:00:00Z"},"dailyBar":{"c":190,"v":1000,"t":"2024-01-16T05:00:00Z"},"prevDailyBar":{"c":188,"t":"2024-01-12T05:00:00Z"}},
            "TSLA":{"dailyBar":{"c":200,"v":5}},
            "ZERO":{"latestTrade":{"p":0}}
        }"#;
        let quotes = parse(
            body,
            &[
                QuoteRequest::plain(degenview_market_core::DataSource::Alpaca, "aapl"),
                QuoteRequest::plain(degenview_market_core::DataSource::Alpaca, "TSLA"),
                QuoteRequest::plain(degenview_market_core::DataSource::Alpaca, "ZERO"),
                QuoteRequest::plain(degenview_market_core::DataSource::Alpaca, "MISSING"),
            ],
        )
        .unwrap();
        assert_eq!(quotes.len(), 2);
        let aapl = &quotes["AAPL"];
        assert_eq!((aapl.price, aapl.previous_day_price), (190.5, Some(188.0)));
        assert_eq!(aapl.volume_kind, Some(VolumeKind::Shares));
        assert_eq!(aapl.timestamp_ms, Some(1_705_417_200_000));
        assert_eq!(quotes["TSLA"].price, 200.0);
        assert_eq!(quotes["TSLA"].previous_day_price, None);
    }

    /// The daily bars of Friday 27 and Wednesday 25 November 2026 (Thursday is a holiday), as
    /// New York midnight, which Alpaca writes in UTC; RFC 3339 allows the offset form too.
    const UTC_DAYS: [&str; 2] = ["2026-11-27T05:00:00Z", "2026-11-25T05:00:00Z"];
    const OFFSET_DAYS: [&str; 2] = ["2026-11-27T00:00:00-05:00", "2026-11-25T00:00:00-05:00"];

    /// The day-change reference of one symbol with those daily bars and a trade at `at`.
    fn reference(at: &str, [daily, previous]: [&str; 2]) -> Option<f64> {
        let body = format!(
            r#"{{"AAPL":{{"latestTrade":{{"p":358,"t":"{at}"}},
                "dailyBar":{{"c":358.68,"t":"{daily}"}},
                "prevDailyBar":{{"c":355.58,"t":"{previous}"}}}}}}"#
        );
        let request = QuoteRequest::plain(degenview_market_core::DataSource::Alpaca, "AAPL");
        parse(&body, &[request]).unwrap()["AAPL"].previous_day_price
    }

    #[test]
    fn before_the_open_the_change_is_from_the_daily_bar() {
        // Monday 08:09 New York: the daily bar is still Friday's.
        for days in [UTC_DAYS, OFFSET_DAYS] {
            assert_eq!(
                reference("2026-11-30T13:09:44.123456789Z", days),
                Some(358.68)
            );
        }
    }

    #[test]
    fn in_and_after_the_daily_bars_session_the_change_is_from_the_one_before() {
        // Friday in the session, and Friday 19:59 New York, which is Saturday in UTC.
        for days in [UTC_DAYS, OFFSET_DAYS] {
            for at in [
                "2026-11-27T17:00:00Z",
                "2026-11-27T12:00:00-05:00",
                "2026-11-28T00:59:00Z",
                "2026-11-27T19:59:00-05:00",
            ] {
                assert_eq!(reference(at, days), Some(355.58), "{at} {days:?}");
            }
        }
    }

    #[test]
    fn a_symbol_with_no_trade_is_priced_and_compared_by_its_daily_bars() {
        let body = r#"{"AAPL":{"dailyBar":{"c":358.68,"t":"2026-11-27T05:00:00Z"},
            "prevDailyBar":{"c":355.58,"t":"2026-11-25T05:00:00Z"}}}"#;
        let request = QuoteRequest::plain(degenview_market_core::DataSource::Alpaca, "AAPL");
        let quotes = parse(body, &[request]).unwrap();
        assert_eq!(quotes["AAPL"].price, 358.68);
        assert_eq!(quotes["AAPL"].previous_day_price, Some(355.58));
        assert_eq!(quotes["AAPL"].timestamp_ms, None);
    }

    const SNAPSHOTS: &str = r#"{"AAPL":{"latestTrade":{"p":190.5,"t":"2024-01-15T15:00:00Z"},"dailyBar":{"c":190,"v":1000},"prevDailyBar":{"c":188}}}"#;

    fn fetch(rig: &Rig) -> Result<Outcome, ProviderError> {
        Alpaca::new(&rig.context())
            .fetch_quotes(
                Market::Spot,
                &[
                    QuoteRequest::plain(degenview_market_core::DataSource::Alpaca, "aapl"),
                    QuoteRequest::plain(degenview_market_core::DataSource::Alpaca, "TSLA"),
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
