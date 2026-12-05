//! The series `request.security` asked for, kept between runs. Asking again fetches what is newer
//! than the candles held, never the history a second time: a live chart asks every 30 seconds, and a
//! series can be tens of thousands of candles, many pages of most venues.
//!
//! The cache only finds series; who reads one keeps it ([`SeriesHold`]). A series nothing holds any
//! more (the script or its chart removed, another market or timeframe) is released with its last
//! holder.

use crate::pine::runtime::support::{ChartSpan, SecurityKey};
#[cfg(doc)]
use degenview_market_core::DataSource;
use degenview_market_core::Kline;
use degenview_market_core::lock::lock;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

/// How long an answer is given again without asking the source, so scripts that read the same
/// series do not each fetch it.
const TTL_MS: i64 = 30_000;

/// One series as one chart reads it: where the chart starts decides how far back it was fetched, and
/// its bar length whether the series is of intrabars.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct Slot {
    key: SecurityKey,
    /// The chart's start and bar length.
    chart: Option<(i64, i64)>,
}

#[derive(Clone)]
struct Held {
    candles: Vec<Kline>,
    /// Where the chart ended at the last ask.
    end_ms: Option<i64>,
    fetched_at: i64,
    /// The open of the first candle that may have changed since it was fetched
    /// ([`first_unsettled`]); None when all are final.
    unsettled_from: Option<i64>,
}

impl Held {
    /// Whether the oldest `count` candles are final.
    fn is_final(&self, count: usize) -> bool {
        let newest = count
            .checked_sub(1)
            .and_then(|index| self.candles.get(index));
        newest.is_some_and(|newest| {
            self.unsettled_from
                .is_none_or(|from| newest.open_time < from)
        })
    }
}

/// The open of the first of `candles`, fetched at `now_ms` for a chart ending at `end_ms`, that may
/// still change: one the source may yet correct (it closed less than `settle_ms` ago,
/// [`DataSource::settle_delay_ms`]), or one the ask cut off at the chart's end, which a source that
/// folds finer candles gives half formed.
fn first_unsettled(
    candles: &[Kline],
    settle_ms: i64,
    now_ms: i64,
    end_ms: Option<i64>,
) -> Option<i64> {
    candles
        .iter()
        .find(|candle| {
            candle.close_time.saturating_add(settle_ms) >= now_ms
                || end_ms.is_some_and(|end| candle.close_time >= end)
        })
        .map(|candle| candle.open_time)
}

/// One series in memory, alive while a [`SeriesHold`] keeps it.
type Entry = Mutex<Held>;

/// The series one consumer of the cache (a script's run) reads, kept while any clone of the hold
/// lives. It keeps the latest of each series it asked for: a chart that came to start elsewhere
/// (older history paged in) lets go of what was fetched for where it started before.
#[derive(Clone, Default)]
pub struct SeriesHold(Arc<Mutex<Holding>>);

#[derive(Clone, Default)]
struct Holding {
    /// What the replay going on, or the last one, asked for.
    asked: HashMap<SecurityKey, Arc<Entry>>,
    /// What was read before it, by this run or the one it replaces, until [`SeriesHold::settle`].
    inherited: Vec<Arc<Entry>>,
}

impl SeriesHold {
    /// A hold for the run that replaces this one's. It keeps this one's series, so the new run
    /// finds them instead of fetching them again, until it has replayed and [`settle`](Self::settle)s.
    pub fn succeeding(&self) -> Self {
        let holding = lock(&self.0).clone();
        let next = Self(Arc::new(Mutex::new(holding)));
        next.retire();
        next
    }

    /// The run starts over: what it asked for is kept, but no longer counts as read.
    pub fn retire(&self) {
        let mut holding = lock(&self.0);
        let Holding { asked, inherited } = &mut *holding;
        for (_, entry) in asked.drain() {
            if !inherited.iter().any(|held| Arc::ptr_eq(held, &entry)) {
                inherited.push(entry);
            }
        }
    }

    /// The run has asked for what it reads: lets go of the rest.
    pub fn settle(&self) {
        lock(&self.0).inherited = Vec::new();
    }

    fn keep(&self, key: &SecurityKey, entry: &Arc<Entry>) {
        lock(&self.0).asked.insert(key.clone(), Arc::clone(entry));
    }
}

#[derive(Default)]
pub(super) struct SeriesCache {
    entries: Mutex<HashMap<Slot, Weak<Entry>>>,
}

