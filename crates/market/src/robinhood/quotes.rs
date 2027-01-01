//! Robinhood's prices for a watchlist. `quotes/?symbols=BTCUSD,ETHUSD` answers
//! `{"results":[{"symbol","mark_price","updated_at",…} | null]}`, `null` for a market it does not
//! know. `mark_price` is the middle of its bid and ask, which hold its spread.
//!
//! The open, high and low beside it are those of the day in New York, so the 24 hour change is
//! measured against the first hour of a one-day window, which the same batch form of
//! `historicals` answers for many markets. It moves once an hour and is read every five minutes.
//! The window's `previous_close_price` is not used: it is the close of the New York day before
//! the window, 24 to 48 hours back (measured 2026-12-19).

use super::{BASE_URL, Robinhood, STATUSES, code};
use crate::error::ProviderError;
use crate::ports::http::{Request, Retry};
use crate::url::encode_component;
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
/// How soon a read that failed is tried again.
const DAY_AGO_RETRY_MS: i64 = 60_000;
/// The oldest reading still called a day ago, when newer ones cannot be had.
const DAY_AGO_MAX_AGE_MS: i64 = 60 * 60_000;

#[derive(Clone, Copy, Default)]
struct Reading {
    /// Not asked again before this.
    due_ms: i64,
    /// The price a day ago and when it was read; none for a market that states none.
    price: Option<(i64, f64)>,
}

/// Each market's price a day ago, by Robinhood's name of it.
#[derive(Default)]
pub(super) struct DayAgo(Mutex<HashMap<String, Reading>>);

impl DayAgo {
    fn get(&self, code: &str, now_ms: i64) -> Option<f64> {
        lock(&self.0)
            .get(code)?
            .price
            .filter(|(read_ms, _)| now_ms - read_ms < DAY_AGO_MAX_AGE_MS)
            .map(|(_, price)| price)
    }

    fn due(&self, codes: &[String], now_ms: i64) -> Vec<String> {
        let kept = lock(&self.0);
        codes
            .iter()
            .filter(|code| kept.get(*code).is_none_or(|kept| now_ms >= kept.due_ms))
            .cloned()
            .collect()
    }

    /// What an answer about `asked` said: a market it gave no price has none until asked again.
    fn answered(&self, asked: &[String], prices: &HashMap<String, f64>, now_ms: i64) {
        let mut kept = lock(&self.0);
        for code in asked {
            let price = prices.get(code).map(|price| (now_ms, *price));
            let due_ms = now_ms + DAY_AGO_TTL_MS;
            kept.insert(code.clone(), Reading { due_ms, price });
        }
    }

    /// `asked` could not be read: what is known stands, and they are tried again soon.
    fn failed(&self, asked: &[String], now_ms: i64) {
        let mut kept = lock(&self.0);
        for code in asked {
            kept.entry(code.clone()).or_default().due_ms = now_ms + DAY_AGO_RETRY_MS;
        }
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
        let codes: Vec<String> = asked
            .iter()
            .map(|(_, code)| encode_component(code))
            .collect();
        let prices = self.results(&format!("{BASE_URL}/quotes/?symbols={}", codes.join(",")))?;
        self.refresh_day_ago(&codes);
        let now = self.clock.now_ms();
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
                            previous_day_price: self.day_ago.get(code, now),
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
        let due = self.day_ago.due(codes, now);
        if due.is_empty() {
            return;
        }
        let url = format!(
            "{BASE_URL}/historicals/?symbols={}&interval=hour&span=day&bounds=24_7",
            due.join(",")
        );
        match self.results(&url) {
            Ok(rows) => {
                let prices = rows
                    .into_iter()
                    .filter_map(|(code, row)| day_ago_price(&row).map(|price| (code, price)))
                    .collect();
                self.day_ago.answered(&due, &prices, now);
            }
            Err(_) => self.day_ago.failed(&due, now),
        }
    }
}

/// The open of the oldest hour of a one-day window: the price a day ago. Filler rows are passed
/// over, so a market listed within the day is measured from its first hour.
fn day_ago_price(row: &Value) -> Option<f64> {
    row.get("data_points")?
        .as_array()?
        .iter()
        .filter(|point| point.get("interpolated").and_then(Value::as_bool) != Some(true))
        .find_map(|point| number(point.get("open_price")).filter(|price| *price > 0.0))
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
    // As answered: the previous close is older than the window, and filler rows may lead it.
    const DAY: &str = r#"{"results":[{"symbol":"BTCUSD","previous_close_price":"60000",
        "data_points":[
            {"begins_at":"2026-12-17T21:00:00Z","open_price":"61000","interpolated":true},
            {"begins_at":"2026-12-17T22:00:00Z","open_price":"65000","interpolated":false},
            {"begins_at":"2026-12-17T23:00:00Z","open_price":"65050","interpolated":false}
        ]},null]}"#;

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
        // Within the five minutes nothing is asked again, the markets that had none included.
        rig.clock.advance(Duration::from_secs(60));
        let again = venue.fetch_quotes(Market::Spot, &asked).expect("quotes");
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
    fn a_day_old_price_that_cannot_be_read_again_is_dropped_after_an_hour() {
        let rig = Rig::new();
        let venue = Robinhood::new(&rig.context());
        for _ in 0..3 {
            rig.http.on("/quotes/", QUOTES);
        }
        rig.http.on("/historicals/", DAY);
        let asked = requests(&["BTC-USD"]);
        let day_ago = |after: u64| {
            rig.clock.advance(Duration::from_secs(after));
            venue
                .fetch_quotes(Market::Spot, &asked)
                .expect("quotes")
                .outcome
                .quotes["BTC-USD"]
                .previous_day_price
        };
        assert_eq!(day_ago(0), Some(65_000.0));
        // The later reads are not answered.
        assert_eq!(day_ago(10 * 60), Some(65_000.0));
        assert_eq!(day_ago(60 * 60), None);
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
