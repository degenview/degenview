//! Which readings each candle of a chart is made of: one rule for every candle, open or closed.
//!
//! A candle is made of the finest readings that cover it, and never of two spacings: the series
//! is cut where its candles are, at fixed points, into a stretch of five-minute readings (the
//! newest), a stretch of hourly ones, and the coarse readings (daily for a chart of days) before
//! them. A spacing makes candles only if the longest of them fits in one window of its grid
//! (`fits`: five-minute readings for candles of up to six days, hourly ones for up to eleven
//! weeks; a week reads hourly, a quarter daily). A stretch begins at the first candle that starts
//! inside the two newest windows of its spacing's grid (`region_start`), so the cut does not move
//! with the clock but only when a new window begins, and because a candle fits in a window the one
//! that is open began after the cut: its spacing never changes while it is open. A closed candle
//! keeps it for at least the window less its own length (about five days for a day of five-minute
//! readings, about eleven weeks for a week of hourly ones), through a restart of the app. The cut
//! falls on a candle's start, so the candle before it ends on a reading of the coarser spacing and
//! the one after it begins from there.
//!
//! A stretch whose readings cannot be read leaves its candles to the next coarser one, whole.
//!
//! The open candle also closes on the newest five-minute reading (`CryptoCap::push_newest`), so
//! a candle of hours or days shows the figure of now; only that reading is added.

use super::interval::{Interval, Window};
use degenview_market_core::Timeframe;
use degenview_market_core::market::bucket::{bucket_start_ms, next_bucket_start_ms};

/// The readings of one spacing a series takes: those after `after_ms` and up to `until_ms`.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Span {
    pub interval: Interval,
    pub after_ms: i64,
    pub until_ms: i64,
    /// The windows that hold them, asked for from where the chart begins.
    pub windows: Vec<Window>,
}

impl Span {
    fn new(interval: Interval, after_ms: i64, until_ms: i64, from_ms: i64, to_ms: i64) -> Self {
        let first = after_ms.max(from_ms);
        let last = until_ms.min(to_ms).max(first);
        Self {
            interval,
            after_ms,
            until_ms,
            windows: interval.windows(first, last),
        }
    }

    /// Whether a reading at `time_ms` is one of this span's.
    pub fn takes(&self, time_ms: i64) -> bool {
        time_ms > self.after_ms && time_ms <= self.until_ms
    }

    /// This span with `finer`'s stretch added to its own: what to read when the finer one could
    /// not be.
    pub fn absorbing(&self, finer: &Span, from_ms: i64, to_ms: i64) -> Self {
        Self::new(self.interval, self.after_ms, finer.until_ms, from_ms, to_ms)
    }
}

/// Where the stretch of `interval`'s readings begins, before it is moved to a candle's start: the
/// start of the window before the one that holds `now_ms`. It moves only when a window begins.
pub(super) fn region_start(interval: Interval, now_ms: i64) -> i64 {
    (now_ms.div_euclid(interval.window_ms()) - 1) * interval.window_ms()
}

/// The longest a candle of `timeframe` is: a month is 31 days, a quarter 92 and a year 366, where
/// `nominal_ms` counts 30, 91 and 365.
fn longest_candle_ms(timeframe: Timeframe) -> i64 {
    let nominal = timeframe.nominal_ms();
    nominal + nominal / 30
}

/// Whether a stretch of `interval`'s readings can make candles of `timeframe`: the longest of
/// them fits in one window of its grid. Then a candle that is open began no earlier than the
/// stretch does, whatever the clock says, and its spacing never changes while it is open; a longer
/// candle would be left behind by the stretch each time a window began.
fn fits(interval: Interval, timeframe: Timeframe) -> bool {
    longest_candle_ms(timeframe) <= interval.window_ms()
}

/// The first candle start of `timeframe` at or after `time_ms`.
fn candle_start_from(timeframe: Timeframe, time_ms: i64) -> i64 {
    let start = bucket_start_ms(timeframe, time_ms);
    if start == time_ms {
        start
    } else {
        next_bucket_start_ms(timeframe, start)
    }
}

