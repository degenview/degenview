//! Linked charts: how one chart's horizontal navigation carries over to the others of its
//! workspace.
//!
//! Nothing here keeps a viewport. A chart's [`HorizontalViewport`] stays the one description of
//! what it shows; this module only *translates* it. The leader's change is described in market
//! time ([`HorizontalChange`]), and each follower turns that time back into its own bars
//! ([`follow`]). A bar index means nothing across symbols, timeframes or sessions, so time is the
//! one coordinate the charts share.
//!
//! # The invariant
//!
//! A viewport shows the bars between two slot edges, `right = len - right_offset` and
//! `left = right - visible`, with the Canvas right margin as free space past `right`. A chart's
//! [`TimeAxis`] maps those edges to timestamps and back, so a viewport *is* a time range
//! `[left, right]`:
//!
//! * **Position** is the time at the right edge. At the newest bar it is the end of that bar, so
//!   charts of any timeframe agree on "now", and the margin (a presentation setting) never enters.
//! * **Zoom** is how many bars span the range. Zooming keeps the right edge, so a zoom never moves
//!   the position.
//!
//! The two are synchronised independently ([`ChartSyncSettings`]):
//!
//! | Position | Zoom | A pan | A zoom |
//! | --- | --- | --- | --- |
//! | off | off | – | – |
//! | on | off | followers' right edge goes to the leader's time; their zoom is kept | – |
//! | off | on | – | followers' bar count scales by the leader's factor; their position is kept |
//! | on | on | as above | followers show the leader's time range |
//!
//! Vertical state is not described by a [`HorizontalChange`], so it cannot be carried over.

use crate::model::chart::viewport::{BarAxis, BarWidths, HorizontalViewport, MIN_VISIBLE};
use degenview_market_core::market::bucket::{Calendar, Grid};
use degenview_market_core::market::line;
use degenview_market_core::market::session::forex;
use degenview_market_core::{Kline, Timeframe};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// What the charts of a workspace share: the market, the timeframe and the parts of horizontal
/// navigation.
/// Saved with the layout.
///
/// Charts are linked in both ways unless the user unlinks them: a layout saved before this
/// existed, or one that never chose, opens linked. A chart is only ever moved by navigating
/// another one, so linking costs nothing until the user pans or zooms.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct ChartSyncSettings {
    /// Changing the market of one chart changes the others'. Written only while on, so a layout
    /// that never used it is the row older builds write.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub symbol: bool,
    /// Every chart is on the same timeframe. Off, each chart can be given its own. Written only
    /// while off, so a layout that never used it is the row older builds write.
    #[serde(skip_serializing_if = "Clone::clone")]
    pub timeframe: bool,
    /// The timeframes were unlinked once and linked again. It tells a row linked on purpose from
    /// one an older build stripped (`store::chart::kept_timeframes`); no part of equality.
    #[serde(
        rename = "timeframe_relinked",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub relinked: bool,
    /// Panning one chart moves the others to the same point in time.
    pub horizontal_position: bool,
    /// Zooming one chart adjusts the others.
    pub horizontal_zoom: bool,
}

impl PartialEq for ChartSyncSettings {
    fn eq(&self, other: &Self) -> bool {
        (
            self.symbol,
            self.timeframe,
            self.horizontal_position,
            self.horizontal_zoom,
        ) == (
            other.symbol,
            other.timeframe,
            other.horizontal_position,
            other.horizontal_zoom,
        )
    }
}

impl Eq for ChartSyncSettings {}

impl Default for ChartSyncSettings {
    fn default() -> Self {
        Self {
            symbol: false,
            timeframe: true,
            relinked: false,
            horizontal_position: true,
            horizontal_zoom: true,
        }
    }
}

impl ChartSyncSettings {
    /// Every chart navigates alone, on the tab's one timeframe.
    #[cfg(test)]
    pub const UNLINKED: Self = Self {
        symbol: false,
        timeframe: true,
        relinked: false,
        horizontal_position: false,
        horizontal_zoom: false,
    };

    /// Whether any navigation is linked.
    pub fn is_linked(&self) -> bool {
        self.horizontal_position || self.horizontal_zoom
    }
}

// MARK: Time

/// The share of the first slot past the newest bar that holds the closed time before it.
const SHUT: f64 = 0.01;

/// How many spacings at an end of a line of points say what is usual there.
const SPACINGS: usize = 32;

/// Slots past the newest bar that are counted bar by bar: more than any chart can show. Further
/// out, where only a broken time lies, slots last as long as the newest bar.
const FARTHEST: f64 = 100_000.0;

