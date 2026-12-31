//! A prediction market's price for a watchlist: the last point of its hourly line, compared with
//! the price a day before. A market is a line and has no ticker, so each is a request of its own.

use crate::candles::normalize;
use crate::venue::candles::NewestCandles;
use crate::venue::quotes::{Outcome, QuoteRequest};
use crate::venue::ticker::{CONSECUTIVE_FAILURES, symbols_of};
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{Kline, Timeframe};

/// How many prediction markets one round prices.
pub(crate) const BATCH: usize = 100;

/// The hourly points a prediction market's quote reads: a month of them, from which the price a
/// day before the last one is picked.
const POINTS: usize = 720;

/// The price a day before the last point of `series` (oldest first), or the oldest one when the
/// market has not been traded that long.
fn day_before(series: &[Kline]) -> Option<f64> {
    const DAY_MS: i64 = 86_400_000;
    let last = series.last()?;
    series
        .iter()
        .find(|point| point.open_time >= last.open_time - DAY_MS)
        .map(|point| point.close)
}

/// Overlay the executable YES ask on the final sample so the chart's endpoint,
/// current-price line, and headline match the provider's market page. The point's close moves to
/// `observed_ms`, when the ask was read: a line that ends without one keeps its sample's time.
/// That close dates the price and is no length of a bar; what spaces a chart's slots tells a line
/// by its oldest point (`degenview_market_core::market::line::is_points`), so only the newest is
/// ever restamped.
pub(crate) fn replace_last_price(
    mut candles: Vec<Kline>,
    price: f64,
    observed_ms: i64,
) -> Vec<Kline> {
    if price.is_finite()
        && (0.0..=1.0).contains(&price)
        && let Some(last) = candles.last_mut()
    {
        last.close_time = last.close_time.max(observed_ms);
        last.close = price;
        last.high = price;
        last.low = price;
    }
    candles
}

