//! The time axis of a chart card: which bars carry a label and a vertical grid line, what the
//! labels say and which are bold.
//!
//! The rules are `degenview_chart_core::axis::time`'s (TradingView's, ported). This keeps what they
//! are worked out from between frames: the bars weighed once per set of bars, and the labels
//! picked once per zoom.
//!
//! As on TradingView, the axis does not end at the newest bar: the empty slots past it carry the
//! times of the bars still to come, by the series' own calendar, and take part in the choice of
//! labels like any bar. A series without a calendar (`ChartCard::bar_calendar`: a price-based
//! chart, a line chart, Oanda and its weekend closure) has no times to come that could be named,
//! so its axis does end there.

use super::*;
use crate::i18n::{self, Locale};
use crate::model::TimeFormat;
use crate::model::chart::viewport::BarWidths;
use crate::model::timezone;
use degenview_chart_core::axis::time::{Cadence, Selection, TimeAxis};
use degenview_market_core::TimeUnit;
use degenview_market_core::lock::lock;
use degenview_market_core::market::bucket::{Calendar, Grid};

/// A label to draw: the slot it stands on, counted from the first bar shown, what it says, and whether it is bold.
pub(super) struct TimeLabel {
    pub(super) index: usize,
    pub(super) text: String,
    pub(super) bold: bool,
}

/// The weighed bars and the labels chosen at the zooms seen lately.
#[derive(Default)]
pub(super) struct TimeAxisCache {
    stamp: Option<Stamp>,
    axis: Option<TimeAxis>,
    months: Vec<String>,
    selections: Vec<(Zoom, Selection)>,
    ahead: Ahead,
}

/// The open times of the bars to come after one bar, kept while the zoom asks for more or fewer of
/// them, while the language or time zone changes how they read, and as candles open on them.
#[derive(Default)]
struct Ahead {
    after: Option<(i64, Calendar)>,
    opens: Vec<i64>,
}

impl Ahead {
    /// The first `count` open times after the bar that opens at `newest`.
    fn opens(&mut self, newest: i64, calendar: Calendar, count: usize) -> &[i64] {
        if self.after != Some((newest, calendar)) {
            // A candle that opens at one of the times projected leaves those after it as they
            // were, so a live chart works out one new time a candle and not all of them.
            let passed = match self.after {
                Some((_, kept)) if kept == calendar => self.opens.binary_search(&newest).ok(),
                _ => None,
            };
            match passed {
                Some(index) => drop(self.opens.drain(..=index)),
                None => self.opens.clear(),
            }
            self.after = Some((newest, calendar));
        }
        let known = self.opens.len();
        self.opens
            .extend((known + 1..=count).map(|step| calendar.after(newest, step as f64)));
        &self.opens[..count]
    }
}

/// What the weights depend on: when it changes, the bars are weighed again.
#[derive(Clone, PartialEq, Eq)]
struct Stamp {
    len: usize,
    first: Option<i64>,
    last: Option<i64>,
    /// Slots weighed past the newest bar, and the calendar their times come from.
    ahead: usize,
    calendar: Option<Calendar>,
    cadence: Cadence,
    grid: Grid,
    timeframe: Option<Timeframe>,
    zone: u64,
    language: Locale,
}

/// What the choice of labels depends on besides the bars: the zoom, the font size and the clock.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Zoom {
    slot_width: u32,
    font_size: u32,
    /// The clock the labels were measured with. A wider clock needs a new choice.
    clock: TimeFormat,
}

/// The selections kept: a zoom gesture passes through many, and one chart is seen at a few.
const KEPT_SELECTIONS: usize = 6;

/// Slots past the newest bar are weighed in steps of this many, at least one step: as many as are
/// on screen or more, so a pan weighs nothing again and the labels do not change under it until
/// more than a step of empty slots is in view.
const AHEAD_STEP: usize = 256;