/// The time a bar covers, in milliseconds since the epoch: what a pointer on one chart shares with
/// the others. A bar of a day or longer covers the calendar day, week, month or year its first
/// trading date is in, midnight to midnight UTC, whatever hour its provider stamps it at; a shorter
/// one the length of its timeframe from its open, cut where its session ends or the next bar opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarPeriod {
    pub from: i64,
    pub until: i64,
    /// Whether these are dates (a bar of a day or longer) and not hours: a chart of dates matches
    /// dates, whatever hour its own days begin.
    pub dated: bool,
    /// When the bar first trades: a stock's session open, a currency day's the evening before,
    /// else `from`. A chart of hours marks the bar it has there.
    pub opens: i64,
}

impl BarPeriod {
    /// How much of `self` lies within `other`, in milliseconds.
    fn shared_with(self, other: Self) -> i64 {
        self.until
            .min(other.until)
            .saturating_sub(self.from.max(other.from))
            .max(0)
    }
}

const DAY_MS: i64 = 86_400_000;

/// A bar of a day or longer is stamped anywhere from the evening before its first date (a currency
/// day opens at 17:00 New York) to that date's session open: this much later, every stamp is on
/// the date.
const STAMP_TO_DATE_MS: i64 = 7 * 3_600_000;

/// A chart's bars as a time scale.
///
/// Slot edges count from the oldest bar: edge `i` is where bar `i` begins, edge `len` where the
/// newest ends. Between two edges time is interpolated, so a weekend inside a stock chart is one
/// slot wide and the map stays continuous and strictly increasing. Beyond either end it continues
/// at the length of the first or last bar, which is what empty space on a chart means: no bars
/// are invented, only a position in time.
///
/// Past the newest bar a series with a calendar ([`Self::counted_by`]) continues on it instead,
/// as the time axis names those slots: each is the bar still to come there, and reaches to the one
/// after it, as it will once both are in. The newest bar's own end stays where it is, so charts of
/// any timeframe agree on "now". Closed time from there to the first bar to come is squeezed into
/// the first [`SHUT`] of that bar's slot: it takes no room to speak of, yet a time in it is a place
/// of its own, past the newest bar and not at it.
///
/// A bar lasts from its open to its close. A line of points ([`line::is_points`]: a prediction
/// market's prices) has no such length; past either end it runs on at the spacing its points there
/// usually have, so that neither a newest point stamped when it was taken nor a gap beside the
/// oldest stretches the empty space.
#[derive(Clone, Copy, Debug)]
pub struct TimeAxis<'a> {
    bars: &'a [Kline],
    calendar: Option<Calendar>,
    /// The bars' length, where they are candles of one.
    timeframe: Option<Timeframe>,
    /// The timeframe a line's points were asked for: none lasts longer than it, and a lone one
    /// as long as it asks of points.
    every: Option<Timeframe>,
    /// Uneven slots (Volume Candles): how many bars a viewport's slot widths hold.
    widths: Option<&'a BarWidths>,
    /// The free slots the chart keeps past the newest bar. Over uneven slots, which bars they
    /// lie on once scrolled back decides where the bars in view end.
    reserved: usize,
}

/// How long a slot lasts past one end of a line of points (the `newest` or the oldest): the mean
/// of the middle half of the up to [`SPACINGS`] spacings there. One odd stamp or gap is left out
/// with the outer quarters, and a line thinned to fewer points, whose spacings alternate, keeps
/// its density, which its median would not. A millisecond for a lone point.
pub fn usual_spacing(bars: &[Kline], newest: bool) -> f64 {
    let reach = bars.len().min(SPACINGS + 1);
    let near = if newest {
        &bars[bars.len() - reach..]
    } else {
        &bars[..reach]
    };
    let mut spacings = [0; SPACINGS];
    let mut count = 0;
    for (spacing, pair) in spacings.iter_mut().zip(near.windows(2)) {
        *spacing = pair[1].open_time - pair[0].open_time;
        count += 1;
    }
    let spacings = &mut spacings[..count];
    spacings.sort_unstable();
    let trim = count.div_ceil(4).min(count.saturating_sub(1) / 2);
    let middle = &spacings[trim..count - trim];
    if middle.is_empty() {
        return 1.0;
    }
    (middle.iter().sum::<i64>() as f64 / middle.len() as f64).max(1.0)
}

impl<'a> TimeAxis<'a> {
    pub fn new(bars: &'a [Kline]) -> Self {
        Self {
            bars,
            calendar: None,
            timeframe: None,
            every: None,
            widths: None,
            reserved: 0,
        }
    }

    /// The same scale, drawn in slots as wide as `widths` says, `reserved` of them kept free
    /// past the newest bar.
    pub fn weighted(self, widths: Option<&'a BarWidths>, reserved: usize) -> Self {
        Self {
            widths,
            reserved,
            ..self
        }
    }

