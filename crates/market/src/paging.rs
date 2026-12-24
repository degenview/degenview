//! How an exchange's candles are paged back from now, for the exchanges whose candle request holds
//! a fixed number of rows and takes an end cursor: the arithmetic every one shares (the cap before
//! the fold and the pager), which [`super::kline_endpoint`] puts to work.

use crate::error::ProviderError;
use degenview_market_core::market::bucket::{FoldPlan, next_bucket_start_ms};
use degenview_market_core::{Kline, Timeframe};
use std::time::Duration;

/// `end_ms`, or where the candle of `base` that is forming at `now_ms` ends if that is sooner.
///
/// For an exchange whose request spans a window counted back from its end: the part of a window
/// that is still to come holds no candle, so the page comes short, which reads as the start of
/// the market's history, or empty. A range's end is often still to come: a chart's is while its
/// last bar forms.
pub(crate) fn no_later_than_forming(base: Timeframe, end_ms: i64, now_ms: i64) -> i64 {
    end_ms.min(next_bucket_start_ms(base, now_ms))
}

/// What a page says about the history behind it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum HistoryStart {
    /// A page holds every row it was asked for unless the history starts inside it.
    ShortPage,
    /// The exchange keeps the newest rows only, so a short page ends what can be read without
    /// saying when the market began: the oldest candle folded from it may be a fragment.
    Rolling,
    /// A page holds what lies in a window of its own, however many rows were asked, so a short
    /// one says nothing: the window can have a hole, or end before its newest row is written. Only a page of the full size that holds nothing older ends the history.
    EmptyPage,
    /// Both: a page holds what lies in a window of time, as [`Self::EmptyPage`], and the exchange
    /// keeps the newest of it only, as [`Self::Rolling`]. A market that shuts answers fewer rows
    /// than asked wherever the window crosses its hours, and so does one with a hole.
    RollingWindow,
}

/// How an exchange's history is paged.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Paging {
    /// The most rows one request returns.
    pub page: usize,
    /// The most base candles one request pages back to: what the exchange lets a request reach,
    /// or what is worth fetching.
    pub max_candles: usize,
    /// Between pages, for an exchange that limits how fast they may be asked.
    pub pause: Duration,
    /// How the start of the market's history shows.
    pub history_start: HistoryStart,
}

impl Paging {
    /// The base candles to ask for to end with `limit` candles of `plan`'s target: what the fold
    /// needs, at most what the paging reaches. Capped here, before the answer is folded, because a
    /// short answer is read as the start of the market's history and its first fold is kept: a
    /// request the paging cut short must come back as long as it asked for, so that fragment is
    /// dropped.
    pub fn requested(self, plan: FoldPlan, limit: usize) -> usize {
        plan.base_count(limit).min(self.max_candles)
    }

