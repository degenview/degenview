//! The prices of the indices for a watchlist: the newest reading and the one a day before it, from
//! the same kept windows a chart is drawn from, so a round costs at most the window still filling.

use super::interval::Interval;
use super::{CryptoCap, index_of, rest, windows};
use crate::error::ProviderError;
use crate::venue::quotes::{Fetched, Outcome, QuoteRequest, QuoteSource};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::crypto_cap::{CryptoCap as Index, Needs, Reading};
use degenview_market_core::market::quote::SourceQuote;

const DAY_MS: i64 = 86_400_000;

/// How far back the readings are read: a day, and a couple of hours for the newest reading to be
/// late by and still have one a day before it.
const LOOKBACK_MS: i64 = DAY_MS + 2 * 3_600_000;

impl QuoteSource for CryptoCap {
    /// Every index is read from the same readings, so one round prices them all.
    fn batch_size(&self, _: Market) -> usize {
        usize::MAX
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        let now = self.clock.now_ms();
        let from = now - LOOKBACK_MS;
        let readings = windows::readings(
            &*self.cache,
            Interval::Minutes5,
            &Interval::Minutes5.windows(from, now),
            now,
            |interval, window| rest::fetch_window(&*self.http, interval, window),
        )?;
        let composition = self.composition()?;
        let mut outcome = Outcome {
            complete: true,
            ..Outcome::default()
        };
        // A coin's history is asked for once a round, and only when an index of it is.
        let mut completed: Vec<(Needs, Result<Vec<Reading>, ProviderError>)> = Vec::new();
        for request in requests {
            let id = request.symbol.as_str().to_owned();
            let Ok(index) = index_of(&request.symbol) else {
                outcome.rejected.insert(id);
                continue;
            };
            let needs = index.needs();
            let held = if let Some((_, held)) = completed.iter().find(|(had, _)| *had == needs) {
                held
            } else {
                let held = self.completed(index, &composition, from, now, readings.clone());
                completed.push((needs, held));
                &completed[completed.len() - 1].1
            };
            match held {
                Ok(held) => {
                    if let Some(found) = quote(&self.counted(&composition, held)?, index) {
                        outcome.quotes.insert(id, found);
                    }
                }
                Err(error) => outcome.failed.push((vec![id], error.clone())),
            }
        }
        Ok(outcome.into())
    }
}

/// The newest reading's figure, with the one a day before it as the reference.
fn quote(readings: &[Reading], index: &Index) -> Option<SourceQuote> {
    let newest = readings.last()?;
    let reference = readings
        .iter()
        .rev()
        .find(|reading| reading.time_ms <= newest.time_ms - DAY_MS);
    Some(SourceQuote {
        price: index.value(newest)?,
        previous_day_price: reference.and_then(|reading| index.value(reading)),
        timestamp_ms: Some(newest.time_ms),
        ..SourceQuote::default()
    })
}