    /// The bars a viewport of this chart looks at.
    fn bar_axis(&self) -> BarAxis<'a> {
        BarAxis::new(self.bars.len(), self.reserved, self.widths)
    }

    /// The slot coordinates `view`'s bars lie between: the plot, less the free slots' width at
    /// its right.
    fn slots_of(&self, view: &HorizontalViewport) -> (f64, f64) {
        if self.widths.is_none() {
            let right = self.bars.len() as f64 - view.right_offset;
            return (right - view.visible as f64, right);
        }
        let axis = self.bar_axis();
        let right = axis.right_edge(view.right_offset) - axis.reserved as f64;
        (
            axis.slot_at(right - view.visible as f64),
            axis.slot_at(right),
        )
    }

    /// The offset that puts the slot coordinate `right` where [`Self::slots_of`] ends.
    fn offset_showing(&self, right: f64) -> f64 {
        if self.widths.is_none() {
            return self.bars.len() as f64 - right;
        }
        let axis = self.bar_axis();
        axis.offset_at(axis.units_at(right) + axis.reserved as f64)
    }

    /// The same scale, for candles of this length. Not for a line whose points merely follow a
    /// timeframe (a prediction market): see [`Self::of_points`].
    pub fn of_length(self, timeframe: Option<Timeframe>) -> Self {
        Self { timeframe, ..self }
    }

    /// The same scale, for a line whose points were asked for `every` so often: stamped when they
    /// were taken and not on a boundary, and none lasting longer than that, so a gap in the line
    /// is not read as one long point.
    pub fn of_points(self, every: Option<Timeframe>) -> Self {
        Self { every, ..self }
    }

    /// The same scale, with the bars to come counted by the series' calendar.
    pub fn counted_by(self, calendar: Option<Calendar>) -> Self {
        let timeframe = self
            .timeframe
            .or(calendar.map(|calendar| calendar.timeframe));
        Self {
            calendar,
            timeframe,
            ..self
        }
    }

    pub fn len(&self) -> usize {
        self.bars.len()
    }

    /// Time of slot edge `index`, `0..=len`.
    fn edge(&self, index: usize) -> f64 {
        match self.bars.get(index) {
            Some(bar) => bar.open_time as f64,
            None => self.bars.len().checked_sub(1).map_or(0.0, |last| {
                let bar = &self.bars[last];
                match self.calendar {
                    // A bar that closes as it opens still lasts one bar of its calendar: the
                    // spacing from the bar before may be a whole weekend.
                    Some(calendar) if bar.close_time <= bar.open_time => {
                        calendar.after(bar.open_time, 1.0) as f64
                    }
                    _ => bar.open_time as f64 + self.span(last),
                }
            }),
        }
    }

    /// Whether the bars are a line of points, whose closes are no lengths: a line source says so
    /// ([`Self::of_points`]), and other series show it ([`line::is_points`]).
    fn is_line(&self) -> bool {
        self.every.is_some() || line::is_points(self.bars)
    }

    /// How long a point of a line that has only one lasts: there is no spacing to read, so as far
    /// apart as its timeframe asks for them.
    fn lone_point_ms(&self) -> Option<i64> {
        let every = self.every.filter(|_| self.bars.len() == 1)?;
        Some(line::window(every).step_ms)
    }

    /// How long a slot past the end at bar `index` (the oldest or the newest) lasts, never less
    /// than a millisecond: that bar's own open-to-close, or for a line of points (and a lone bar
    /// that closes as it opens), the usual spacing of the points at that end.
    fn span(&self, index: usize) -> f64 {
        if let Some(step) = self.lone_point_ms() {
            return step as f64;
        }
        let bar = &self.bars[index];
        let own = bar.close_time - bar.open_time + 1;
        if own > 1 && !self.is_line() {
            return own as f64;
        }
        usual_spacing(self.bars, index > 0)
    }

    /// Where the slot `ahead` places past the newest bar begins, by the series' calendar: the open
    /// of the bar to come there.
    fn coming(&self, calendar: Calendar, ahead: f64) -> f64 {
        let newest = self.bars[self.bars.len() - 1].open_time;
        (calendar.after(newest, ahead + 1.0) as f64).max(self.edge(self.bars.len()))
    }

    /// The time `ahead` slots past the end of the newest bar, by the calendar.
    fn time_ahead(&self, calendar: Calendar, ahead: f64) -> f64 {
        if ahead > FARTHEST {
            let past = (ahead - FARTHEST) * self.span(self.bars.len() - 1);
            return self.coming(calendar, FARTHEST) + past;
        }
        let slot = ahead.floor();
        let (from, to) = (
            self.coming(calendar, slot),
            self.coming(calendar, slot + 1.0),
        );
        let end = self.edge(self.bars.len());
        if slot > 0.0 {
            from + (to - from) * (ahead - slot)
        } else if from <= end {
            end + (to - end) * ahead
        } else if ahead <= SHUT {
            end + (from - end) * (ahead / SHUT)
        } else {
            from + (to - from) * ((ahead - SHUT) / (1.0 - SHUT))
        }
    }

    /// The inverse of [`Self::time_ahead`], for a `time` past the newest bar's end.
    fn slots_ahead(&self, calendar: Calendar, time: f64) -> f64 {
        let newest = self.bars[self.bars.len() - 1].open_time;
        let end = self.edge(self.bars.len());
        // No slot is shorter than half the timeframe's own length, so a time nearer than this is
        // within the counted slots without asking where they stop.
        if time - end > FARTHEST * calendar.timeframe.nominal_ms() as f64 / 2.0 {
            let far = self.coming(calendar, FARTHEST);
            if time >= far {
                return FARTHEST + (time - far) / self.span(self.bars.len() - 1);
            }
        }
        let (open, next) = (self.coming(calendar, 0.0), self.coming(calendar, 1.0));
        if time < open {
            return SHUT * (time - end) / (open - end);
        }
        if time < next {
            return if open <= end {
                (time - end) / (next - end)
            } else {
                SHUT + (1.0 - SHUT) * (time - open) / (next - open)
            };
        }
        // The count by the calendar, where closed time counts as the bar that follows it, is at
        // most a slot or two past the one that holds `time`.
        let mut slot = (calendar.steps(newest, time as i64).floor() - 1.0).clamp(1.0, FARTHEST);
        while slot > 1.0 && self.coming(calendar, slot) > time {
            slot -= 1.0;
        }
        while slot < FARTHEST && self.coming(calendar, slot + 1.0) <= time {
            slot += 1.0;
        }
        let (from, to) = (
            self.coming(calendar, slot),
            self.coming(calendar, slot + 1.0),
        );
        slot + (time - from) / (to - from)
    }

    /// Whether the bars are dates (a day or longer) and not spans of hours.
    fn dated(&self) -> bool {
        self.timeframe
            .is_some_and(|timeframe| !timeframe.is_intraday())
    }

    /// The first trading date (days since the epoch) of the bar of a day or longer that opens at
    /// `open`.
    fn date_of(&self, open: i64) -> i64 {
        let mut day = open.saturating_add(STAMP_TO_DATE_MS).div_euclid(DAY_MS);
        match self.calendar.map(|calendar| calendar.grid) {
            Some(grid) if grid.is_us_session() => {
                while !grid.exchanges().is_trading_day(day) {
                    day += 1;
                }
            }
            Some(grid) if grid.is_forex_day() => {
                while !forex::is_trading_day(day) {
                    day += 1;
                }
            }
            Some(Grid::Zoned(zone)) => day = zone.local_ms(open).div_euclid(DAY_MS),
            _ => {}
        }
        day
    }

    /// The open of the bar in `slot`, counted from the oldest: in the data, before it or still to
    /// come by the calendar, or where the scale runs on without one.
    fn open_of(&self, slot: i64) -> Option<i64> {
        let len = self.bars.len() as i64;
        if let Some(bar) = usize::try_from(slot).ok().and_then(|i| self.bars.get(i)) {
            return Some(bar.open_time);
        }
        match self.calendar {
            Some(calendar) if slot >= len && ((slot - len) as f64) < FARTHEST => {
                let newest = self.bars.last()?.open_time;
                Some(calendar.after(newest, (slot - len + 1) as f64))
            }
            Some(calendar) if slot < 0 && (slot as f64) > -FARTHEST => {
                Some(calendar.after(self.bars.first()?.open_time, slot as f64))
            }
            _ => self.time_at(slot as f64).map(|time| time as i64),
        }
    }

    /// What the bar in `slot` is shared as.
    fn period_of(&self, slot: i64) -> Option<BarPeriod> {
        let open = self.open_of(slot)?;
        if let Some(timeframe) = self.timeframe.filter(|_| self.dated()) {
            let day = self.date_of(open);
            let date = day.saturating_mul(DAY_MS);
            let from = Grid::Utc.bucket_start_ms(timeframe, date);
            return Some(BarPeriod {
                from,
                until: Grid::Utc.next_bucket_start_ms(timeframe, date),
                dated: true,
                opens: match self.calendar.map(|calendar| calendar.grid) {
                    Some(grid) if grid.is_us_session() => grid.day_open_ms(day),
                    Some(grid) if grid.is_forex_day() => forex::day_open_ms(day),
                    Some(Grid::Zoned(zone)) => zone.utc_ms(day.saturating_mul(DAY_MS)),
                    _ => from,
                },
            });
        }
        let next = self.open_of(slot.saturating_add(1))?;
        let length = match self.timeframe {
            Some(timeframe) => timeframe.nominal_ms(),
            // A line's points last as long as they say, or to the next one.
            None => self.lone_point_ms().unwrap_or_else(|| {
                usize::try_from(slot)
                    .ok()
                    .and_then(|i| self.bars.get(i))
                    .map(|bar| bar.close_time - bar.open_time + 1)
                    .filter(|length| *length > 1 && !self.is_line())
                    .unwrap_or_else(|| next.saturating_sub(open))
                    .min(self.every.map_or(i64::MAX, Timeframe::nominal_ms))
            }),
        };
        let mut until = open.saturating_add(length.max(1));
        // The calendar's own bar ends where its session does, short of its length if need be.
        // A bar stamped off the grid is not one of those buckets.
        if let Some(Calendar { grid, timeframe }) = self.calendar
            && grid.bucket_start_ms(timeframe, open) == open
        {
            until = until.min(grid.next_bucket_start_ms(timeframe, open));
        }
        if next > open {
            until = until.min(next);
        }
        Some(BarPeriod {
            from: open,
            until,
            dated: false,
            opens: open,
        })
    }

    /// The time the bar in `slot` trades in, which other charts' periods are matched against: its
    /// period, except that the dates of a currency pair and of a stock begin the evening before.
    fn span_of(&self, slot: i64) -> Option<BarPeriod> {
        let period = self.period_of(slot)?;
        let rollover: Option<fn(i64) -> i64> = match self.calendar.map(|calendar| calendar.grid) {
            Some(grid) if grid.is_forex_day() => Some(forex::day_open_ms),
            // The night counts for the date it leads into, so the evening's post market, already
            // the next date in UTC, stays with its own.
            Some(grid) if grid.is_us_session() => Some(|day| Grid::Us24h.day_open_ms(day)),
            _ => None,
        };
        Some(if let Some(rollover) = rollover.filter(|_| self.dated()) {
            let opens = |midnight: i64| rollover(midnight.div_euclid(DAY_MS));
            BarPeriod {
                from: opens(period.from),
                until: opens(period.until),
                dated: false,
                opens: opens(period.from),
            }
        } else {
            period
        })
    }

    /// What a pointer at slot position `x` shares with the other charts: the period of the bar
    /// there, not a place between two bars.
    pub fn bar_period(&self, x: f64) -> Option<BarPeriod> {
        self.bars.first()?;
        if !x.is_finite() || x.abs() > self.bars.len() as f64 + FARTHEST {
            return None;
        }
        self.period_of(x.floor() as i64)
    }

    /// The slot of this chart's bar for another chart's `shared` period. A chart of hours shown a
    /// bar of days marks the one holding its open. A chart of much longer
    /// bars marks the one holding its start; otherwise the bar that shares the most of that time,
    /// the first of equals, and where none does (a weekend, a holiday) the first after it, as
    /// TradingView.
    pub fn slot_of(&self, shared: BarPeriod) -> Option<f64> {
        // A bar of dates on a chart of hours is the moment it opens: the bar holding that, or the
        // next, as TradingView. A line's point may be stamped a little after it.
        let shared = if shared.dated && !self.dated() {
            let length = match self.timeframe {
                Some(_) => 1,
                None => self.every.map_or(1, Timeframe::nominal_ms),
            };
            BarPeriod {
                from: shared.opens,
                until: shared.opens.saturating_add(length),
                dated: false,
                opens: shared.opens,
            }
        } else {
            shared
        };
        let from = shared.from;
        let first = self.bars.first()?.open_time;
        let guess = match self.calendar {
            // Before the data the scale runs at a bar's length, nights and weekends included.
            Some(calendar) if from < first => calendar.steps(first, from).max(-FARTHEST),
            _ => self.x_at(from as f64)?,
        };
        if guess.abs() > self.bars.len() as f64 + FARTHEST {
            return Some(guess.floor());
        }
        // Dates are matched with dates; hours with the hours each bar trades in, where a currency
        // pair's day begins the evening before.
        let span_of = |slot: i64| match shared.dated {
            true => self.period_of(slot),
            false => self.span_of(slot),
        };
        // The last bar to have begun by `from`, a few bars at most from the guess by opens.
        let begins = |slot: i64| span_of(slot).map(|span| span.from);
        let mut slot = guess.floor() as i64;
        for _ in 0..16 {
            if begins(slot)? <= from {
                break;
            }
            slot -= 1;
        }
        for _ in 0..16 {
            if begins(slot + 1)? > from {
                break;
            }
            slot += 1;
        }
        // A bar of a far coarser chart holds the whole of what is shared, or its start: that
        // one, as TradingView's, though a week may run on into the next month.
        let holder = span_of(slot)?;
        let length = |period: BarPeriod| period.until.saturating_sub(period.from);
        if from < holder.until && length(holder) / 2 >= length(shared) {
            return Some(slot as f64);
        }
        let (mut best, mut most) = (slot, 0);
        for candidate in slot..slot + 64 {
            let span = span_of(candidate)?;
            if span.from >= shared.until {
                break;
            }
            let share = span.shared_with(shared);
            // A few seconds of a stamp running late are no time in common.
            if share > most && share >= length(span).min(length(shared)) / 20 {
                (best, most) = (candidate, share);
            }
            // A bar wholly within: no later one of its length shares more.
            if share > 0 && share == span.until.saturating_sub(span.from) {
                break;
            }
        }
        // Nothing trades in that time: the next bar, not the one already over.
        if most == 0 && span_of(slot)?.from <= from {
            best = slot + 1;
        }
        Some(best as f64)
    }

    /// The timestamp (ms) at slot position `x`, `None` for an empty chart or a number no chart
    /// can place.
    pub fn time_at(&self, x: f64) -> Option<f64> {
        self.bars.first()?;
        let len = self.bars.len() as f64;
        if !x.is_finite() {
            return None;
        }
        Some(if x <= 0.0 {
            self.edge(0) + x * self.span(0)
        } else if x > len
            && let Some(calendar) = self.calendar
        {
            self.time_ahead(calendar, x - len)
        } else if x >= len {
            self.edge(self.bars.len()) + (x - len) * self.span(self.bars.len() - 1)
        } else {
            let index = x.floor() as usize;
            let (from, to) = (self.edge(index), self.edge(index + 1));
            from + (to - from) * (x - index as f64)
        })
    }

    /// The slot position of timestamp `time` (ms): the inverse of [`Self::time_at`].
    pub fn x_at(&self, time: f64) -> Option<f64> {
        self.bars.first()?;
        let len = self.bars.len();
        if !time.is_finite() {
            return None;
        }
        let (start, end) = (self.edge(0), self.edge(len));
        Some(if time <= start {
            (time - start) / self.span(0)
        } else if time > end
            && let Some(calendar) = self.calendar
        {
            len as f64 + self.slots_ahead(calendar, time)
        } else if time >= end {
            len as f64 + (time - end) / self.span(len - 1)
        } else {
            // The bar that has begun by `time`; at least the first, as `time > start`.
            let index = self
                .bars
                .partition_point(|bar| bar.open_time as f64 <= time)
                .saturating_sub(1);
            let (from, to) = (self.edge(index), self.edge(index + 1));
            if to > from {
                index as f64 + (time - from) / (to - from)
            } else {
                index as f64
            }
        })
    }

    /// The time range a viewport shows, `None` for an empty chart.
    pub fn range_of(&self, view: &HorizontalViewport) -> Option<TimeRange> {
        let (left, right) = self.slots_of(view);
        Some(TimeRange {
            left: self.time_at(left)?,
            right: self.time_at(right)?,
        })
    }
}

