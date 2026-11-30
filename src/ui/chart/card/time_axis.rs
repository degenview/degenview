//! The time axis of a chart card: which bars carry a label and a vertical grid line, what the
//! labels say and which are bold.
//!
//! The rules are `degenview_chart_core::axis::time`'s (TradingView's, ported). This keeps what they
//! are worked out from between frames: the bars weighed once per set of bars, and the labels
//! picked once per zoom.

use super::*;
use crate::i18n::{self, Locale};
use crate::model::timezone;
use degenview_chart_core::axis::time::{Cadence, Selection, TimeAxis};
use degenview_market_core::TimeUnit;
use degenview_market_core::lock::lock;
use degenview_market_core::market::bucket::Grid;

/// A label to draw: the shown bar it stands on, what it says, and whether it is bold.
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
}

/// What the weights depend on: when it changes, the bars are weighed again.
#[derive(Clone, PartialEq, Eq)]
struct Stamp {
    len: usize,
    first: Option<i64>,
    last: Option<i64>,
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

impl ChartCard {
    /// The labels of the bars `start..end` of `bars`, with their grid lines: one chart-wide list so
    /// the grid, the labels and the axis never disagree.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn time_labels(
        &self,
        painter: &egui::Painter,
        style: &CanvasStyle,
        bars: &[Kline],
        start: usize,
        end: usize,
        slot_width: f32,
        grid: Grid,
    ) -> Vec<TimeLabel> {
        if bars.is_empty() || start >= end || end > bars.len() {
            return Vec::new();
        }
        let cadence = cadence_of(self.timeframe, bars);
        let mut cache = lock(&self.time_axis);
        cache.weigh(bars, cadence, grid);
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
        axis.labels(&selection, start, end - 1, &cache.months)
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
    /// Weighs `bars` unless they are the ones weighed last time.
    fn weigh(&mut self, bars: &[Kline], cadence: Cadence, grid: Grid) {
        let stamp = Stamp {
            len: bars.len(),
            first: bars.first().map(|bar| bar.open_time),
            last: bars.last().map(|bar| bar.open_time),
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
        let calendar = matches!(cadence, Cadence::Days | Cadence::Weeks | Cadence::Months);
        self.axis = Some(TimeAxis::new(&local_seconds(bars, calendar, grid), cadence));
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

/// The bars' open times in seconds, moved into the chart's time zone: what a calendar reads them
/// by. Daily and longer candles are read as the date they trade on, at midnight UTC (a currency
/// pair's opens the evening before it). The offset is asked once an hour, not once a bar: it only
/// changes between hours.
fn local_seconds(bars: &[Kline], calendar: bool, grid: Grid) -> Vec<i64> {
    let mut offset = 0;
    let mut asked_in = i64::MIN;
    bars.iter()
        .map(|bar| {
            if calendar {
                return grid.trading_date_ms(bar.open_time).div_euclid(1_000);
            }
            let seconds = bar.open_time.div_euclid(1_000);
            let hour = bar.open_time.div_euclid(3_600_000);
            if hour != asked_in {
                asked_in = hour;
                offset = timezone::effective_offset_secs(bar.open_time);
            }
            seconds + offset
        })
        .collect()
}
