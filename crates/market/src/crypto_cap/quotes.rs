//! The prices of the indices for a watchlist: the newest reading and the one a day before it, from
//! the same kept windows a chart is drawn from, so a round costs at most the window still filling.

use super::interval::Interval;
use super::{CryptoCap, index_of, rest, windows};
use crate::error::ProviderError;
use crate::venue::quotes::{Fetched, Outcome, QuoteRequest, QuoteSource};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::crypto_cap::CryptoCap as Index;
use degenview_market_core::market::crypto_cap::Reading;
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
        // Tether's history is asked for once, and only when a dominance of it is.
        let mut tethered = None;
        for request in requests {
            let id = request.symbol.as_str().to_owned();
            let Ok(index) = index_of(&request.symbol) else {
                outcome.rejected.insert(id);
                continue;
            };
            let found = if index.needs_tether() {
                let held = tethered
                    .get_or_insert_with(|| self.with_tether_of(index, from, now, readings.clone()));
                match held {
                    Ok(held) => self
                        .counted(&composition, held)
                        .map(|counted| quote(&counted, index))?,
                    Err(error) => {
                        outcome.failed.push((vec![id], error.clone()));
                        continue;
                    }
                }
            } else {
                quote(&self.counted(&composition, &readings)?, index)
            };
            if let Some(found) = found {
                outcome.quotes.insert(id, found);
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
