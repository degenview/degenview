//! The older candles a chart has already paged back through, kept in memory so that switching
//! timeframe and back (or reopening a replay start) does not download them again.
//!
//! A series holds sorted candles and the half-open time ranges `[lo, hi)` (ms) known to be complete:
//! no candle that opens in a range is missing from the series. Only an answer proves that, and only
//! what the answer says:
//!
//! - A page of the newest `M` candles opening before `E` is complete from its first candle to `E`,
//!   short or full. An empty page says the venue has nothing older, which becomes a range with no
//!   lower end. A short, non-empty page says nothing of the kind: venues cap their pages.
//! - The newest window is complete from its first candle to just past its last closed one. A candle
//!   that may still be forming is left out, in a page too (a `Kline` does not say whether it is
//!   closed): one counts as closed only once the longest span its timeframe can have is over.
//!
//! Spacing between candles proves nothing (weekends and halts leave holes), so ranges only come
//! from answers, and ranges that overlap or abut join. Nothing is kept for an error.
//!
//! An answer whose closed candles disagree with the ones held (a split) drops the whole series.

use crate::service::custom::changes::Version;
use degenview_market::error::ProviderError;
use degenview_market_core::lock::lock;
use degenview_market_core::market::history::PAGE;
use degenview_market_core::{Kline, Timeframe, VenueSymbol};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// Candles held over all series (about 17 MB at 56 bytes a candle). The series used longest ago
/// goes first, whole.
const MAX_HELD: usize = 300_000;
/// How long a range is believed (ms): after it, the candles in it are fetched again, which also
/// picks up a restated past (a split, a corrected print).
const MAX_AGE_MS: i64 = 4 * 60 * 60 * 1000;
/// How far a closed candle's open may move between two answers before the venue is taken to have
/// rewritten its past (a split, an adjustment) rather than corrected a print.
const RESTATED_BY: f64 = 0.005;
/// The most candles one hit hands back. The caller asks for fewer to stay within what it holds.
pub(super) const MAX_ANSWER: usize = 10_000;

pub(super) type Key = (VenueSymbol, Timeframe);

#[derive(Clone, Copy, Debug, PartialEq)]
struct Range {
    /// `i64::MIN`: the start of the venue's history.
    lo: i64,
    hi: i64,
    /// When the oldest part of it was fetched.
    at_ms: i64,
}

struct Series {
    candles: Vec<Kline>,
    /// Sorted, apart, and not touching.
    ranges: Vec<Range>,
    version: Version,
    used: u64,
}

#[derive(Default)]
pub(super) struct Store {
    series: HashMap<Key, Series>,
    held: usize,
    tick: u64,
    /// How often the store was emptied: an answer asked for before must not fill it again.
    generation: u64,
}

pub(super) static STORE: LazyLock<Mutex<Store>> = LazyLock::new(Mutex::default);

pub(super) fn clear() {
    lock(&STORE).clear();
}

impl Store {
    fn clear(&mut self) {
        *self = Self {
            generation: self.generation + 1,
            ..Self::default()
        };
    }

    #[cfg(test)]
    pub(super) fn vouches_for(&self, key: &Key, open_time: i64) -> bool {
        self.series.get(key).is_some_and(|series| {
            series
                .ranges
                .iter()
                .any(|range| range.lo <= open_time && open_time < range.hi)
        })
    }

    /// The newest candles (at most `cap`, and [`MAX_ANSWER`]) that open before `end`, oldest first,
    /// when a range reaching `end` holds a whole page of them or the venue's start; `None` when the
    /// venue has to be asked.
    pub(super) fn held_page(
        &mut self,
        key: &Key,
        version: Version,
        end: i64,
        cap: usize,
        now_ms: i64,
    ) -> Option<Vec<Kline>> {
        self.expire(key, version, now_ms);
        self.tick += 1;
        let series = self.series.get_mut(key)?;
        let range = series
            .ranges
            .iter()
            .find(|range| range.lo < end && end <= range.hi)?;
        let from = series.candles.partition_point(|c| c.open_time < range.lo);
        let to = series.candles.partition_point(|c| c.open_time < end);
        if to - from < PAGE && range.lo != i64::MIN {
            return None;
        }
        series.used = self.tick;
        let from = from.max(to.saturating_sub(cap.min(MAX_ANSWER)));
        Some(series.candles[from..to].to_vec())
    }

