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
/// them and the language or time zone changes how they read.
#[derive(Default)]
struct Ahead {
    after: Option<(i64, Calendar)>,
    opens: Vec<i64>,
}

impl Ahead {
    /// The first `count` open times after the bar that opens at `newest`.
    fn opens(&mut self, newest: i64, calendar: Calendar, count: usize) -> &[i64] {
        if self.after != Some((newest, calendar)) {
            self.after = Some((newest, calendar));
            self.opens.clear();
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
    zone: u64,
    language: Locale,
}

/// A zoom and a font size, which the choice of labels depends on besides the bars.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Zoom {
    slot_width: u32,
    font_size: u32,
}

/// The selections kept: a zoom gesture passes through many, and one chart is seen at a few.
const KEPT_SELECTIONS: usize = 6;

/// Slots past the newest bar are weighed in steps of this many: as many as the plot is wide or
/// more, so a pan weighs nothing again and the labels do not change under it.
const AHEAD_STEP: usize = 256;

impl ChartCard {
    /// The labels across `plot` as `view` frames `bars`, with their grid lines: one chart-wide
    /// list so the grid, the labels and the axis never disagree. They run on past the newest bar
    /// where the series has a `calendar`.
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
        let (start, end, slot_width) = (view.start, view.end, view.slot_width);
        if bars.is_empty() || start >= end || end > bars.len() || slot_width <= 0.0 {
            return Vec::new();
        }
        let slots = plot.width().max(0.0) / slot_width;
        let ahead = if calendar.is_some() && slots.is_finite() {
            (slots.ceil() as usize).max(1).next_multiple_of(AHEAD_STEP)
        } else {
            0
        };
        let cadence = cadence_of(self.timeframe, bars);
        let mut cache = lock(&self.time_axis);
        cache.weigh(bars, ahead, calendar, cadence, grid);
        let zoom = Zoom {
            slot_width: slot_width.to_bits(),
            font_size: style.time_size.to_bits(),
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
            let across = (slots - view.lead).ceil().max(0.0) as usize;
            start.saturating_add(across).max(end).min(axis.len())
        } else {
            end
        };
        axis.labels(&selection, start, until - 1, &cache.months)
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
    /// Weighs `bars` and the `ahead` slots after them unless they are the ones weighed last time.
    fn weigh(
        &mut self,
        bars: &[Kline],
        ahead: usize,
        calendar: Option<Calendar>,
        cadence: Cadence,
        grid: Grid,
    ) {
        let stamp = Stamp {
            len: bars.len(),
            first: bars.first().map(|bar| bar.open_time),
            last: bars.last().map(|bar| bar.open_time),
            ahead,
            calendar,
            cadence,
            grid,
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
            &local_seconds(opens, by_the_day, grid),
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
        let chosen = axis.select(slot_width, font_size, &self.months, &mut measure);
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
/// them by. Daily and longer candles are read as the date they trade on, at midnight UTC (a
/// currency pair's opens the evening before it). The offset is asked once an hour, not once a bar:
/// it only changes between hours.
fn local_seconds(opens: impl Iterator<Item = i64>, by_the_day: bool, grid: Grid) -> Vec<i64> {
    let mut offset = 0;
    let mut asked_in = i64::MIN;
    opens
        .map(|open| {
            if by_the_day {
                return grid.dated_ms(open).div_euclid(1_000);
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
}
