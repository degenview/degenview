//! Robinhood's prices for a watchlist. `quotes/?symbols=BTCUSD,ETHUSD` answers
//! `{"results":[{"symbol","mark_price","updated_at",…} | null]}`, `null` for a market it does not
//! know. `mark_price` is the middle of its bid and ask, which hold its spread.
//!
//! The open, high and low beside it are those of the day in New York, so the 24 hour change is
//! measured against `previous_close_price` of a one-day window, which the same batch form of
//! `historicals` answers for many markets. It moves once an hour and is read every five minutes.

use super::{BASE_URL, Robinhood, STATUSES, code};
use crate::error::ProviderError;
use crate::ports::http::{Request, Retry};
use crate::venue::quotes::{Fetched, QuoteRequest, QuoteSource};
use crate::venue::ticker::{json, number};
use degenview_market_core::DataSource;
use degenview_market_core::calendar::parse_iso8601;
use degenview_market_core::exchange::Market;
use degenview_market_core::lock::lock;
use degenview_market_core::market::quote::SourceQuote;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Mutex;

/// How long a price a day ago is used before it is read again.
const DAY_AGO_TTL_MS: i64 = 5 * 60_000;

/// Each market's price a day ago, by Robinhood's name of it, with when it was read.
#[derive(Default)]
pub(super) struct DayAgo(Mutex<HashMap<String, (i64, f64)>>);

impl DayAgo {
    fn get(&self, code: &str) -> Option<f64> {
        lock(&self.0).get(code).map(|(_, price)| *price)
    }

    fn stale(&self, codes: &[String], now_ms: i64) -> Vec<String> {
        let kept = lock(&self.0);
        codes
            .iter()
            .filter(|code| {
                kept.get(*code)
                    .is_none_or(|(at, _)| now_ms - at >= DAY_AGO_TTL_MS)
            })
            .cloned()
            .collect()
    }

    fn keep(&self, prices: HashMap<String, f64>, now_ms: i64) {
        lock(&self.0).extend(
            prices
                .into_iter()
                .map(|(code, price)| (code, (now_ms, price))),
        );
    }
}

impl QuoteSource for Robinhood {
    fn batch_size(&self, _: Market) -> usize {
        50
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        // A name that is no market's is left out, so it cannot spoil the others' request.
        let asked: Vec<(&str, String)> = requests
            .iter()
            .filter_map(|request| {
                let id = request.symbol.as_str();
                Some((id, code(id).ok()?))
            })
            .collect();
        if asked.is_empty() {
            return Ok(Fetched::default());
        }
        let codes: Vec<String> = asked.iter().map(|(_, code)| code.clone()).collect();
        let prices = self.results(&format!("{BASE_URL}/quotes/?symbols={}", codes.join(",")))?;
        self.refresh_day_ago(&codes);
        Ok(Fetched::from_quotes(
            asked
                .iter()
                .filter_map(|(id, code)| {
                    let row = prices.get(code.as_str())?;
                    let price = number(row.get("mark_price")).filter(|price| *price > 0.0)?;
                    Some((
                        (*id).to_owned(),
                        SourceQuote {
                            price,
                            previous_day_price: self.day_ago.get(code),
                            timestamp_ms: row
                                .get("updated_at")
                                .and_then(Value::as_str)
                                .and_then(parse_iso8601),
                            ..SourceQuote::default()
                        },
                    ))
                })
                .collect(),
        ))
    }
}

impl Robinhood {
    /// The rows of a batched answer by the market each names; the caller owns backoff.
    fn results(&self, url: &str) -> Result<HashMap<String, Value>, ProviderError> {
        let request = Request::get(url).statuses(STATUSES).retry(Retry::Never);
        let body = self.http.fetch(DataSource::Robinhood, &request)?;
        let mut answer = json(DataSource::Robinhood, &body)?;
        let rows = answer
            .get_mut("results")
            .and_then(Value::as_array_mut)
            .ok_or_else(|| {
                ProviderError::malformed(DataSource::Robinhood, "expected a result list")
            })?;
        Ok(std::mem::take(rows)
            .into_iter()
            .filter_map(|row| Some((row.get("symbol")?.as_str()?.to_owned(), row)))
            .collect())
    }