impl ChartCard {
    /// The labels across `plot` as `view` frames `bars`, with their grid lines: one chart-wide
    /// list so the grid, the labels and the axis never disagree. They run on past the newest bar
    /// where the series has a `calendar`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn time_labels(
        &self,
        painter: &egui::Painter,
        style: &CanvasStyle,
        bars: &[Kline],
        view: &View,
        plot: Rect,
        calendar: Option<Calendar>,
        grid: Grid,
    ) -> Vec<TimeLabel> {
        // Uneven slots space the labels by the narrowest a bar can be, so none overlap.
        let slot_width = match view.widths {
            None => view.slot_width,
            Some(_) => view.slot_width * BarWidths::narrowest() as f32,
        };
        let (start, end) = (view.start, view.end);
        if bars.is_empty() || start >= end || end > bars.len() || slot_width <= 0.0 {
            return Vec::new();
        }
        let slots = plot.width().max(0.0) / slot_width;
        // Over uneven slots more bars may fit than that; the list below only has to reach the plot.
        if !slots.is_finite() {
            return Vec::new();
        }
        // Slots from `start` that reach the plot, and those of them past the newest bar: none
        // while the chart is scrolled back into history.
        let across = (slots - view.lead).ceil().max(0.0) as usize;
        let empty = if end == bars.len() {
            across.saturating_sub(end - start)
        } else {
            0
        };
        let ahead = if calendar.is_some() {
            empty.max(1).next_multiple_of(AHEAD_STEP)
        } else {
            0
        };
        let cadence = cadence_of(self.timeframe, bars);
        let mut cache = lock(&self.time_axis);
        let dates = (grid, self.timeframe);
        cache.weigh(bars, ahead, calendar, cadence, dates);
        let format = moment_format::active().time;
        let zoom = Zoom {
            slot_width: slot_width.to_bits(),
            font_size: style.time_size.to_bits(),
            clock: format,
        };
        let selection = cache.selection(zoom, slot_width, style.time_size, |text| {
            painter
                .layout_no_wrap(text.to_owned(), style.time_font(), style.text_color)
                .size()
                .x
        });
        let Some(axis) = cache.axis.as_ref() else {
            return Vec::new();
        };
        // One past the last slot to label: the plot's right edge when the newest bar is on screen.
        let until = if end == bars.len() {
            start.saturating_add(across).max(end).min(axis.len())
        } else {
            end
        };
        let clock = move |hour, minute, second| format.format(hour, minute, second);
        axis.labels(&selection, start, until - 1, &cache.months, &clock)
            .into_iter()
            .map(|label| TimeLabel {
                index: label.index - start,
                text: label.text,
                bold: label.bold,
            })
            .collect()
    }
}

impl TimeAxisCache {
    /// How many times past the newest bar have been worked out.
    #[cfg(test)]
    pub(super) fn projected(&self) -> usize {
        self.ahead.opens.len()
    }

    /// Weighs `bars` and the `ahead` slots after them unless they are the ones weighed last time.
    fn weigh(
        &mut self,
        bars: &[Kline],
        ahead: usize,
        calendar: Option<Calendar>,
        cadence: Cadence,
        (grid, timeframe): (Grid, Option<Timeframe>),
    ) {
        let stamp = Stamp {
            len: bars.len(),
            first: bars.first().map(|bar| bar.open_time),
            last: bars.last().map(|bar| bar.open_time),
            ahead,
            calendar,
            cadence,
            grid,
            timeframe,
            zone: timezone::revision(),
            language: i18n::current(),
        };
        if self.stamp.as_ref() == Some(&stamp) && self.axis.is_some() {
            return;
        }
        if self
            .stamp
            .as_ref()
            .is_none_or(|old| old.language != stamp.language)
        {
            self.months = (1..=12).map(i18n::datetime::month_short).collect();
        }
        let by_the_day = matches!(cadence, Cadence::Days | Cadence::Weeks | Cadence::Months);
        let coming = match (bars.last(), calendar) {
            (Some(newest), Some(calendar)) => self.ahead.opens(newest.open_time, calendar, ahead),
            _ => &[],
        };
        let opens = bars
            .iter()
            .map(|bar| bar.open_time)
            .chain(coming.iter().copied());
        self.axis = Some(TimeAxis::new(
            &local_seconds(opens, by_the_day, grid, timeframe),
            cadence,
        ));
        self.selections.clear();
        self.stamp = Some(stamp);
    }

    /// The bars labelled at `zoom`, chosen once and kept.
    fn selection(
        &mut self,
        zoom: Zoom,
        slot_width: f32,
        font_size: f32,
        mut measure: impl FnMut(&str) -> f32,
    ) -> Selection {
        if let Some((_, kept)) = self.selections.iter().find(|(seen, _)| *seen == zoom) {
            return kept.clone();
        }
        let Some(axis) = self.axis.as_ref() else {
            return Selection::default();
        };
        let format = zoom.clock;
        let clock = move |hour, minute, second| format.format(hour, minute, second);
        let chosen = axis.select(slot_width, font_size, &self.months, &mut measure, &clock);
        if self.selections.len() == KEPT_SELECTIONS {
            self.selections.remove(0);
        }
        self.selections.push((zoom, chosen.clone()));
        chosen
    }
}

/// How big a candle is: the timeframe's unit, or what the bars' spacing says when the chart has none.
fn cadence_of(timeframe: Option<Timeframe>, bars: &[Kline]) -> Cadence {
    if let Some(timeframe) = timeframe {
        return match timeframe.unit() {
            TimeUnit::Second => Cadence::Seconds,
            TimeUnit::Minute => Cadence::Minutes,
            TimeUnit::Hour => Cadence::Hours,
            TimeUnit::Day => Cadence::Days,
            TimeUnit::Week => Cadence::Weeks,
            TimeUnit::Month => Cadence::Months,
        };
    }
    let gap = bars
        .windows(2)
        .map(|pair| pair[1].open_time - pair[0].open_time)
        .filter(|gap| *gap > 0)
        .min()
        .unwrap_or(60_000);
    const MINUTE: i64 = 60_000;
    match gap {
        gap if gap < MINUTE => Cadence::Seconds,
        gap if gap < 60 * MINUTE => Cadence::Minutes,
        gap if gap < 24 * 60 * MINUTE => Cadence::Hours,
        gap if gap < 7 * 24 * 60 * MINUTE => Cadence::Days,
        gap if gap < 28 * 24 * 60 * MINUTE => Cadence::Weeks,
        _ => Cadence::Months,
    }
}

