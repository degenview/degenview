//! A prediction market's price for a watchlist: the last point of its hourly line, compared with
//! the price a day before. A market is a line and has no ticker, so each is a request of its own.

use crate::model::watchlist::quote::SourceQuote;
use crate::model::{DataSource, Kline, Timeframe, VenueSymbol};
use crate::service::market::candles::normalize;
use crate::service::market::venue::candles::{CandleRequest, CandleSource};
use crate::service::market::venue::quotes::{Outcome, QuoteRequest};
use crate::service::market::venue::ticker::{CONSECUTIVE_FAILURES, symbols_of};

/// How many prediction markets one round prices.
pub(in crate::service) const BATCH: usize = 100;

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

/// Last price of a prediction market's hourly series, and its price a day earlier as the
/// comparison.
pub(in crate::service) fn quotes(
    candles: &dyn CandleSource,
    source: DataSource,
    requests: &[QuoteRequest],
) -> Outcome {
    let mut outcome = Outcome::default();
    let mut streak = 0;
    for (index, request) in requests.iter().enumerate() {
        // A line is held by no cache (`Caching::Never`), only tidied like every candle series.
        let series = match candles
            .fetch_candles(&CandleRequest::latest(
                &VenueSymbol::new(source, &request.symbol),
                Timeframe::HOUR_1,
                POINTS,
            ))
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
                request.symbol.clone(),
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
    use crate::model::DataSource;
    use crate::service::ProviderError;
    use crate::service::market::error::ErrorKind;
    use crate::service::market::venue::candles::{CandleRequest, CandleSource};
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

    /// Answers each symbol with its line, or the failure it is given, and notes what was asked.
    struct Lines {
        lines: Vec<(&'static str, Result<Vec<Kline>, ProviderError>)>,
        asked: Mutex<Vec<(String, Timeframe, usize)>>,
    }

    impl CandleSource for Lines {
        fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
            let symbol = request.symbol;
            self.asked.lock().unwrap().push((
                symbol.as_str().to_owned(),
                request.timeframe,
                request.span.count(),
            ));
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
            DataSource::Kalshi,
            &[QuoteRequest::plain("A"), QuoteRequest::plain("B")],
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
            .map(QuoteRequest::plain)
            .collect();
        let outcome = quotes(&candles, DataSource::Kalshi, &requests);
        assert!(outcome.quotes.contains_key("B"));
        assert!(!outcome.quotes.contains_key("F"), "the round stopped");
        let failed: Vec<&Vec<String>> = outcome.failed.iter().map(|(symbols, _)| symbols).collect();
        assert_eq!(
            failed,
            [&vec!["A"], &vec!["C"], &vec!["D"], &vec!["E", "F"]]
        );
    }
}
