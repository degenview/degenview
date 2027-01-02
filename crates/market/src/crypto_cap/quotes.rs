//! The prices of the indices for a watchlist: the newest reading and the one a day before it, from
//! the same kept windows a chart is drawn from. The newest price is the listing's, so a round
//! costs at most the window still filling and the listing; the coin histories an index is also
//! made of are read behind it, for the reference.

use super::interval::Interval;
use super::{CryptoCap, index_of};
use crate::error::ProviderError;
use crate::venue::quotes::{Background, Fetched, Outcome, QuoteRequest, QuoteSource};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::crypto_cap::{Composition, CryptoCap as Index, Needs, Reading};
use degenview_market_core::market::quote::SourceQuote;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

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
            && let Ok((mut outcome, _)) = self.kept_only().prices(requests)
            && outcome.quotes.len() == requests.len()
        {
            outcome.provisional = true;
            return Ok(outcome.into());
        }
        let (outcome, behind) = self.prices(requests)?;
        Ok(Fetched {
            outcome,
            background: behind,
        })
    }
}

/// The claim on reading coin histories behind a round, given back when the job is dropped, run or
/// not, so rounds do not stack requests.
struct Claim(Arc<AtomicBool>);

impl Drop for Claim {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// What a round has of an index's parts: the readings, and how far every coin in them has been
/// heard from.
type Held = Result<(Vec<Reading>, i64), ProviderError>;

impl CryptoCap {
    /// One round: the prices of `requests`, and the coin histories to read behind it.
    fn prices(
        &self,
        requests: &[QuoteRequest],
    ) -> Result<(Outcome, Option<Background>), ProviderError> {
        let now = self.clock.now_ms();
        let from = now - LOOKBACK_MS;
        let readings = self.market(Interval::Minutes5, (from, now), now)?;
        let composition = self.composition()?;
        let listed = composition.reading();
        let mut outcome = Outcome {
            complete: true,
            ..Outcome::default()
        };
        // A coin's history is read once a round, and only when an index of it is asked for.
        let mut completed: Vec<(Needs, Held)> = Vec::new();
        let mut behind: Vec<Needs> = Vec::new();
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
                // Where the listing prices the index, its histories give the reference only,
                // and what is kept of them will do: the price is not held up by them.
                let held = if needs.coins.is_some() && index.value(&listed).is_some() {
                    behind.push(needs);
                    self.kept_only()
                        .completed(needs, &composition, (from, now), now, readings.clone())
                        .or_else(|_| Ok((Vec::new(), i64::MAX)))
                } else {
                    self.completed(needs, &composition, (from, now), now, readings.clone())
                };
                completed.push((needs, held));
                &completed[completed.len() - 1].1
            };
            match held {
                Ok((held, heard)) => {
                    // A coin's points are an hour apart, so a reading holds one up to an hour
                    // old. One that holds an older figure is not the price of its time.
                    let until = heard.saturating_add(Interval::Hour1.spacing_ms());
                    let held = &held[..held.partition_point(|r| r.time_ms <= until)];
                    let mut counted = self.counted(&composition, held)?;
                    // The listing's own figures price an index of coins even where the history
                    // has a newer reading that cannot.
                    let at = counted.partition_point(|r| r.time_ms < composition.time_ms);
                    if needs.coins.is_some()
                        && counted
                            .get(at)
                            .is_none_or(|r| r.time_ms != composition.time_ms)
                    {
                        counted.insert(at, listed);
                    }
                    if let Some(found) = quote(&counted, index) {
                        outcome.quotes.insert(id, found);
                    }
                }
                Err(error) => outcome.failed.push((vec![id], error.clone())),
            }
        }
        let background = self.behind(behind, composition, from, readings);
        Ok((outcome, background))
    }

    /// The job that reads what `needs` of the coins, unless one is at it or nothing may be asked.
    fn behind(
        &self,
        needs: Vec<Needs>,
        composition: Composition,
        from_ms: i64,
        readings: Vec<Reading>,
    ) -> Option<Background> {
        if needs.is_empty()
            || self.site.is_closed()
            || self.refreshing.swap(true, Ordering::Acquire)
        {
            return None;
        }
        let claim = Claim(Arc::clone(&self.refreshing));
        let venue = self.clone();
        Some(Background::new(move || {
            let _claim = claim;
            let now = venue.clock.now_ms();
            for needs in needs {
                // What it reads is kept for the next round; a failure leaves what was.
                let _ = venue.completed(needs, &composition, (from_ms, now), now, readings.clone());
            }
        }))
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
    // A day before the price, not whatever older figure there is.
    let reference = priced
        .find(|(at, _)| *at <= time_ms - DAY_MS)
        .filter(|(at, _)| *at >= time_ms - LOOKBACK_MS);
    Some(SourceQuote {
        price,
        previous_day_price: reference.map(|(_, value)| value),
        timestamp_ms: Some(time_ms),
        ..SourceQuote::default()
    })
}
