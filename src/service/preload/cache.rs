//! The candles last seen of a market at a timeframe, held in memory for a short while, so a chart
//! that opens on it has something to draw until its own request answers.

use degenview_market_core::lock::lock;
use degenview_market_core::{InstrumentId, Kline, Timeframe};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// The oldest a series may be and still be drawn.
pub(super) const MAX_AGE_MS: i64 = 5 * 60_000;
/// Series held at once; the one seen longest ago makes room.
pub(super) const CAPACITY: usize = 64;

/// A market, however it is spelled, at one timeframe.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SeriesKey {
    market: String,
    timeframe: Timeframe,
}

impl SeriesKey {
    pub fn new(instrument: &InstrumentId, timeframe: Timeframe) -> Self {
        Self {
            market: instrument.key(),
            timeframe,
        }
    }
}

struct Entry {
    candles: Vec<Kline>,
    /// Wall-clock time the candles came from the provider: it runs on while the computer sleeps.
    seen_ms: i64,
}

impl Entry {
    fn is_younger_than(&self, age_ms: i64, now_ms: i64) -> bool {
        (0..age_ms).contains(&(now_ms - self.seen_ms))
    }
}

/// Clones share one cache.
#[derive(Clone, Default)]
pub struct SeriesCache {
    entries: Arc<Mutex<HashMap<SeriesKey, Entry>>>,
}

impl SeriesCache {
    /// Holds the newest [`CANDLE_LIMIT`](crate::service::CANDLE_LIMIT) of `candles`, seen at
    /// `seen_ms`, unless what is held was seen later.
    pub fn put(&self, key: SeriesKey, mut candles: Vec<Kline>, seen_ms: i64) {
        let limit = crate::service::CANDLE_LIMIT as usize;
        candles.drain(..candles.len().saturating_sub(limit));
        if candles.is_empty() {
            return;
        }
        let mut entries = lock(&self.entries);
        if entries.get(&key).is_some_and(|held| held.seen_ms > seen_ms) {
            return;
        }
        entries.insert(key, Entry { candles, seen_ms });
        while entries.len() > CAPACITY {
            let Some(oldest) = entries
                .iter()
                .min_by_key(|(_, entry)| entry.seen_ms)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            entries.remove(&oldest);
        }
    }

    /// The candles of `key`, if seen recently enough to draw at `now_ms`.
    pub fn get(&self, key: &SeriesKey, now_ms: i64) -> Option<Vec<Kline>> {
        lock(&self.entries)
            .get(key)
            .filter(|entry| entry.is_younger_than(MAX_AGE_MS, now_ms))
            .map(|entry| entry.candles.clone())
    }

    /// Whether `key` was seen less than `age_ms` before `now_ms`.
    pub(super) fn seen_within(&self, key: &SeriesKey, age_ms: i64, now_ms: i64) -> bool {
        lock(&self.entries)
            .get(key)
            .is_some_and(|entry| entry.is_younger_than(age_ms, now_ms))
    }
}