/// The slots' open times (ms) in seconds, moved into the chart's time zone: what a calendar reads
/// them by. Daily and longer candles are read as the date they are called by, at midnight UTC: the
/// one [`Calendar::trading_date`] gives the crosshair. Bars of no known timeframe that are a day or
/// more apart are read as the date they trade on. The offset is asked once an hour, not once a bar:
/// it only changes between hours.
fn local_seconds(
    opens: impl Iterator<Item = i64>,
    by_the_day: bool,
    grid: Grid,
    timeframe: Option<Timeframe>,
) -> Vec<i64> {
    let calendar = timeframe.map(|timeframe| Calendar { grid, timeframe });
    let mut offset = 0;
    let mut asked_in = i64::MIN;
    opens
        .map(|open| {
            if by_the_day {
                return calendar
                    .and_then(|calendar| calendar.trading_date(open))
                    .map_or_else(|| grid.dated_ms(open).div_euclid(1_000), |day| day * 86_400);
            }
            let seconds = open.div_euclid(1_000);
            let hour = open.div_euclid(3_600_000);
            if hour != asked_in {
                asked_in = hour;
                offset = timezone::effective_offset_secs(open);
            }
            seconds + offset
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::market::bucket::Grid;

    /// The axis and the crosshair call a bar by the same date.
    #[test]
    fn a_stocks_week_that_opens_on_a_holiday_is_read_by_its_first_session() {
        // Monday 2026-09-07 is Labor Day, the stamp of its week.
        let stamp = 1_788_739_200_000;
        let read = |timeframe| {
            local_seconds([stamp].into_iter(), true, Grid::UsEquities, timeframe)[0] * 1_000
        };
        let tuesday = stamp + 86_400_000;
        assert_eq!(read(Some(Timeframe::WEEK_1)), tuesday);
        assert_eq!(read(None), stamp);
    }

    #[test]
    fn the_times_to_come_are_kept_until_the_newest_bar_or_the_calendar_changes() {
        let hourly = Calendar {
            grid: Grid::Utc,
            timeframe: Timeframe::HOUR_1,
        };
        let hour = 3_600_000;
        let mut ahead = Ahead::default();
        assert_eq!(ahead.opens(0, hourly, 2), [hour, 2 * hour]);
        assert_eq!(ahead.opens(0, hourly, 3), [hour, 2 * hour, 3 * hour]);
        // A narrower plot asks for fewer and drops none.
        assert_eq!(ahead.opens(0, hourly, 1), [hour]);
        assert_eq!(ahead.opens.len(), 3);
        assert_eq!(ahead.opens(hour, hourly, 2), [2 * hour, 3 * hour]);
        let daily = Calendar {
            timeframe: Timeframe::DAY_1,
            ..hourly
        };
        assert_eq!(ahead.opens(0, daily, 1), [24 * hour]);
    }

    /// As candles open on the times projected, the ones left are kept, and they are what a fresh
    /// projection from the new candle would give: across nights, weekends, holidays, half days and
    /// clock changes.
    #[test]
    fn a_new_candle_keeps_the_times_still_to_come() {
        // Wednesday 2026-11-25, before Thanksgiving and a half day: New York midnight and 09:30.
        let (midnight, open) = (1_795_582_800_000, 1_795_617_000_000);
        for (grid, timeframe, from) in [
            (Grid::UsEquities, Timeframe::MINUTE_30, open),
            (Grid::UsEquities, Timeframe::HOUR_4, open),
            (Grid::UsEquities, Timeframe::DAY_1, midnight),
            (
                Grid::UsEquities,
                Timeframe::WEEK_1,
                midnight - 2 * 86_400_000,
            ),
            (Grid::Utc, Timeframe::HOUR_4, 1_795_564_800_000),
            // 17:00 New York, where a currency pair's day opens.
            (Grid::Forex, Timeframe::HOUR_4, open + 27_000_000),
            (Grid::Forex, Timeframe::DAY_1, open + 27_000_000),
        ] {
            let calendar = Calendar { grid, timeframe };
            let mut kept = Ahead::default();
            let mut newest = from;
            kept.opens(newest, calendar, 600);
            for rolled in 1..500 {
                newest = calendar.after(newest, 1.0);
                // Asking for fewer shows what was kept: nothing is worked out again.
                kept.opens(newest, calendar, 1);
                assert_eq!(kept.opens.len(), 600 - rolled, "{timeframe:?} {rolled}");
                let fresh: Vec<i64> = (1..=100)
                    .map(|step| calendar.after(newest, f64::from(step)))
                    .collect();
                assert_eq!(
                    kept.opens[..100.min(kept.opens.len())],
                    fresh[..100.min(kept.opens.len())],
                    "{timeframe:?} {rolled}"
                );
            }
        }
    }
}
