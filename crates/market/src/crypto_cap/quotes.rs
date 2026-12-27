//! The prices of the indices for a watchlist: the newest reading and the one a day before it, from
//! the same kept windows a chart is drawn from, so a round costs at most the window still filling.

use super::interval::Interval;
use super::{CryptoCap, index_of, rest, windows};
use crate::error::ProviderError;
use crate::venue::quotes::{Fetched, Outcome, QuoteRequest, QuoteSource};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::crypto_cap::{CryptoCap as Index, Needs, Reading};
use degenview_market_core::market::quote::SourceQuote;
use std::sync::atomic::Ordering;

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
        // The first round after a start shows what is kept at once, where that prices every
        // market: asking again for a window of every coin takes several seconds.
        if !self.priced.swap(true, Ordering::Relaxed)
            && let Ok(mut outcome) = self.kept_only().prices(requests)
            && outcome.quotes.len() == requests.len()
        {
            outcome.provisional = true;
            return Ok(outcome.into());
        }
        Ok(self.prices(requests)?.into())
    }
}

impl CryptoCap {
    /// One round: the prices of `requests`, asking the website for what is not current.
    fn prices(&self, requests: &[QuoteRequest]) -> Result<Outcome, ProviderError> {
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
                let held = self.completed(needs, &composition, from, now, readings.clone());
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
        Ok(outcome)
    }
}

/// The figure of the newest reading that has one for `index`, with the one a day before it as the
/// reference. A kept listing may lack what an index is made of while the history has it.
fn quote(readings: &[Reading], index: &Index) -> Option<SourceQuote> {
    let mut priced = readings
        .iter()
        .rev()
        .filter_map(|reading| Some((reading.time_ms, index.value(reading)?)));
    let (time_ms, price) = priced.next()?;
    let reference = priced.find(|(at, _)| *at <= time_ms - DAY_MS);
    Some(SourceQuote {
        price,
        previous_day_price: reference.map(|(_, value)| value),
        timestamp_ms: Some(time_ms),
        ..SourceQuote::default()
    })
}