/// A span of market time, in milliseconds since the epoch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeRange {
    pub left: f64,
    pub right: f64,
}

// MARK: Change

/// How the bar count changed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Zoom {
    /// Bars across the plot before the change.
    pub from: usize,
    /// And after it.
    pub to: usize,
}

/// What one frame of the user's navigation did to a chart's horizontal viewport, in terms any
/// other chart can use. It is a few numbers, copied freely.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HorizontalChange {
    /// The time range the chart shows now.
    pub range: TimeRange,
    /// The chart holds its newest bar: the other charts go to theirs.
    pub latest: bool,
    /// The right edge moved.
    pub moved: bool,
    /// The bar count changed.
    pub zoom: Option<Zoom>,
}

impl HorizontalChange {
    /// What turned `before` into `after` on a chart with these bars, or `None` when nothing the
    /// charts share changed. The vertical viewport is not an input, so it cannot be described.
    pub fn between(
        before: &HorizontalViewport,
        after: &HorizontalViewport,
        axis: &TimeAxis,
    ) -> Option<Self> {
        let moved = (after.right_offset - before.right_offset).abs() > 1e-9;
        let zoom = (after.visible != before.visible).then_some(Zoom {
            from: before.visible,
            to: after.visible,
        });
        if !moved && zoom.is_none() {
            return None;
        }
        Some(Self {
            range: axis.range_of(after)?,
            latest: after.follows_latest(),
            moved,
            zoom,
        })
    }
}