/// The cache as one consumer reads it: what it asks for, `hold` keeps.
pub(super) struct Reader<'a> {
    cache: &'a SeriesCache,
    hold: &'a SeriesHold,
}

impl SeriesCache {
    pub(super) fn held_by<'a>(&'a self, hold: &'a SeriesHold) -> Reader<'a> {
        Reader { cache: self, hold }
    }

    /// Puts `fetched` in `slot`'s entry, a new one when nothing holds the old, and forgets the slots
    /// whose series were released.
    fn store(&self, slot: Slot, fetched: Held) -> Arc<Entry> {
        let mut entries = lock(&self.entries);
        entries.retain(|_, entry| entry.strong_count() > 0);
        match entries.get(&slot).and_then(Weak::upgrade) {
            Some(entry) => {
                *lock(&entry) = fetched;
                entry
            }
            None => {
                let entry = Arc::new(Mutex::new(fetched));
                entries.insert(slot, Arc::downgrade(&entry));
                entry
            }
        }
    }

    /// How many series are in memory.
    #[cfg(test)]
    pub(super) fn live(&self) -> usize {
        lock(&self.entries)
            .values()
            .filter(|entry| entry.strong_count() > 0)
            .count()
    }

    /// Asks for a one-candle series of `symbol` on behalf of `hold`.
    #[cfg(test)]
    pub(super) fn seed(&self, hold: &SeriesHold, symbol: &str) {
        let key = SecurityKey {
            symbol: symbol.to_owned(),
            interval: 60.0,
            depth: crate::pine::runtime::support::SeriesDepth::Chart,
        };
        let candle = Kline {
            open_time: 0,
            close_time: 59,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: 1.0,
        };
        self.held_by(hold)
            .candles(&key, None, None, 0, || Some(vec![candle]), |_| None);
    }
}

impl Reader<'_> {
    /// The candles of `key` that open before the chart's end, oldest first. `all` fetches the whole
    /// series; `since(from)` the candles from the one opening at `from` on, and runs instead when
    /// an older part is already held. `settle_ms` is how long after a candle's close the source may
    /// still change it ([`DataSource::settle_delay_ms`]; None when it names no time). None when the
    /// source did not answer.
    pub(super) fn candles(
        &self,
        key: &SecurityKey,
        chart: Option<ChartSpan>,
        settle_ms: Option<i64>,
        now_ms: i64,
        all: impl FnOnce() -> Option<Vec<Kline>>,
        since: impl FnOnce(i64) -> Option<Vec<Kline>>,
    ) -> Option<Vec<Kline>> {
        let slot = Slot {
            key: key.clone(),
            chart: chart.map(|chart| (chart.start_ms, chart.spacing_ms)),
        };
        let end_ms = chart.map(|chart| chart.end_ms);
        // A chart that ends earlier than the last one (bar replay) is not given what came after.
        let before_end = |candles: &[Kline]| {
            candles.partition_point(|candle| end_ms.is_none_or(|end| candle.open_time < end))
        };
        let known = lock(&self.cache.entries).get(&slot).and_then(Weak::upgrade);
        let held = known.map(|entry| {
            // Before anything is asked of the source: a series it fails to extend is still read.
            self.hold.keep(key, &entry);
            lock(&entry).clone()
        });
        let extended = match held {
            // Final candles up to the chart's end, with one held past them, are the whole answer
            // however long ago they came: a bar replay of a chart that was live is answered from
            // memory, step after step.
            Some(mut held)
                if settle_ms.is_some()
                    && before_end(&held.candles) < held.candles.len()
                    && held.is_final(before_end(&held.candles)) =>
            {
                held.candles.truncate(before_end(&held.candles));
                return Some(held.candles);
            }
            Some(mut held) if now_ms - held.fetched_at < TTL_MS && end_ms <= held.end_ms => {
                held.candles.truncate(before_end(&held.candles));
                return Some(held.candles);
            }
            Some(held) => match held.candles[..before_end(&held.candles)].last() {
                Some(newest) => {
                    // From the first that may have changed, if that is older than the newest.
                    let from = held
                        .unsettled_from
                        .map_or(newest.open_time, |from| from.min(newest.open_time));
                    splice(held.candles, since(from)?, from)
                }
                None => None,
            },
            None => None,
        };
        let mut candles = match extended {
            Some(candles) => candles,
            None => all()?,
        };
        let fetched = Held {
            candles: candles.clone(),
            end_ms,
            fetched_at: now_ms,
            unsettled_from: settle_ms
                .and_then(|settle| first_unsettled(&candles, settle, now_ms, end_ms)),
        };
        self.hold.keep(key, &self.cache.store(slot, fetched));
        candles.truncate(before_end(&candles));
        Some(candles)
    }
}