    /// An answer to "the newest `max` candles opening before `end`".
    pub(super) fn record_page(
        &mut self,
        key: &Key,
        version: Version,
        end: i64,
        mut answer: Vec<Kline>,
        now_ms: i64,
    ) {
        // Only the venue's own empty answer says history starts here: what the filters below leave
        // of a non-empty one proves nothing.
        let venue_empty = answer.is_empty();
        let hi = end.min(closed_before(key.1, now_ms));
        answer.retain(|candle| candle.open_time < hi);
        normalize(&mut answer);
        if answer.is_empty() && !venue_empty {
            return;
        }
        let lo = answer.first().map_or(i64::MIN, |first| first.open_time);
        self.record(key, version, lo, hi, answer, now_ms);
    }

    /// An answer to "the newest candles".
    pub(super) fn record_newest(
        &mut self,
        key: &Key,
        version: Version,
        mut answer: Vec<Kline>,
        now_ms: i64,
    ) {
        normalize(&mut answer);
        let cutoff = closed_before(key.1, now_ms);
        let forming = answer
            .iter()
            .find(|c| c.open_time >= cutoff)
            .map(|c| c.open_time);
        answer.retain(|candle| candle.open_time < cutoff);
        let (Some(first), Some(last)) = (answer.first(), answer.last()) else {
            return;
        };
        let (lo, hi) = (first.open_time, forming.unwrap_or(last.open_time + 1));
        self.record(key, version, lo, hi, answer, now_ms);
    }

    fn record(
        &mut self,
        key: &Key,
        version: Version,
        lo: i64,
        hi: i64,
        answer: Vec<Kline>,
        now_ms: i64,
    ) {
        self.expire(key, version, now_ms);
        self.tick += 1;
        let series = self.series.entry(key.clone()).or_insert_with(|| Series {
            candles: Vec::new(),
            ranges: Vec::new(),
            version,
            used: 0,
        });
        series.used = self.tick;
        let before = series.candles.len();
        // An empty answer proves where history starts, not that what is held is wrong.
        if !answer.is_empty() {
            // Nothing held beside an answer that disagrees with it can be believed any more.
            if restated(&series.candles, &answer) {
                series.candles.clear();
                series.ranges.clear();
            }
            // Only the stretch the answer covers is replaced: a refresh of the newest candles
            // touches the tail, never the older ones.
            let from = series.candles.partition_point(|c| c.open_time < lo);
            let to = series.candles.partition_point(|c| c.open_time < hi);
            series.candles.splice(from..to, answer);
        }
        series.ranges.push(Range {
            lo,
            hi,
            at_ms: now_ms,
        });
        series.ranges.sort_by_key(|range| range.lo);
        let mut joined: Vec<Range> = Vec::with_capacity(series.ranges.len());
        for range in series.ranges.drain(..) {
            match joined.last_mut() {
                Some(last) if range.lo <= last.hi => {
                    last.hi = last.hi.max(range.hi);
                    last.at_ms = last.at_ms.min(range.at_ms);
                }
                _ => joined.push(range),
            }
        }
        series.ranges = joined;
        self.held = self.held + series.candles.len() - before;
        self.evict(key);
    }