/// How a follower scales its bar count for a leader's zoom: the burst's total factor applied to
/// the count the follower had when the burst began, so rounding never accumulates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoomFollow {
    pub factor: f64,
    pub start_visible: usize,
}

/// A follower's viewport after a change, and whether it got all the way there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Followed {
    pub viewport: HorizontalViewport,
    /// False when the chart's history ends before the leader's time: it stays at its oldest
    /// bars and may try again once older ones load.
    pub reached: bool,
}

/// Where a follower goes for `change`, given its own bars and what is linked.
///
/// Only the horizontal viewport is read or written, so a chart's price scale cannot be affected.
pub fn follow(
    settings: ChartSyncSettings,
    change: &HorizontalChange,
    zoom: Option<ZoomFollow>,
    axis: &TimeAxis,
    current: &HorizontalViewport,
) -> Followed {
    let total = axis.len();
    let bars = axis.bar_axis();
    let mut next = *current;
    let unchanged = Followed {
        viewport: next,
        reached: true,
    };
    if total == 0 {
        return unchanged;
    }
    let zooms = settings.horizontal_zoom && change.zoom.is_some();
    let moves = settings.horizontal_position && change.moved;
    // Where the leader's right edge lies on this chart, and where this chart puts its own: the
    // newest bar when the leader holds its newest, which a lagging feed would otherwise miss by
    // one.
    let edge = axis.x_at(change.range.right);
    let right = if change.latest {
        Some(total as f64)
    } else {
        edge
    };

    let mut wanted_offset = None;
    let mut reached = true;
    // A leader fitted to a short range is under the zoom floor, so its followers may be too.
    let tight = change.zoom.is_some_and(|zoom| zoom.to < MIN_VISIBLE);
    let show = |next: &mut HorizontalViewport, count: usize| {
        if tight {
            next.fit(count, bars);
        } else {
            next.set_visible(count, bars);
        }
    };
    if zooms && settings.horizontal_position {
        // Both linked: the follower shows the leader's time range, counted in this chart's bars.
        let (Some(edge), Some(right), Some(left)) = (edge, right, axis.x_at(change.range.left))
        else {
            return unchanged;
        };
        // A leader holding its newest bar shows no space past it, so a chart whose data ended
        // earlier does not count the time between its newest bar and the leader's as bars.
        let edge = if change.latest {
            edge.min(total as f64)
        } else {
            edge
        };
        let span = bars.units_at(edge) - bars.units_at(left);
        if span > 0.0 {
            let wanted = (span.round() as usize).max(1);
            show(&mut next, wanted);
            // A chart with less history cannot show all of it yet; older bars may still load.
            reached = next.visible >= wanted;
            wanted_offset = Some(axis.offset_showing(right));
        }
    } else if zooms && let Some(zoom) = zoom {
        // Only zoom linked: the same factor about the follower's own right edge.
        let wanted = (zoom.start_visible as f64 * zoom.factor).round();
        if wanted.is_finite() && wanted >= 1.0 {
            show(&mut next, wanted as usize);
        }
    }
    if moves && wanted_offset.is_none() {
        wanted_offset = right.map(|right| axis.offset_showing(right));
    }

    if let Some(offset) = wanted_offset.filter(|offset| offset.is_finite()) {
        next.right_offset = offset;
        let (low, high) = next.offset_limits(bars);
        // Only the older end is worth another try: older bars may still load. Space past the
        // newest bar is bounded for every chart alike.
        reached &= offset <= high + 1e-6;
        next.right_offset = offset.clamp(low, high);
    }
    next.clamp(bars);
    Followed {
        viewport: next,
        reached,
    }
}