/// `held` with everything from `newer`'s first candle on replaced by `newer`. None when `newer`
/// starts after `from`, the held candle it was asked from: there would be a hole.
fn splice(mut held: Vec<Kline>, newer: Vec<Kline>, from: i64) -> Option<Vec<Kline>> {
    let first = newer.first()?.open_time;
    if first > from {
        return None;
    }
    held.truncate(held.partition_point(|candle| candle.open_time < first));
    held.extend(newer);
    Some(held)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pine::runtime::support::SeriesDepth;
    use std::cell::Cell;

    /// How long the source here may correct a candle.
    const SETTLE: Option<i64> = Some(30_000);
    /// When `seeded` fetched: long after its candles closed and settled.
    const SEEDED: i64 = 1_000_000;
    const LATER: i64 = SEEDED + TTL_MS + 1;

    fn key() -> SecurityKey {
        SecurityKey {
            symbol: "OKX:ETH-USDT".to_owned(),
            interval: 60.0,
            depth: SeriesDepth::Chart,
        }
    }

    fn chart(end_ms: i64) -> Option<ChartSpan> {
        Some(ChartSpan {
            start_ms: 0,
            end_ms,
            spacing_ms: 60,
        })
    }

    /// Candles opening at `times`, all closing at `close`.
    fn candles(times: &[i64], close: f64) -> Vec<Kline> {
        times
            .iter()
            .map(|&open_time| Kline {
                open_time,
                close_time: open_time + 59,
                open: close,
                high: close,
                low: close,
                close,
                volume: 1.0,
            })
            .collect()
    }

    fn closes(candles: &[Kline]) -> Vec<(i64, f64)> {
        candles.iter().map(|c| (c.open_time, c.close)).collect()
    }

    fn never() -> Option<Vec<Kline>> {
        panic!("the whole series was fetched again")
    }

    fn no_tail(_: i64) -> Option<Vec<Kline>> {
        panic!("newer candles were fetched")
    }

    fn seeded() -> (SeriesCache, SeriesHold) {
        let (cache, hold) = (SeriesCache::default(), SeriesHold::default());
        let all = || Some(candles(&[0, 60, 120], 1.0));
        cache
            .held_by(&hold)
            .candles(&key(), chart(180), SETTLE, SEEDED, all, no_tail);
        (cache, hold)
    }

    #[test]
    fn asking_again_fetches_only_from_the_newest_held_candle() {
        let (cache, hold) = seeded();
        let asked = Cell::new(0);
        let tail = |from| {
            asked.set(from);
            Some(candles(&[120, 180], 2.0))
        };
        let answer = cache
            .held_by(&hold)
            .candles(&key(), chart(240), SETTLE, LATER, never, tail)
            .unwrap();
        assert_eq!(asked.get(), 120);
        // The candle that was forming is replaced, the older ones stay.
        assert_eq!(
            closes(&answer),
            [(0, 1.0), (60, 1.0), (120, 2.0), (180, 2.0)]
        );
    }

    #[test]
    fn an_answer_is_given_again_while_it_is_fresh() {
        let (cache, hold) = seeded();
        let answer = cache
            .held_by(&hold)
            .candles(&key(), chart(180), SETTLE, SEEDED + 1, never, no_tail)
            .unwrap();
        assert_eq!(answer.len(), 3);
    }

    #[test]
    fn a_new_chart_bar_asks_for_newer_candles_while_the_answer_is_fresh() {
        let (cache, hold) = seeded();
        let tail = |_| Some(candles(&[120, 180], 2.0));
        let answer = cache
            .held_by(&hold)
            .candles(&key(), chart(240), SETTLE, SEEDED + 1, never, tail)
            .unwrap();
        assert_eq!(answer.len(), 4);
    }

    #[test]
    fn a_chart_that_ends_earlier_is_not_given_what_came_after() {
        let (cache, hold) = seeded();
        let answer = cache
            .held_by(&hold)
            .candles(&key(), chart(120), SETTLE, SEEDED + 1, never, no_tail)
            .unwrap();
        assert_eq!(closes(&answer), [(0, 1.0), (60, 1.0)]);
    }

    #[test]
    fn a_replay_stepping_through_held_candles_asks_nothing() {
        let (cache, hold) = seeded();
        for (end, held) in [(60, 1), (120, 2)] {
            let answer = cache
                .held_by(&hold)
                .candles(&key(), chart(end), SETTLE, LATER, never, no_tail)
                .unwrap();
            assert_eq!(answer.len(), held);
        }
        // Past what is held, the newest is asked for from where it stood.
        let tail = |from| {
            assert_eq!(from, 120);
            Some(candles(&[120, 180], 2.0))
        };
        let answer = cache
            .held_by(&hold)
            .candles(&key(), chart(240), SETTLE, LATER, never, tail);
        assert_eq!(answer.unwrap().len(), 4);
    }

    /// A cache that fetched 0, 60 and 120 when only the first had settled.
    fn seeded_while_settling(settle: Option<i64>) -> (SeriesCache, SeriesHold, i64) {
        let fetched = 30_100;
        let (cache, hold) = (SeriesCache::default(), SeriesHold::default());
        let all = || Some(candles(&[0, 60, 120], 1.0));
        cache
            .held_by(&hold)
            .candles(&key(), chart(180), settle, fetched, all, no_tail);
        (cache, hold, fetched + TTL_MS + 1)
    }

    #[test]
    fn a_candle_the_source_may_still_correct_is_asked_for_again() {
        // A candle held past it says nothing: Coinbase corrects bars that have a successor.
        let (cache, hold, later) = seeded_while_settling(SETTLE);
        let corrected = |from| {
            assert_eq!(from, 60);
            Some(candles(&[60], 9.0))
        };
        let answer =
            cache
                .held_by(&hold)
                .candles(&key(), chart(120), SETTLE, later, never, corrected);
        assert_eq!(closes(&answer.unwrap()), [(0, 1.0), (60, 9.0)]);
    }

    #[test]
    fn newer_candles_are_asked_for_from_the_first_that_may_have_changed() {
        let (cache, hold, later) = seeded_while_settling(SETTLE);
        let corrected = |from| {
            assert_eq!(from, 60);
            Some(candles(&[60, 120, 180], 9.0))
        };
        let answer =
            cache
                .held_by(&hold)
                .candles(&key(), chart(240), SETTLE, later, never, corrected);
        assert_eq!(
            closes(&answer.unwrap()),
            [(0, 1.0), (60, 9.0), (120, 9.0), (180, 9.0)]
        );
    }

    #[test]
    fn a_source_with_no_settling_time_is_asked_again_for_the_newest() {
        let (cache, hold, later) = seeded_while_settling(None);
        let tail = |from| {
            assert_eq!(from, 60);
            Some(candles(&[60], 9.0))
        };
        let answer = cache
            .held_by(&hold)
            .candles(&key(), chart(120), None, later, never, tail);
        assert_eq!(closes(&answer.unwrap()), [(0, 1.0), (60, 9.0)]);
    }

    #[test]
    fn a_candle_cut_off_at_the_charts_end_is_not_final() {
        // Asked for with the chart ending inside the second candle: a folded one is half formed.
        let (cache, hold) = (SeriesCache::default(), SeriesHold::default());
        let all = || Some(candles(&[0, 60], 1.0));
        cache
            .held_by(&hold)
            .candles(&key(), chart(90), SETTLE, SEEDED, all, no_tail);
        let whole = |from| {
            assert_eq!(from, 60);
            Some(candles(&[60], 2.0))
        };
        let answer =
            cache
                .held_by(&hold)
                .candles(&key(), chart(120), SETTLE, SEEDED + 1, never, whole);
        assert_eq!(closes(&answer.unwrap()), [(0, 1.0), (60, 2.0)]);
    }

    #[test]
    fn newer_candles_that_leave_a_hole_fetch_the_series_again() {
        let (cache, hold) = seeded();
        let all = || Some(candles(&[300, 360], 3.0));
        let tail = |_| Some(candles(&[360], 3.0));
        let answer = cache
            .held_by(&hold)
            .candles(&key(), chart(420), SETTLE, LATER, all, tail)
            .unwrap();
        assert_eq!(closes(&answer), [(300, 3.0), (360, 3.0)]);
    }

    #[test]
    fn a_source_that_does_not_answer_leaves_the_held_candles() {
        let (cache, hold) = seeded();
        let failed = cache
            .held_by(&hold)
            .candles(&key(), chart(240), SETTLE, LATER, never, |_| None);
        assert!(failed.is_none());
        let tail = |from| {
            assert_eq!(from, 120);
            Some(candles(&[120, 180], 2.0))
        };
        let answer = cache
            .held_by(&hold)
            .candles(&key(), chart(240), SETTLE, LATER, never, tail);
        assert_eq!(answer.unwrap().len(), 4);
    }

    #[test]
    fn a_chart_that_starts_elsewhere_fetches_its_own_series() {
        let (cache, hold) = seeded();
        let longer = Some(ChartSpan {
            start_ms: -600,
            end_ms: 180,
            spacing_ms: 60,
        });
        let all = || Some(candles(&[-600, -540], 4.0));
        let answer = cache
            .held_by(&hold)
            .candles(&key(), longer, SETTLE, SEEDED + 1, all, no_tail)
            .unwrap();
        assert_eq!(answer.len(), 2);
    }

    /// The seeded series asked for by `hold`, with a chart that starts at `start_ms`.
    fn ask(cache: &SeriesCache, hold: &SeriesHold, start_ms: i64) {
        let span = Some(ChartSpan {
            start_ms,
            end_ms: 180,
            spacing_ms: 60,
        });
        let all = || Some(candles(&[0, 60, 120], 1.0));
        cache
            .held_by(hold)
            .candles(&key(), span, SETTLE, SEEDED, all, no_tail);
    }

    #[test]
    fn a_series_is_released_with_its_last_holder() {
        let (cache, first) = seeded();
        let second = SeriesHold::default();
        // The second reader is answered from what the first fetched, and keeps it too.
        cache
            .held_by(&second)
            .candles(&key(), chart(180), SETTLE, SEEDED + 1, never, no_tail);
        drop(first);
        assert_eq!(cache.live(), 1);
        drop(second);
        assert_eq!(cache.live(), 0);
        // The next series stored forgets the released slot.
        let third = SeriesHold::default();
        ask(&cache, &third, -600);
        assert_eq!(lock(&cache.entries).len(), 1);
    }

    #[test]
    fn a_chart_that_starts_elsewhere_lets_go_of_the_old_series() {
        let (cache, hold) = (SeriesCache::default(), SeriesHold::default());
        for start_ms in [0, -600, -1_200] {
            ask(&cache, &hold, start_ms);
            assert_eq!(cache.live(), 1);
        }
    }

    #[test]
    fn a_replacing_run_finds_the_series_and_settling_lets_go_of_the_unread() {
        let (cache, first) = seeded();
        let next = first.succeeding();
        drop(first);
        assert_eq!(cache.live(), 1);
        // Replaced again before it asked for anything: still there.
        let last = next.succeeding();
        drop(next);
        cache
            .held_by(&last)
            .candles(&key(), chart(180), SETTLE, SEEDED + 1, never, no_tail);
        last.settle();
        assert_eq!(cache.live(), 1, "what was asked for again stays");

        let other = last.succeeding();
        drop(last);
        ask(&cache, &other, -600);
        assert_eq!(cache.live(), 2);
        other.settle();
        assert_eq!(cache.live(), 1, "only what the new run reads is left");
    }

    #[test]
    fn a_source_that_does_not_answer_a_new_holder_leaves_it_the_candles() {
        let (cache, first) = seeded();
        let second = SeriesHold::default();
        let failed =
            cache
                .held_by(&second)
                .candles(&key(), chart(240), SETTLE, LATER, never, |_| None);
        assert!(failed.is_none());
        drop(first);
        assert_eq!(cache.live(), 1);
    }

    #[test]
    fn a_replay_lets_go_of_what_it_no_longer_asks_for() {
        let (cache, hold) = seeded();
        cache.seed(&hold, "OKX:BTC-USDT");
        assert_eq!(cache.live(), 2);
        hold.retire();
        cache
            .held_by(&hold)
            .candles(&key(), chart(180), SETTLE, SEEDED + 1, never, no_tail);
        assert_eq!(cache.live(), 2, "kept while the replay goes on");
        hold.settle();
        assert_eq!(cache.live(), 1);
    }
}