/// The readings the candles of `timeframe` from `from_ms` to `to_ms` are made of, oldest first.
/// The cuts are those of `now_ms`, so a page that ends before it has the same candles.
/// `coarse` is the coarsest spacing that divides the candles; every finer spacing takes the newest
/// stretch it can, and a stretch that begins before `from_ms` is not asked for.
pub(super) fn plan(
    coarse: Interval,
    timeframe: Timeframe,
    from_ms: i64,
    to_ms: i64,
    now_ms: i64,
) -> Vec<Span> {
    let levels: Vec<Interval> = Interval::ALL
        .into_iter()
        .filter(|interval| {
            *interval == coarse
                || (interval.spacing_ms() < coarse.spacing_ms() && fits(*interval, timeframe))
        })
        .collect();
    let mut starts = vec![i64::MIN];
    for finer in &levels[1..] {
        let start = candle_start_from(timeframe, region_start(*finer, now_ms));
        starts.push(start.max(*starts.last().unwrap_or(&i64::MIN)));
    }
    levels
        .iter()
        .enumerate()
        .filter_map(|(index, interval)| {
            let until = starts.get(index + 1).copied().unwrap_or(i64::MAX);
            // A stretch that begins after the end holds no reading wanted, and one that ends
            // before the chart begins none of its candles.
            (until > from_ms && starts[index] < to_ms)
                .then(|| Span::new(*interval, starts[index], until, from_ms, to_ms))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400_000;
    const NOW: i64 = 1_795_245_000_000;

    fn tf(text: &str) -> Timeframe {
        Timeframe::parse(text).unwrap()
    }

    fn intervals(spans: &[Span]) -> Vec<Interval> {
        spans.iter().map(|span| span.interval).collect()
    }

    #[test]
    fn a_chart_of_days_has_five_minutes_then_hours_then_days() {
        let spans = plan(Interval::Day1, tf("1D"), NOW - 400 * DAY, NOW, NOW);
        assert_eq!(
            intervals(&spans),
            [Interval::Day1, Interval::Hour1, Interval::Minutes5]
        );
        // The stretches meet on the start of a day, and the newest runs to the end of time.
        for pair in spans.windows(2) {
            assert_eq!(pair[0].until_ms, pair[1].after_ms);
            assert_eq!(pair[1].after_ms.rem_euclid(DAY), 0);
        }
        assert_eq!(spans[0].after_ms, i64::MIN);
        assert_eq!(spans[2].until_ms, i64::MAX);
        // Five-minute readings go back a window or two, hourly ones a few months.
        let fine = &spans[2];
        assert!(NOW - fine.after_ms > 6 * DAY && NOW - fine.after_ms < 16 * DAY);
        let hourly = &spans[1];
        assert!(NOW - hourly.after_ms > 80 * DAY && NOW - hourly.after_ms < 170 * DAY);
        assert!(fine.windows.len() <= 2 && hourly.windows.len() <= 2);
    }

    #[test]
    fn a_chart_of_hours_never_reads_days_and_one_of_five_minutes_only_five_minutes() {
        let spans = plan(
            Interval::Hour1,
            tf("4h"),
            NOW - 500 * 4 * 3_600_000,
            NOW,
            NOW,
        );
        assert_eq!(intervals(&spans), [Interval::Hour1, Interval::Minutes5]);
        let spans = plan(Interval::Minutes5, tf("15m"), NOW - 500 * 900_000, NOW, NOW);
        assert_eq!(intervals(&spans), [Interval::Minutes5]);
        assert_eq!((spans[0].after_ms, spans[0].until_ms), (i64::MIN, i64::MAX));
    }

    #[test]
    fn a_stretch_that_ends_before_the_chart_begins_is_not_asked_for() {
        let spans = plan(Interval::Day1, tf("1D"), NOW - 2 * DAY, NOW, NOW);
        assert_eq!(intervals(&spans), [Interval::Minutes5]);
        assert!(spans[0].windows.len() <= 2);
        let spans = plan(Interval::Day1, tf("1D"), NOW - 30 * DAY, NOW, NOW);
        assert_eq!(intervals(&spans), [Interval::Hour1, Interval::Minutes5]);
    }

    #[test]
    fn the_cuts_move_only_when_a_window_begins_and_a_candle_keeps_its_spacing_a_window_at_least() {
        let from = NOW - 400 * DAY;
        let cuts = |now: i64| {
            let spans = plan(Interval::Day1, tf("1D"), from, now, now);
            (spans[1].after_ms, spans[2].after_ms)
        };
        let window = Interval::Minutes5.window_ms();
        let mut last = cuts(NOW);
        let mut moves = 0;
        // Every ten minutes for a month: the cut of the five-minute stretch moves a few times, a
        // window apart, never back, and the hourly one not at all.
        for minute in (0..30 * 24 * 60).step_by(10) {
            let now = NOW + minute * 60_000;
            let at = cuts(now);
            assert!(at.0 >= last.0 && at.1 >= last.1);
            if at.1 != last.1 {
                moves += 1;
                // A window, as far as the cut is moved to the start of a day.
                assert!((window - DAY..=window + DAY).contains(&(at.1 - last.1)));
            }
            last = at;
        }
        assert!((4..=5).contains(&moves), "{moves}");
        assert_eq!(cuts(NOW + 29 * DAY).0, cuts(NOW).0);
    }

    #[test]
    fn a_candle_closed_stays_in_its_stretch_for_a_window_or_more() {
        // A day that closed at `closed`: the first moment its start leaves the five-minute stretch.
        for offset_days in 0..40 {
            let day = (NOW - NOW.rem_euclid(DAY)) + offset_days * DAY;
            let mut now = day + DAY;
            while plan(Interval::Day1, tf("1D"), day - DAY, now, now)
                .iter()
                .find(|span| span.interval == Interval::Minutes5)
                .is_some_and(|span| span.after_ms <= day)
            {
                now += 3_600_000;
            }
            assert!(
                now - (day + DAY) >= Interval::Minutes5.window_ms() - DAY,
                "{offset_days}"
            );
        }
    }

    /// The spacing the candle that opens at `open_ms` is read at, as `plan` has it at `now_ms`.
    fn spacing_of(timeframe: Timeframe, coarse: Interval, open_ms: i64, now_ms: i64) -> Interval {
        plan(coarse, timeframe, open_ms - DAY, now_ms, now_ms)
            .iter()
            .find(|span| span.takes(open_ms + 1))
            .map(|span| span.interval)
            .expect("a span reads it")
    }

    /// Walk the clock for a hundred days or a year: the spacing of a candle never changes while it is open, and
    /// once it has closed it keeps it for at least the stretch's window less the candle's length.
    #[test]
    fn no_candle_changes_its_spacing_while_open_and_a_closed_one_keeps_it_for_a_window_less_its_length()
     {
        for text in [
            "1D", "2D", "4h", "12h", "1W", "2W", "1M", "2M", "3M", "6M", "12M",
        ] {
            let timeframe = tf(text);
            let coarse = Interval::for_timeframe(timeframe).unwrap();
            // Sixteen looks at every candle, and one at least in each half hour.
            let step = (timeframe.nominal_ms() / 16).max(30 * 60_000);
            let longest = timeframe.nominal_ms() + timeframe.nominal_ms() / 30;
            // The candles seen lately: where they open, how they were read, and whether it changed.
            let mut seen: Vec<(i64, Interval)> = Vec::new();
            let mut now = NOW;
            // Long enough for several windows to begin: of five minutes, a hundred days; of hours,
            // a year.
            let horizon = if timeframe.nominal_ms() <= 3 * DAY {
                100 * DAY
            } else {
                400 * DAY
            };
            while now < NOW + horizon {
                let open = bucket_start_ms(timeframe, now);
                let spacing = spacing_of(timeframe, coarse, open, now);
                match seen.iter().find(|(start, _)| *start == open) {
                    Some((_, first)) => assert_eq!(
                        *first, spacing,
                        "{text}: the candle opened at {open} changed while open, at {now}"
                    ),
                    None => seen.push((open, spacing)),
                }
                for (start, was) in &mut seen {
                    if *start == open {
                        continue;
                    }
                    let now_spacing = spacing_of(timeframe, coarse, *start, now);
                    if now_spacing != *was {
                        let closed = next_bucket_start_ms(timeframe, *start);
                        let promised = (was.window_ms() - longest).max(0);
                        assert!(
                            now - closed >= promised,
                            "{text}: the candle at {start} kept {was:?} only {} ms after closing",
                            now - closed
                        );
                        *was = now_spacing;
                    }
                }
                // What is read at a coarser spacing is no longer watched.
                seen.retain(|(start, was)| {
                    *start == open || *was != Interval::Day1 && now - *start < 2 * was.window_ms()
                });
                now += step;
            }
        }
    }

    #[test]
    fn a_candle_that_began_before_a_stretch_could_reach_it_is_the_coarse_ones() {
        // The open year began long before the newest hourly readings: it is read in days, whole.
        let spans = plan(Interval::Day1, tf("1Y"), NOW - 3 * 366 * DAY, NOW, NOW);
        assert_eq!(intervals(&spans), [Interval::Day1]);
        assert!(spans[0].windows.len() <= 4 && spans[0].until_ms > NOW);
    }

    #[test]
    fn a_failed_stretch_is_the_next_coarser_ones_to_read_whole() {
        let spans = plan(Interval::Day1, tf("1D"), NOW - 400 * DAY, NOW, NOW);
        let wider = spans[1].absorbing(&spans[2], NOW - 400 * DAY, NOW);
        assert_eq!(wider.interval, Interval::Hour1);
        assert_eq!(
            (wider.after_ms, wider.until_ms),
            (spans[1].after_ms, i64::MAX)
        );
        assert!(wider.takes(NOW) && !wider.takes(spans[1].after_ms));
    }
}