/// Last price of a prediction market's hourly series, and its price a day earlier as the
/// comparison.
pub(crate) fn quotes(candles: &dyn NewestCandles, requests: &[QuoteRequest]) -> Outcome {
    let mut outcome = Outcome::default();
    let mut streak = 0;
    for (index, request) in requests.iter().enumerate() {
        // A line is held by no cache (`Caching::Never`), only tidied like every candle series.
        let series = match candles
            .fetch_newest(&request.symbol, Timeframe::HOUR_1, POINTS)
            .map(normalize)
        {
            Ok(series) => {
                streak = 0;
                series
            }
            Err(error) => {
                streak += 1;
                let stop = streak >= CONSECUTIVE_FAILURES;
                let upto = if stop { requests.len() } else { index + 1 };
                outcome
                    .failed
                    .push((symbols_of(&requests[index..upto]), error));
                if stop {
                    break;
                }
                continue;
            }
        };
        if let (Some(before), Some(last)) = (day_before(&series), series.last()) {
            outcome.quotes.insert(
                request.symbol.as_str().to_owned(),
                SourceQuote {
                    price: last.close,
                    previous_day_price: Some(before),
                    ..SourceQuote::default()
                },
            );
        }
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::{ErrorKind, ProviderError};
    use degenview_market_core::{DataSource, VenueSymbol};
    use std::sync::Mutex;

    fn point(hours: i64, price: f64) -> Kline {
        Kline {
            open_time: hours * 3_600_000,
            close_time: hours * 3_600_000,
            open: price,
            high: price,
            low: price,
            close: price,
            volume: 0.0,
        }
    }

    #[test]
    fn a_prediction_quote_compares_with_the_price_a_day_earlier() {
        let month: Vec<Kline> = (0..=720).map(|hour| point(hour, hour as f64)).collect();
        assert_eq!(day_before(&month), Some(696.0));
        // A market younger than a day compares with its first price.
        assert_eq!(day_before(&[point(0, 0.4), point(5, 0.5)]), Some(0.4));
        assert_eq!(day_before(&[]), None);
    }

    #[test]
    fn the_ask_replaces_the_last_point_only_when_it_is_a_probability() {
        let line = || vec![point(0, 0.2), point(1, 0.3)];
        let observed = 3 * 3_600_000;
        let replaced = replace_last_price(line(), 0.55, observed);
        assert_eq!(
            (replaced[1].open_time, replaced[1].close_time),
            (3_600_000, observed)
        );
        assert_eq!(replaced[0], point(0, 0.2));
        assert_eq!(
            (replaced[1].close, replaced[1].high, replaced[1].low),
            (0.55, 0.55, 0.55)
        );
        assert_eq!(replaced[1].open, 0.3, "the open stays");
        for rejected in [1.2, -0.1, f64::NAN, f64::INFINITY] {
            assert_eq!(
                replace_last_price(line(), rejected, observed),
                line(),
                "{rejected}"
            );
        }
        assert!(replace_last_price(Vec::new(), 0.5, observed).is_empty());
    }

    /// Answers each symbol with its line, or the failure it is given, and notes what was asked.
    struct Lines {
        lines: Vec<(&'static str, Result<Vec<Kline>, ProviderError>)>,
        asked: Mutex<Vec<(String, Timeframe, usize)>>,
    }

    impl NewestCandles for Lines {
        fn fetch_newest(
            &self,
            symbol: &VenueSymbol,
            timeframe: Timeframe,
            count: usize,
        ) -> Result<Vec<Kline>, ProviderError> {
            self.asked
                .lock()
                .unwrap()
                .push((symbol.as_str().to_owned(), timeframe, count));
            self.lines
                .iter()
                .find(|(name, _)| *name == symbol.as_str())
                .map(|(_, line)| line.clone())
                .unwrap_or(Ok(Vec::new()))
        }
    }

    fn lines(lines: Vec<(&'static str, Result<Vec<Kline>, ProviderError>)>) -> Lines {
        Lines {
            lines,
            asked: Mutex::default(),
        }
    }

    fn failure() -> ProviderError {
        ProviderError::new(DataSource::Kalshi, ErrorKind::RateLimited)
    }

    #[test]
    fn a_quote_is_the_last_point_of_the_hourly_month_and_a_market_without_points_has_none() {
        let candles = lines(vec![
            (
                "A",
                Ok((0..=30)
                    .map(|hour| point(hour, hour as f64 / 100.0))
                    .collect()),
            ),
            ("B", Ok(Vec::new())),
        ]);
        let outcome = quotes(
            &candles,
            &[
                QuoteRequest::plain(DataSource::Kalshi, "A"),
                QuoteRequest::plain(DataSource::Kalshi, "B"),
            ],
        );
        assert_eq!(outcome.quotes.len(), 1);
        assert_eq!(outcome.quotes["A"].price, 0.30);
        assert_eq!(outcome.quotes["A"].previous_day_price, Some(0.06));
        assert!(outcome.failed.is_empty());
        assert_eq!(
            candles.asked.lock().unwrap()[0],
            ("A".to_owned(), Timeframe::HOUR_1, 720)
        );
    }

    #[test]
    fn a_failing_market_is_reported_alone_until_three_in_a_row_stop_the_round() {
        let candles = lines(vec![
            ("A", Err(failure())),
            ("B", Ok(vec![point(0, 0.1), point(1, 0.2)])),
            ("C", Err(failure())),
            ("D", Err(failure())),
            ("E", Err(failure())),
            ("F", Ok(vec![point(0, 0.1)])),
        ]);
        let requests: Vec<QuoteRequest> = ["A", "B", "C", "D", "E", "F"]
            .into_iter()
            .map(|symbol| QuoteRequest::plain(DataSource::Kalshi, symbol))
            .collect();
        let outcome = quotes(&candles, &requests);
        assert!(outcome.quotes.contains_key("B"));
        assert!(!outcome.quotes.contains_key("F"), "the round stopped");
        let failed: Vec<&Vec<String>> = outcome.failed.iter().map(|(symbols, _)| symbols).collect();
        assert_eq!(
            failed,
            [&vec!["A"], &vec!["C"], &vec!["D"], &vec!["E", "F"]]
        );
    }
}
