//! The visible-range and session volume profile indicators: their settings, which candles they
//! read and where their sessions fall. The histogram itself is [`crate::model::forecast::volume_profile`],
//! the engine of the profile drawings. Pure: nothing here fetches or draws.

#[cfg(test)]
mod tests;

use crate::model::forecast::style::ProfileVolume;
use crate::model::forecast::volume_profile::{self, MAX_ROWS, Profile, RowSize};
use degenview_market_core::{Kline, Timeframe};
use serde::{Deserialize, Serialize};

/// The most lower-timeframe candles a profile asks for, TradingView's own limit: the finest length
/// that holds fewer over the range is the one read.
pub const MAX_INTRABARS: i64 = 5_000;

/// The lengths a profile is refined with, finest first.
const INTRABARS: [Timeframe; 5] = [
    Timeframe::MINUTE_1,
    Timeframe::MINUTE_5,
    Timeframe::MINUTE_15,
    Timeframe::MINUTE_30,
    Timeframe::HOUR_1,
];

/// What a profile indicator is computed and drawn with.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProfileSettings {
    pub rows: u16,
    pub volume: ProfileVolume,
    /// Percent of the volume the value area holds.
    pub value_area: u8,
    /// How wide the longest bar is, in percent of the plot (visible range) or of its session.
    pub width: u8,
    /// Draw the point of control.
    pub poc: bool,
    /// Draw the value area's high and low.
    pub value_area_lines: bool,
}

impl ProfileSettings {
    pub const MIN_WIDTH: u8 = 5;
    pub const MAX_WIDTH: u8 = 100;

    /// The visible range profile grows from the plot's right edge, over the newest candles, so it
    /// is narrower than a session's.
    pub fn visible() -> Self {
        Self {
            rows: 24,
            volume: ProfileVolume::UpDown,
            value_area: 70,
            width: 30,
            poc: true,
            value_area_lines: true,
        }
    }

    pub fn session() -> Self {
        Self {
            width: 70,
            ..Self::visible()
        }
    }

    pub fn sanitized(self) -> Self {
        Self {
            rows: self.rows.clamp(1, MAX_ROWS as u16),
            value_area: self.value_area.min(100),
            width: self.width.clamp(Self::MIN_WIDTH, Self::MAX_WIDTH),
            ..self
        }
    }

    /// The profile of all of `bars`.
    pub fn profile(self, bars: &[Kline]) -> Option<Profile> {
        let settings = self.sanitized();
        volume_profile::profile(
            bars,
            0,
            bars.len().checked_sub(1)?,
            RowSize::Count(u32::from(settings.rows)),
            f64::from(settings.value_area) / 100.0,
        )
    }
}

/// The lower-timeframe length to read `span_ms` of a chart of `chart_ms` bars in: the finest that
/// is shorter than the chart's and stays under [`MAX_INTRABARS`]. `None` leaves the chart's bars.
pub fn intrabar_timeframe(chart_ms: i64, span_ms: i64) -> Option<Timeframe> {
    INTRABARS.into_iter().find(|timeframe| {
        let length = timeframe.nominal_ms();
        length < chart_ms && span_ms / length < MAX_INTRABARS
    })
}

/// The runs of bars of one trading day each that hold any of the bars `first..=last`, whole: a
/// session cut by the view's edge is profiled from all of its bars. `day_of` names a bar's day.
pub fn sessions(
    bars: &[Kline],
    first: usize,
    last: usize,
    day_of: impl Fn(&Kline) -> i64,
) -> Vec<(usize, usize)> {
    if first > last || first >= bars.len() {
        return Vec::new();
    }
    let last = last.min(bars.len() - 1);
    let mut start = first;
    while start > 0 && day_of(&bars[start - 1]) == day_of(&bars[start]) {
        start -= 1;
    }
    let mut runs = Vec::new();
    while start <= last {
        let day = day_of(&bars[start]);
        let mut end = start;
        while end + 1 < bars.len() && day_of(&bars[end + 1]) == day {
            end += 1;
        }
        runs.push((start, end));
        start = end + 1;
    }
    runs
}

/// The candles a profile of the chart bars `range` reads: the intrabars over the same time when
/// they cover it from its first bar to its last, else the chart's own candles of that time.
pub fn source_candles<'a>(
    range: &[Kline],
    candles: &'a [Kline],
    intrabars: &'a [Kline],
) -> &'a [Kline] {
    let (Some(first), Some(last)) = (range.first(), range.last()) else {
        return &[];
    };
    let (from, to) = (first.open_time, last.close_time);
    let chart_length = first.close_time - first.open_time + 1;
    let covered = intrabars
        .first()
        .is_some_and(|bar| bar.open_time < from + chart_length)
        && intrabars
            .last()
            .is_some_and(|bar| bar.open_time >= last.open_time - chart_length);
    let source = if covered { intrabars } else { candles };
    let start = source.partition_point(|bar| bar.open_time < from);
    let end = source.partition_point(|bar| bar.open_time <= to);
    &source[start..end.max(start)]
}
