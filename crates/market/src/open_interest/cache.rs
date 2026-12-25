//! The samples already read. A sample never changes once published, so only what is missing is
//! asked for: the candles and the watchlist price of one series share it, and a poll every few
//! seconds costs a request only when a new sample is due.

use super::Sample;
use crate::error::ProviderError;
use degenview_market_core::Timeframe;
use degenview_market_core::lock::lock;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// The least time between two requests for a sample that is due: a venue publishes one some
/// minutes after its time.
const ASK_AGAIN_MS: i64 = 30_000;
/// The least time between two requests for the current reading of one contract.
const READ_AGAIN_MS: i64 = 10_000;

/// One series at one spacing: every sample the venue has from `from_ms` to `upto_ms`.
#[derive(Default)]
struct Held {
    from_ms: i64,
    upto_ms: i64,
    asked_ms: i64,
    samples: Vec<Sample>,
}

type Series = Arc<Mutex<Option<Held>>>;

#[derive(Default)]
pub(crate) struct SampleCache {
    series: Mutex<HashMap<(String, i64), Series>>,
    /// The span of each series already handed to the archive.
    kept: Mutex<HashMap<String, (i64, i64)>>,
    /// The newest current reading of each contract, and when it was asked for.
    readings: Mutex<HashMap<String, (i64, Sample)>>,
}

impl SampleCache {
    /// Those of `samples` (ascending) outside what was handed out before of `symbol`, which
    /// they now belong to.
    pub fn unkept(&self, symbol: &str, samples: &[Sample]) -> Vec<Sample> {
        let (Some(first), Some(last)) = (samples.first(), samples.last()) else {
            return Vec::new();
        };
        let mut kept = lock(&self.kept);
        let span = kept.get(symbol).copied();
        let new = samples
            .iter()
            .filter(|sample| {
                span.is_none_or(|(from, to)| sample.time_ms < from || sample.time_ms > to)
            })
            .copied()
            .collect();
        let (from, to) = span.unwrap_or((first.time_ms, last.time_ms));
        kept.insert(
            symbol.to_owned(),
            (from.min(first.time_ms), to.max(last.time_ms)),
        );
        new
    }

    /// The current reading of `perpetual`, asking `fetch` once the held one is old, and whether
    /// it was just asked. `None` where the venue gives none: the history still draws.
    pub fn reading(
        &self,
        perpetual: &str,
        now_ms: i64,
        fetch: impl FnOnce() -> Result<Sample, ProviderError>,
    ) -> Option<(Sample, bool)> {
        let held = lock(&self.readings).get(perpetual).copied();
        if let Some((asked_ms, sample)) = held
            && now_ms - asked_ms < READ_AGAIN_MS
        {
            return Some((sample, false));
        }
        let sample = fetch().ok()?;
        lock(&self.readings).insert(perpetual.to_owned(), (now_ms, sample));
        Some((sample, true))
    }

    /// The samples from `from_ms` to `to_ms`, asking `fetch` for what is not held. One series is
    /// asked by one caller at a time, so that two never read the same span.
    pub fn read(
        &self,
        perpetual: &str,
        period: Timeframe,
        (from_ms, to_ms): (i64, i64),
        now_ms: i64,
        fetch: impl Fn(i64, i64) -> Result<Vec<Sample>, ProviderError>,
    ) -> Result<Vec<Sample>, ProviderError> {
        let step = period.nominal_ms();
        let series = lock(&self.series)
            .entry((perpetual.to_owned(), step))
            .or_default()
            .clone();
        let mut slot = lock(&series);
        match slot.as_mut() {
            None => {
                *slot = Some(Held {
                    from_ms,
                    upto_ms: to_ms,
                    asked_ms: now_ms,
                    samples: fetch(from_ms, to_ms)?,
                });
            }
            Some(held) => {
                if from_ms < held.from_ms {
                    let mut older = fetch(from_ms, held.from_ms - 1)?;
                    older.append(&mut held.samples);
                    held.samples = older;
                    held.from_ms = from_ms;
                }
                let next = held
                    .samples
                    .last()
                    .map_or(held.from_ms, |last| last.time_ms + 1);
                let due = held
                    .samples
                    .last()
                    .is_none_or(|last| to_ms >= last.time_ms + step);
                // Only a request that already reached the present is waiting for a new sample;
                // after one for an older span, the newest are simply not read yet.
                let waiting =
                    held.upto_ms > held.asked_ms - step && now_ms - held.asked_ms < ASK_AGAIN_MS;
                if to_ms > held.upto_ms && due && !waiting {
                    held.samples.extend(fetch(next, to_ms)?);
                    held.upto_ms = to_ms;
                    held.asked_ms = now_ms;
                }
            }
        }
        Ok(slot
            .iter()
            .flat_map(|held| &held.samples)
            .filter(|sample| (from_ms..=to_ms).contains(&sample.time_ms))
            .copied()
            .collect())
    }
}