    /// Reads the day-old prices that are due. Without them a price has no change to show, which is
    /// no reason to show no price: a failure is left for the next round.
    fn refresh_day_ago(&self, codes: &[String]) {
        let now = self.clock.now_ms();
        let due = self.day_ago.stale(codes, now);
        if due.is_empty() {
            return;
        }
        let url = format!(
            "{BASE_URL}/historicals/?symbols={}&interval=hour&span=day&bounds=24_7",
            due.join(",")
        );
        if let Ok(rows) = self.results(&url) {
            self.day_ago.keep(
                rows.into_iter()
                    .filter_map(|(code, row)| {
                        let price = number(row.get("previous_close_price"))?;
                        (price > 0.0).then_some((code, price))
                    })
                    .collect(),
                now,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorKind;
    use crate::ports::fakes::Rig;
    use std::time::Duration;

    const QUOTES: &str = r#"{"results":[
        {"symbol":"BTCUSD","mark_price":"65100.5","open_price":"64000","updated_at":"2026-12-18T21:00:33.347Z"},
        null,
        {"symbol":"ETHUSD","mark_price":"0"}
    ]}"#;
    const DAY: &str = r#"{"results":[{"symbol":"BTCUSD","previous_close_price":"65000"},null]}"#;

    fn requests(ids: &[&str]) -> Vec<QuoteRequest> {
        ids.iter()
            .map(|id| QuoteRequest::plain(DataSource::Robinhood, id))
            .collect()
    }

    #[test]
    fn a_price_comes_with_the_one_a_day_ago_which_is_read_every_five_minutes() {
        let rig = Rig::new();
        let venue = Robinhood::new(&rig.context());
        let asked = requests(&["BTC-USD", "NOPE-USD", "ETH-USD"]);
        for _ in 0..2 {
            rig.http.on("/quotes/", QUOTES);
        }
        rig.http.on("/historicals/", DAY);
        let first = venue.fetch_quotes(Market::Spot, &asked).expect("quotes");
        let quote = &first.outcome.quotes["BTC-USD"];
        assert_eq!(
            (quote.price, quote.previous_day_price),
            (65_100.5, Some(65_000.0))
        );
        assert!(quote.timestamp_ms.is_some());
        assert_eq!(first.outcome.quotes.len(), 1, "no price, no quote");
        assert_eq!(
            rig.http.urls(),
            [
                format!("{BASE_URL}/quotes/?symbols=BTCUSD,NOPEUSD,ETHUSD"),
                format!(
                    "{BASE_URL}/historicals/?symbols=BTCUSD,NOPEUSD,ETHUSD&interval=hour&span=day&bounds=24_7"
                ),
            ]
        );
        // Within the five minutes the day-old price is not asked again where it is known.
        rig.clock.advance(Duration::from_secs(60));
        let again = venue
            .fetch_quotes(Market::Spot, &requests(&["BTC-USD"]))
            .expect("quotes");
        assert_eq!(
            again.outcome.quotes["BTC-USD"].previous_day_price,
            Some(65_000.0)
        );
        assert_eq!(rig.http.urls().len(), 3);
    }

    #[test]
    fn a_price_shows_without_a_change_when_the_day_cannot_be_read() {
        let rig = Rig::new();
        rig.http.on("/quotes/", QUOTES);
        let round = Robinhood::new(&rig.context())
            .fetch_quotes(Market::Spot, &requests(&["BTC-USD"]))
            .expect("quotes");
        assert_eq!(round.outcome.quotes["BTC-USD"].previous_day_price, None);
    }

    #[test]
    fn an_odd_answer_is_an_error() {
        let rig = Rig::new();
        rig.http.on("/quotes/", "{}");
        let error = Robinhood::new(&rig.context())
            .fetch_quotes(Market::Spot, &requests(&["BTC-USD"]))
            .unwrap_err();
        assert!(matches!(error.kind, ErrorKind::Malformed(_)));
    }
}
