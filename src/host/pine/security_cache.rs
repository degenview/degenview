//! The series `request.security` asked for, kept between runs. Asking again fetches what is newer
//! than the candles held, never the history a second time: a live chart asks every 30 seconds, and a
//! series can be tens of thousands of candles, many pages of most venues.

use crate::pine::runtime::support::{ChartSpan, SecurityKey};
use degenview_market_core::Kline;
use degenview_market_core::lock::lock;
use std::collections::HashMap;
use std::sync::Mutex;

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
}

#[derive(Default)]
pub(super) struct SeriesCache {
    held: Mutex<HashMap<Slot, Held>>,
}

impl SeriesCache {
    /// The candles of `key` that open before the chart's end, oldest first. `all` fetches the whole
    /// series; `since(from)` the candles from the one opening at `from` on, and runs instead when
    /// an older part is already held. None when the source did not answer.
    pub(super) fn candles(
        &self,
        key: &SecurityKey,
        chart: Option<ChartSpan>,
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
        let held = lock(&self.held).get(&slot).cloned();
        let extended = match held {
            // A candle held at or past the chart's end shows that all before it are complete: a bar
            // replay of a chart that was live is answered from memory, step after step.
            Some(mut held) if (1..held.candles.len()).contains(&before_end(&held.candles)) => {
                held.candles.truncate(before_end(&held.candles));
                return Some(held.candles);
            }
            Some(mut held) if now_ms - held.fetched_at < TTL_MS && end_ms <= held.end_ms => {
                held.candles.truncate(before_end(&held.candles));
                return Some(held.candles);
            }
            Some(held) => match held.candles[..before_end(&held.candles)].last() {
                Some(newest) => {
                    let from = newest.open_time;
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
        lock(&self.held).insert(
            slot,
            Held {
                candles: candles.clone(),
                end_ms,
                fetched_at: now_ms,
            },
        );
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

    const LATER: i64 = TTL_MS + 1;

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

    fn seeded() -> SeriesCache {
        let cache = SeriesCache::default();
        let all = || Some(candles(&[0, 60, 120], 1.0));
        cache.candles(&key(), chart(180), 0, all, no_tail);
        cache
    }

    #[test]
    fn asking_again_fetches_only_from_the_newest_held_candle() {
        let cache = seeded();
        let asked = Cell::new(0);
        let tail = |from| {
            asked.set(from);
            Some(candles(&[120, 180], 2.0))
        };
        let answer = cache
            .candles(&key(), chart(240), LATER, never, tail)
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
        let cache = seeded();
        let answer = cache
            .candles(&key(), chart(180), 1, never, no_tail)
            .unwrap();
        assert_eq!(answer.len(), 3);
    }

    #[test]
    fn a_new_chart_bar_asks_for_newer_candles_while_the_answer_is_fresh() {
        let cache = seeded();
        let tail = |_| Some(candles(&[120, 180], 2.0));
        let answer = cache.candles(&key(), chart(240), 1, never, tail).unwrap();
        assert_eq!(answer.len(), 4);
    }

    #[test]
    fn a_chart_that_ends_earlier_is_not_given_what_came_after() {
        let cache = seeded();
        let answer = cache
            .candles(&key(), chart(120), 1, never, no_tail)
            .unwrap();
        assert_eq!(closes(&answer), [(0, 1.0), (60, 1.0)]);
    }

    #[test]
    fn a_replay_stepping_through_held_candles_asks_nothing() {
        let cache = seeded();
        for (end, held) in [(60, 1), (120, 2)] {
            let answer = cache
                .candles(&key(), chart(end), LATER, never, no_tail)
                .unwrap();
            assert_eq!(answer.len(), held);
        }
        // Past what is held, the newest is asked for from where it stood.
        let tail = |from| {
            assert_eq!(from, 120);
            Some(candles(&[120, 180], 2.0))
        };
        let answer = cache.candles(&key(), chart(240), LATER, never, tail);
        assert_eq!(answer.unwrap().len(), 4);
    }

    #[test]
    fn newer_candles_that_leave_a_hole_fetch_the_series_again() {
        let cache = seeded();
        let all = || Some(candles(&[300, 360], 3.0));
        let tail = |_| Some(candles(&[360], 3.0));
        let answer = cache.candles(&key(), chart(420), LATER, all, tail).unwrap();
        assert_eq!(closes(&answer), [(300, 3.0), (360, 3.0)]);
    }

    #[test]
    fn a_source_that_does_not_answer_leaves_the_held_candles() {
        let cache = seeded();
        let failed = cache.candles(&key(), chart(240), LATER, never, |_| None);
        assert!(failed.is_none());
        let tail = |from| {
            assert_eq!(from, 120);
            Some(candles(&[120, 180], 2.0))
        };
        let answer = cache.candles(&key(), chart(240), LATER, never, tail);
        assert_eq!(answer.unwrap().len(), 4);
    }

    #[test]
    fn a_chart_that_starts_elsewhere_fetches_its_own_series() {
        let cache = seeded();
        let longer = Some(ChartSpan {
            start_ms: -600,
            end_ms: 180,
            spacing_ms: 60,
        });
        let all = || Some(candles(&[-600, -540], 4.0));
        let answer = cache.candles(&key(), longer, 1, all, no_tail).unwrap();
        assert_eq!(answer.len(), 2);
    }
}