    /// The newest `requested` candles that open in `[start_ms, end_ms)`, oldest first, paged back
    /// from `end_ms`. `fetch(after, wanted)` answers up to `wanted` candles older than `after`,
    /// oldest first; [`Self::history_start`] says which answer ends the market's history.
    pub fn back(
        self,
        start_ms: i64,
        end_ms: i64,
        requested: usize,
        mut fetch: impl FnMut(i64, usize) -> Result<Vec<Kline>, ProviderError>,
    ) -> Result<Vec<Kline>, ProviderError> {
        let mut candles: Vec<Kline> = Vec::new();
        let mut after = end_ms;
        let mut pages = 0;
        // Whether pages are now asked at their full size, not at what is still missing.
        let mut full = false;
        while candles.len() < requested && after > start_ms {
            if pages > 0 && !self.pause.is_zero() {
                std::thread::sleep(self.pause);
            }
            pages += 1;
            let missing = (requested - candles.len()).min(self.page);
            let wanted = if full { self.page } else { missing };
            let batch = fetch(after, wanted)?;
            let short = batch.len() < wanted;
            let past_start = batch.iter().any(|candle| candle.open_time < start_ms);
            let batch: Vec<Kline> = batch
                .into_iter()
                .filter(|candle| candle.open_time >= start_ms && candle.open_time < after)
                .collect();
            let oldest = batch.first().map(|candle| candle.open_time);
            if let Some(oldest) = oldest {
                after = oldest;
                candles.splice(0..0, batch);
            }
            match self.history_start {
                HistoryStart::ShortPage | HistoryStart::Rolling => {
                    if oldest.is_none() || short || pages >= self.max_candles.div_ceil(self.page) {
                        break;
                    }
                }
                // A small request reads a small window: ask the same again at the full size
                // before taking an empty one for the start.
                HistoryStart::EmptyPage | HistoryStart::RollingWindow => {
                    if past_start || (oldest.is_none() && wanted >= self.page) {
                        break;
                    }
                    // Every further page of a market that came short is asked at the full size.
                    full |= short || oldest.is_none();
                }
            }
        }
        if candles.len() > requested {
            candles.drain(..candles.len() - requested);
        }
        Ok(candles)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::candles::plan;
    use degenview_market_core::{DataSource, Timeframe};

    const PAGING: Paging = Paging {
        page: 300,
        max_candles: 36_000,
        pause: Duration::ZERO,
        history_start: HistoryStart::ShortPage,
    };

    fn candle(open_time: i64) -> Kline {
        Kline {
            open_time,
            close_time: open_time + 59,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: 1.0,
        }
    }

    /// A market with one candle per 60 ms from 0 to `last`, answering as an exchange's history does.
    fn history(last: i64) -> impl FnMut(i64, usize) -> Result<Vec<Kline>, ProviderError> {
        move |after, wanted| {
            let mut newest_first: Vec<Kline> = (0..=last / 60)
                .rev()
                .map(|index| candle(index * 60))
                .filter(|candle| candle.open_time < after)
                .take(wanted)
                .collect();
            newest_first.reverse();
            Ok(newest_first)
        }
    }

    #[test]
    fn pages_back_until_it_has_what_was_asked() {
        let candles = PAGING.back(0, 700 * 60, 650, history(699 * 60)).unwrap();
        assert_eq!(candles.len(), 650);
        assert_eq!(candles[0].open_time, 50 * 60);
        assert_eq!(candles.last().unwrap().open_time, 699 * 60);
        assert!(
            candles
                .windows(2)
                .all(|pair| pair[0].open_time < pair[1].open_time)
        );
    }

    #[test]
    fn a_short_page_is_the_start_of_history() {
        let candles = PAGING.back(0, 1_000 * 60, 900, history(99 * 60)).unwrap();
        assert_eq!(candles.len(), 100);
        assert_eq!(candles[0].open_time, 0);
    }

    const WINDOWED: Paging = Paging {
        history_start: HistoryStart::EmptyPage,
        ..PAGING
    };

    /// A market with a candle at each of `opens`, behind an endpoint that reads only the `wanted`
    /// + 50 candle lengths before `after`: gaps leave its pages short, or empty.
    fn windowed<'a>(
        opens: &'a [i64],
        asked: &'a mut Vec<(i64, usize)>,
    ) -> impl FnMut(i64, usize) -> Result<Vec<Kline>, ProviderError> + 'a {
        move |after, wanted| {
            asked.push((after, wanted));
            let from = after - (wanted as i64 + 50) * 60;
            let mut rows: Vec<Kline> = opens
                .iter()
                .rev()
                .filter(|open| **open < after && **open >= from)
                .take(wanted)
                .map(|open| candle(*open))
                .collect();
            rows.reverse();
            Ok(rows)
        }
    }

    /// Candles at every other minute from 0, so a window holds about half of what was asked.
    fn every_other_minute(count: i64) -> Vec<i64> {
        (0..count).map(|index| index * 120).collect()
    }

    #[test]
    fn a_short_page_of_a_windowed_endpoint_is_not_the_start_of_history() {
        let opens = every_other_minute(2_000);
        let mut asked = Vec::new();
        let candles = WINDOWED
            .back(0, 2_000 * 120, 600, windowed(&opens, &mut asked))
            .unwrap();
        assert_eq!(candles.len(), 600);
        assert_eq!(candles[0].open_time, 1_400 * 120);
        assert_eq!(candles.last().unwrap().open_time, 1_999 * 120);
        // Short pages are asked on at the full size: the widest window there is.
        let wanted: Vec<usize> = asked.iter().map(|(_, wanted)| *wanted).collect();
        assert_eq!(wanted, [300, 300, 300, 300]);
    }

    #[test]
    fn a_small_empty_page_of_a_windowed_endpoint_is_asked_again_at_the_full_size() {
        // Nothing traded for 200 minutes: more than the window of a request for four candles.
        let opens: Vec<i64> = (0..100).map(|index| index * 60).collect();
        let mut asked = Vec::new();
        let now = 300 * 60;
        let candles = WINDOWED
            .back(0, now, 4, windowed(&opens, &mut asked))
            .unwrap();
        assert_eq!(candles.len(), 4);
        assert_eq!(asked, [(now, 4), (now, 300)]);
    }

    #[test]
    fn a_windowed_endpoint_ends_at_an_empty_page_of_the_full_size_or_at_the_start() {
        let opens = every_other_minute(100);
        let mut asked = Vec::new();
        let candles = WINDOWED
            .back(0, 100 * 120, 500, windowed(&opens, &mut asked))
            .unwrap();
        assert_eq!(candles.len(), 100);
        assert_eq!(asked, [(100 * 120, 300)]);

        // Without a start to stop at, one more page says there is nothing older.
        let mut asked = Vec::new();
        let candles = WINDOWED
            .back(-600_000, 100 * 120, 500, windowed(&opens, &mut asked))
            .unwrap();
        assert_eq!(candles.len(), 100);
        assert_eq!(asked, [(100 * 120, 300), (0, 300)]);
    }

    #[test]
    fn nothing_before_the_start_is_kept_or_asked_for() {
        let mut asked = Vec::new();
        let mut inner = history(699 * 60);
        let candles = PAGING
            .back(300 * 60, 700 * 60, 1_000, |after, wanted| {
                asked.push(after);
                inner(after, wanted)
            })
            .unwrap();
        assert_eq!(candles[0].open_time, 300 * 60);
        assert_eq!(candles.len(), 400);
        assert_eq!(asked, [700 * 60, 400 * 60]);
    }

    #[test]
    fn a_failed_page_is_the_answer() {
        let error = PAGING.back(0, 600, 10, |_, _| {
            Err(ProviderError::refused(
                degenview_market_core::DataSource::Okx,
                "down",
            ))
        });
        assert_eq!(
            error,
            Err(ProviderError::refused(
                degenview_market_core::DataSource::Okx,
                "down"
            ))
        );
    }

    fn okx_plan(text: &str) -> FoldPlan {
        plan(DataSource::Okx, Timeframe::parse(text).unwrap()).unwrap()
    }

    #[test]
    fn a_request_is_capped_at_what_the_paging_reaches() {
        assert_eq!(PAGING.requested(okx_plan("79m"), 500), PAGING.max_candles);
        assert_eq!(PAGING.requested(okx_plan("1h"), 500), 500);
        assert_eq!(PAGING.requested(okx_plan("22m"), 500), 501 * 22);
    }
}