    /// Drops a series whose data changed, and the ranges that are too old to believe (with the
    /// candles only they vouched for).
    fn expire(&mut self, key: &Key, version: Version, now_ms: i64) {
        let Some(series) = self.series.get_mut(key) else {
            return;
        };
        let old = series.ranges.len();
        series.ranges.retain(|r| now_ms - r.at_ms < MAX_AGE_MS);
        if series.version != version || series.ranges.is_empty() {
            self.held -= series.candles.len();
            self.series.remove(key);
        } else if series.ranges.len() != old {
            let before = series.candles.len();
            let ranges = &series.ranges;
            series.candles.retain(|c| {
                ranges
                    .iter()
                    .any(|r| r.lo <= c.open_time && c.open_time < r.hi)
            });
            self.held -= before - series.candles.len();
        }
    }

    fn evict(&mut self, keep: &Key) {
        while self.held > MAX_HELD {
            let Some(oldest) = self
                .series
                .iter()
                .filter(|(key, _)| *key != keep)
                .min_by_key(|(_, series)| series.used)
                .map(|(key, _)| key.clone())
            else {
                return;
            };
            if let Some(gone) = self.series.remove(&oldest) {
                self.held -= gone.candles.len();
            }
        }
    }
}

/// `fetch`'s answer, handed to `keep` when it may be kept: there is a `key`, the request
/// succeeded, and neither the data (`current` reads its version) nor the store (emptied) changed
/// while it ran, for then the answer may be of either. The lock is never held during `fetch`.
pub(super) fn fetch_and_keep<T>(
    store: &Mutex<Store>,
    key: Option<&Key>,
    current: impl Fn() -> Version,
    fetch: impl FnOnce() -> Result<T, ProviderError>,
    keep: impl FnOnce(&mut Store, &Key, Version, &T),
) -> Result<T, ProviderError> {
    let version = current();
    let generation = lock(store).generation;
    let result = fetch();
    if let (Some(key), Ok(answer)) = (key, &result)
        && current() == version
    {
        let mut store = lock(store);
        if store.generation == generation {
            keep(&mut store, key, version, answer);
        }
    }
    result
}

/// Where [`serve`]'s candles came from.
pub(super) enum Served {
    /// The store held them.
    Held(Vec<Kline>),
    /// The venue was asked.
    Asked(Result<Vec<Kline>, ProviderError>),
}

/// What is held before `end` if a page of it is, else what `fetch` answers, kept in turn. `key` is
/// `None` for a market that is not kept.
pub(super) fn serve(
    store: &Mutex<Store>,
    key: Option<&Key>,
    current: impl Fn() -> Version,
    end: i64,
    cap: usize,
    now_ms: i64,
    fetch: impl FnOnce() -> Result<Vec<Kline>, ProviderError>,
) -> Served {
    let held = key.and_then(|key| lock(store).held_page(key, current(), end, cap, now_ms));
    if let Some(candles) = held {
        return Served::Held(candles);
    }
    Served::Asked(fetch_and_keep(
        store,
        key,
        current,
        fetch,
        |store, key, version, answer| {
            store.record_page(key, version, end, answer.clone(), now_ms);
        },
    ))
}

/// Whether `answer` gives a candle `held` has another open. A split moves every price of the past,
/// and a candle's open does not change once it has closed.
fn restated(held: &[Kline], answer: &[Kline]) -> bool {
    answer.iter().any(|new| {
        held.binary_search_by_key(&new.open_time, |candle| candle.open_time)
            .is_ok_and(|at| {
                let old = held[at].open;
                (old - new.open).abs() > RESTATED_BY * old.abs().max(new.open.abs())
            })
    })
}

/// A candle that opens before this is surely closed at `now_ms`, whatever the calendar (a 31-day
/// month, a 25-hour day): later ones may still be forming.
fn closed_before(timeframe: Timeframe, now_ms: i64) -> i64 {
    now_ms - timeframe.longest_ms() + 1
}

fn normalize(candles: &mut Vec<Kline>) {
    candles.sort_by_key(|candle| candle.open_time);
    candles.dedup_by_key(|candle| candle.open_time);
}

#[cfg(test)]
mod tests;