// MARK: Coordination

/// One change published by the chart the user is navigating.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SyncEvent {
    /// The leader: it never applies its own event.
    pub origin: u64,
    /// Grows with every event, so a chart applies each at most once.
    pub sequence: u64,
    pub change: HorizontalChange,
    /// The leader got there by easing a zoom, so a follower may ease as well.
    pub eased: bool,
}

/// The bar counts a zoom burst started from.
#[derive(Debug)]
struct ZoomBase {
    origin: u64,
    leader_start: usize,
    /// Each follower's count when it first heard of the burst.
    followers: HashMap<u64, usize>,
}

/// Carries a workspace's navigation events from the chart being navigated to the others.
///
/// A workspace owns one; it holds no viewport. Only the newest event is kept: a position is a
/// time, and a zoom is measured from the burst's start, so skipping an event loses nothing. A
/// follower's own change is never published, which is what keeps the charts from echoing each
/// other.
#[derive(Debug, Default)]
pub struct SyncHub {
    sequence: u64,
    event: Option<SyncEvent>,
    /// The newest event each chart has applied (or published).
    seen: HashMap<u64, u64>,
    zoom: Option<ZoomBase>,
    zoomed_this_frame: bool,
    /// Followers whose history ended before the leader's time, and where the leader stands.
    behind: Vec<u64>,
    target: Option<HorizontalChange>,
}

impl SyncHub {
    /// The chart `origin` was navigated by the user.
    pub fn publish(&mut self, origin: u64, change: HorizontalChange) {
        self.sequence += 1;
        self.seen.insert(origin, self.sequence);
        self.behind.retain(|id| *id != origin);
        self.event = Some(SyncEvent {
            origin,
            sequence: self.sequence,
            change,
            eased: false,
        });
        self.target = Some(change);
        match change.zoom {
            Some(zoom) => {
                self.zoomed_this_frame = true;
                if self.zoom.as_ref().is_none_or(|base| base.origin != origin) {
                    self.zoom = Some(ZoomBase {
                        origin,
                        leader_start: zoom.from,
                        followers: HashMap::new(),
                    });
                }
            }
            None => self.zoom = None,
        }
    }

    /// [`Self::publish`] for a change the leader is easing toward: its followers ease too.
    pub fn publish_eased(&mut self, origin: u64, change: HorizontalChange) {
        self.publish(origin, change);
        if let Some(event) = self.event.as_mut() {
            event.eased = true;
        }
    }

    /// Whether the event chart `id` just heard of is one its leader is easing toward.
    pub fn eased_for(&self, id: u64) -> bool {
        self.event
            .is_some_and(|event| event.origin != id && event.eased)
    }

    /// The user moved chart `id` by itself: what is queued for it is older, and is not applied
    /// over that.
    pub fn supersede(&mut self, id: u64) {
        if let Some(event) = self.event {
            self.seen.insert(id, event.sequence);
        }
        self.behind.retain(|other| *other != id);
    }

    /// The newest event, for tests.
    #[cfg(test)]
    pub fn latest_event(&self) -> Option<&SyncEvent> {
        self.event.as_ref()
    }

    /// Brings chart `id`, which holds `axis`' bars and shows `view`, up to date. Returns whether
    /// its viewport changed.
    pub fn deliver(
        &mut self,
        id: u64,
        settings: ChartSyncSettings,
        axis: &TimeAxis,
        view: &mut HorizontalViewport,
    ) -> bool {
        // A chart still loading hears nothing: the event stays unseen, so it applies once bars
        // arrive, unless a newer one supersedes it.
        if !settings.is_linked() || axis.len() == 0 {
            return false;
        }
        let fresh = self
            .event
            .filter(|event| event.origin != id && self.seen.get(&id) != Some(&event.sequence));
        let change = match fresh {
            Some(event) => {
                self.seen.insert(id, event.sequence);
                event.change
            }
            // Still short of the leader's time: older bars may have arrived.
            None if self.behind.contains(&id) => match self.target {
                Some(target) => target,
                None => return false,
            },
            None => return false,
        };
        let zoom = self.zoom_for(id, &change, view);
        let followed = follow(settings, &change, zoom, axis, view);
        self.behind.retain(|other| *other != id);
        if !followed.reached {
            self.behind.push(id);
        }
        let changed = followed.viewport != *view;
        *view = followed.viewport;
        changed
    }

    fn zoom_for(
        &mut self,
        id: u64,
        change: &HorizontalChange,
        view: &HorizontalViewport,
    ) -> Option<ZoomFollow> {
        let zoom = change.zoom?;
        let base = self.zoom.as_mut()?;
        let start_visible = *base.followers.entry(id).or_insert(view.visible);
        (base.leader_start > 0).then(|| ZoomFollow {
            factor: zoom.to as f64 / base.leader_start as f64,
            start_visible,
        })
    }

    /// Call once after every chart has been drawn: a burst of zooming ends with the first frame
    /// that did not zoom.
    pub fn end_frame(&mut self) {
        if !self.zoomed_this_frame {
            self.zoom = None;
        }
        self.zoomed_this_frame = false;
    }

    /// The linked settings changed: whatever was under way is over, and nothing jumps.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// A chart left the workspace.
    pub fn forget(&mut self, id: u64) {
        self.seen.remove(&id);
        self.behind.retain(|other| *other != id);
        if let Some(base) = self.zoom.as_mut() {
            base.followers.remove(&id);
        }
        if self.event.is_some_and(|event| event.origin == id) {
            self.event = None;
        }
    }
}

#[cfg(test)]
mod tests;
