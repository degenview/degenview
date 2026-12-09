//! The time axis: which bars carry a label, what it says, and which labels are bold.
//!
//! A port of the rules of TradingView's time scale (its tick-mark builder, read from the chart's own
//! code, checked against its output on every timeframe from 1 minute to 1 month and at 11 zoom
//! levels, 2026-12-02):
//!
//! * Every bar is **weighed** by the biggest calendar unit that changed since the bar before it: a
//!   year (70), a month (60), a week (50, Monday on), a day (40), an hour (30 to 32) or a minute (20
//!   to 22). Time is read in the chart's time zone, passed in as seconds already moved into it.
//! * A bar's label is by its weight: a clock (`HH:MM`, or `HH:MM:SS` under a minute), a day of the
//!   month, a month name, a year. The clock text is passed in, as the month names are. **Never a
//!   weekday**, and a daily, weekly or monthly chart has no clock at all.
//! * The labels shown are picked from the heaviest level down. A lighter level adds only the marks
//!   that touch no mark already kept, so zoomed out the day numbers give way to months, then years,
//!   and nothing ever overlaps. A level in which too many marks collide is dropped altogether.
//! * Labels of the heaviest weight on screen are **bold**, the lighter ones regular.

use degenview_market_core::calendar::civil_from_days;
use std::collections::HashMap;

/// The weights of a mark. A bar's weight is the biggest of these that changed, and the hour and
/// minute ones are refined by how round the hour or minute is.
pub mod weight {
    pub const SECOND: u8 = 10;
    pub const MINUTE: u8 = 20;
    pub const HOUR: u8 = 30;
    pub const DAY: u8 = 40;
    pub const WEEK: u8 = 50;
    pub const MONTH: u8 = 60;
    pub const YEAR: u8 = 70;
}
use weight::{DAY, HOUR, MINUTE, MONTH, SECOND, WEEK, YEAR};

/// The size of a candle, which decides what the labels say and whether crowded levels are thinned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cadence {
    Seconds,
    Minutes,
    Hours,
    Days,
    Weeks,
    Months,
}

impl Cadence {
    /// Whether a label may carry the time of day.
    fn shows_time(self) -> bool {
        matches!(self, Self::Seconds | Self::Minutes | Self::Hours)
    }

    /// Crowded levels are thinned on every chart but a seconds chart.
    fn thins_levels(self) -> bool {
        self != Self::Seconds
    }

    /// The weight of the first bar, which has none before it: that of the candle's own unit.
    fn first_weight(self) -> u8 {
        match self {
            Self::Seconds => SECOND,
            Self::Minutes => MINUTE,
            Self::Hours => HOUR,
            Self::Days => DAY,
            Self::Weeks => WEEK,
            Self::Months => MONTH,
        }
    }
}

/// What a label says, which also keys its width.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    HourMinuteSecond,
    HourMinute,
    Day,
    Month,
    Year,
}

/// A label's kind and value in one number, the key of its width.
type LabelKey = u32;

fn key(kind: Kind, value: u32) -> LabelKey {
    ((kind as u32) << 24) | value
}

#[derive(Clone, Copy)]
struct Mark {
    /// The weight by what changed, which decides what is bold.
    weight: u8,
    key: LabelKey,
}

/// A chart's bars, weighed. Built once per set of bars and time zone, and asked for labels at each
/// zoom.
pub struct TimeAxis {
    marks: Vec<Mark>,
    /// The bars of each rank, in order.
    levels: Vec<Vec<u32>>,
    cadence: Cadence,
    /// Whether days are spaced so unevenly (a week with a holiday, sessions with gaps) that the
    /// hour and minute levels are not thinned.
    uneven_days: bool,
}

/// The bars chosen to carry a label at one zoom, from the first bar of the series on.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Selection {
    bars: Vec<u32>,
}

/// A label to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct AxisLabel {
    /// The bar it stands on, counted from the first bar of the series.
    pub index: usize,
    pub text: String,
    pub bold: bool,
}

impl TimeAxis {
    /// Weighs `times`, the bars' open times in seconds already moved into the chart's time zone (the
    /// UTC calendar of such a value is the chart's local one).
    pub fn new(times: &[i64], cadence: Cadence) -> Self {
        let mut marks = Vec::with_capacity(times.len());
        let mut levels: Vec<Vec<u32>> = vec![Vec::new(); usize::from(YEAR) + 1];
        let mut uneven_days = false;
        for (index, time) in times.iter().enumerate() {
            let weight = match index.checked_sub(1) {
                Some(before) => weight_between(times[before], *time),
                None => cadence.first_weight(),
            };
            let local = Local::of(*time);
            let rank = rank_of(weight, &local);
            marks.push(Mark {
                weight,
                key: label_key(rank, cadence, &local),
            });
            levels[usize::from(rank)].push(index as u32);
        }
        let days = &levels[usize::from(DAY)];
        if days.len() >= 3 {
            let gaps: Vec<f64> = days
                .windows(2)
                .map(|pair| f64::from(pair[1] - pair[0]))
                .collect();
            let mean = gaps.iter().sum::<f64>() / gaps.len() as f64;
            let deviation =
                gaps.iter().map(|gap| (gap - mean).abs()).sum::<f64>() / gaps.len() as f64;
            uneven_days = deviation / mean * 100.0 >= 25.0;
        }
        Self {
            marks,
            levels,
            cadence,
            uneven_days,
        }
    }

    /// Picks the bars that carry a label when a bar is `spacing` points wide and the font
    /// `font_size` points high. `months` are the twelve month names. `measure` is the width of a
    /// text in the regular font, asked once for each distinct label. `clock` writes an hour mark:
    /// hour, minute, and the second when the bar is under a minute.
    pub fn select(
        &self,
        spacing: f32,
        font_size: f32,
        months: &[impl AsRef<str>],
        measure: &mut dyn FnMut(&str) -> f32,
        clock: &mut dyn FnMut(u32, u32, Option<u32>) -> String,
    ) -> Selection {
        let spacing = f64::from(spacing);
        let padding = f64::from(font_size) * 5.0 / 14.0;
        let narrowest = f64::from(font_size) * 50.0 / 14.0;
        let thins = self.cadence.thins_levels();
        let mut fit = Fit {
            marks: &self.marks,
            widths: HashMap::new(),
            measure,
            clock,
            months,
            narrowest,
            padding,
            spacing,
        };
        let mut touches = |before: u32, after: u32| fit.touches(before, after);

        let mut kept: Vec<u32> = Vec::new();
        for rank in (0..self.levels.len()).rev() {
            let level = &self.levels[rank];
            if level.is_empty() {
                continue;
            }
            let rank = rank as u8;
            let intraday_exempt = rank < DAY && thins && self.uneven_days;
            let before = std::mem::take(&mut kept);
            let mut next: Vec<u32> = Vec::with_capacity(before.len() + level.len());
            let (mut from_kept, mut from_level) = (0usize, 0usize);
            let watches_gaps = rank == DAY && level.len() > 2;
            let mut last_of_level: Option<u32> = None;
            let mut widest_gap = f64::NEG_INFINITY;
            let mut last_kept: Option<u32> = None;
            let mut skipped = 0usize;
            while from_kept < before.len() || from_level < level.len() {
                let heavier = before.get(from_kept).copied();
                let this = level.get(from_level).copied();
                if watches_gaps
                    && let Some(bar) = this
                    && last_of_level != Some(bar)
                {
                    if let Some(kept_bar) = last_kept {
                        let from = match last_of_level {
                            Some(last) if last > kept_bar => last,
                            _ => kept_bar,
                        };
                        widest_gap = widest_gap.max(f64::from(bar - from) * spacing);
                    }
                    last_of_level = Some(bar);
                }
                match (heavier, this) {
                    (Some(heavy), Some(bar)) if heavy < bar => {
                        next.push(heavy);
                        last_kept = Some(heavy);
                        from_kept += 1;
                    }
                    (Some(_), Some(bar)) | (None, Some(bar)) => {
                        let after = before.get(from_kept).copied();
                        let blocked = last_kept.is_some_and(|kept_bar| touches(kept_bar, bar))
                            || after.is_some_and(|next_bar| touches(bar, next_bar));
                        if blocked {
                            skipped += 1;
                        } else {
                            next.push(bar);
                            last_kept = Some(bar);
                        }
                        from_level += 1;
                    }
                    (Some(heavy), None) => {
                        next.push(heavy);
                        last_kept = Some(heavy);
                        from_kept += 1;
                    }
                    (None, None) => break,
                }
            }
            // A level that loses too many of its marks to the ones kept is left out whole, and so
            // are the lighter levels: better the heavier ones alone than a few chosen at random.
            if thins
                && !before.is_empty()
                && skipped as f64 / level.len() as f64 > give_up_above(rank)
                && !intraday_exempt
            {
                kept = before;
                break;
            }
            kept = next;
            // Days spaced at most this far apart are enough, no hours between them.
            if watches_gaps && widest_gap.is_finite() && widest_gap <= DAYS_ENOUGH_WITHIN {
                break;
            }
        }
        Selection { bars: kept }
    }

    /// The labels of the bars from `first` to `last` of `selection`, which are bold and what they say.
    /// `clock` is the same writer [`select`](Self::select) measured.
    pub fn labels(
        &self,
        selection: &Selection,
        first: usize,
        last: usize,
        months: &[impl AsRef<str>],
        clock: &mut dyn FnMut(u32, u32, Option<u32>) -> String,
    ) -> Vec<AxisLabel> {
        let shown: Vec<u32> = selection
            .bars
            .iter()
            .copied()
            .filter(|bar| (first..=last).contains(&(*bar as usize)))
            .collect();
        let mut heaviest = shown
            .iter()
            .map(|bar| self.marks[*bar as usize].weight)
            .max()
            .unwrap_or(0);
        // Every hour mark counts the same.
        if heaviest > HOUR && heaviest < DAY {
            heaviest = HOUR;
        }
        shown
            .into_iter()
            .map(|bar| {
                let mark = self.marks[bar as usize];
                AxisLabel {
                    index: bar as usize,
                    text: label_text(mark.key, months, clock),
                    bold: mark.weight >= heaviest,
                }
            })
            .collect()
    }

    /// How many bars were weighed.
    pub fn len(&self) -> usize {
        self.marks.len()
    }

    /// Whether no bar was weighed.
    pub fn is_empty(&self) -> bool {
        self.marks.is_empty()
    }
}

/// How much room each mark needs, with the width of every distinct label measured once.
struct Fit<'a, S: AsRef<str>> {
    marks: &'a [Mark],
    widths: HashMap<LabelKey, f64>,
    measure: &'a mut dyn FnMut(&str) -> f32,
    clock: &'a mut dyn FnMut(u32, u32, Option<u32>) -> String,
    months: &'a [S],
    narrowest: f64,
    padding: f64,
    spacing: f64,
}

impl<S: AsRef<str>> Fit<'_, S> {
    /// Half the room a mark takes: half its label, but not under the narrowest, and the padding.
    fn half(&mut self, bar: u32) -> f64 {
        let key = self.marks[bar as usize].key;
        let (measure, clock, months) = (&mut self.measure, &mut self.clock, self.months);
        let width = *self
            .widths
            .entry(key)
            .or_insert_with(|| f64::from(measure(&label_text(key, months, clock))));
        width.max(self.narrowest) / 2.0 + self.padding
    }

    /// Whether the mark at `before` reaches over the one at `after`, further right.
    fn touches(&mut self, before: u32, after: u32) -> bool {
        let right = f64::from(before) * self.spacing + self.half(before);
        let left = f64::from(after) * self.spacing - self.half(after);
        right > left
    }
}

/// Days no further apart than this on screen need no hour marks between them.
const DAYS_ENOUGH_WITHIN: f64 = 230.0;

/// The share of a level's marks that may collide before the level is dropped.
fn give_up_above(rank: u8) -> f64 {
    match rank {
        5 | 31 | 32 => 1.0,
        SECOND => 0.9,
        68 => 0.1,
        DAY => 0.85,
        _ => 0.5,
    }
}

/// A moment's calendar fields.
struct Local {
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
    second: i64,
}

impl Local {
    fn of(time: i64) -> Self {
        let (year, month, day) = civil_from_days(time.div_euclid(86_400));
        let of_day = time.rem_euclid(86_400);
        Self {
            year,
            month,
            day,
            hour: of_day / 3_600,
            minute: of_day % 3_600 / 60,
            second: of_day % 60,
        }
    }
}

/// The Monday of the week a day (counted from 1970-01-01, a Thursday) is in: equal for two days of
/// one ISO week.
fn week_of(day: i64) -> i64 {
    day - (day + 3).rem_euclid(7)
}

/// The weight of the bar at `time` after the one at `before`: the biggest unit that changed, and
/// for an hour or a minute the roundest boundary passed on the way.
pub fn weight_between(before: i64, time: i64) -> u8 {
    let (day_before, day) = (before.div_euclid(86_400), time.div_euclid(86_400));
    if day_before != day {
        let (year_before, month_before, _) = civil_from_days(day_before);
        let (year, month, _) = civil_from_days(day);
        return if year_before != year {
            YEAR
        } else if month_before != month {
            MONTH
        } else if week_of(day_before) != week_of(day) {
            WEEK
        } else {
            DAY
        };
    }
    let (hour_before, hour) = (before.div_euclid(3_600), time.div_euclid(3_600));
    if hour_before != hour {
        return (hour_before + 1..=hour)
            .map(|boundary| match boundary.rem_euclid(24) {
                hour if hour % 6 == 0 => HOUR + 2,
                hour if hour % 3 == 0 => HOUR + 1,
                _ => HOUR,
            })
            .max()
            .unwrap_or(HOUR);
    }
    let (minute_before, minute) = (before.div_euclid(60), time.div_euclid(60));
    if minute_before != minute {
        return (minute_before + 1..=minute)
            .map(|boundary| match boundary.rem_euclid(60) {
                30 => MINUTE + 2,
                minute if minute % 5 == 0 => MINUTE + 1,
                _ => MINUTE,
            })
            .max()
            .unwrap_or(MINUTE);
    }
    SECOND
}

/// The weight a mark competes with: round hours and minutes and the odd and the middle months win
/// over their neighbours, and a week's first bar ranks as a day.
fn rank_of(weight: u8, local: &Local) -> u8 {
    match weight {
        MONTH..YEAR => match local.month {
            7 => YEAR - 1,
            3 | 5 | 9 | 11 => YEAR - 2,
            _ => MONTH,
        },
        MINUTE..HOUR => match local.minute {
            minute if minute % 30 == 0 => HOUR - 1,
            minute if minute % 15 == 0 => HOUR - 2,
            minute if minute % 5 == 0 => HOUR - 3,
            _ => MINUTE,
        },
        HOUR..DAY => {
            if local.hour == 0 || local.hour == 12 {
                DAY - 1
            } else {
                weight
            }
        }
        WEEK..MONTH => DAY,
        _ => weight,
    }
}

/// What a mark of `rank` says.
fn kind_of(rank: u8, cadence: Cadence) -> Kind {
    if cadence.shows_time() && rank < MINUTE {
        Kind::HourMinuteSecond
    } else if cadence.shows_time() && rank < DAY {
        Kind::HourMinute
    } else if rank < MONTH {
        Kind::Day
    } else if rank < YEAR {
        Kind::Month
    } else {
        Kind::Year
    }
}

fn label_key(rank: u8, cadence: Cadence, local: &Local) -> LabelKey {
    match kind_of(rank, cadence) {
        Kind::HourMinuteSecond => key(
            Kind::HourMinuteSecond,
            (local.hour * 3_600 + local.minute * 60 + local.second) as u32,
        ),
        Kind::HourMinute => key(Kind::HourMinute, (local.hour * 60 + local.minute) as u32),
        Kind::Day => key(Kind::Day, local.day as u32),
        Kind::Month => key(Kind::Month, local.month as u32),
        Kind::Year => key(Kind::Year, local.year.clamp(0, 0xff_ffff) as u32),
    }
}

/// Hour, minute and an optional second, written `HH:MM` or `HH:MM:SS`. A chart that has not
/// chosen a clock passes this.
pub fn hour24(hour: u32, minute: u32, second: Option<u32>) -> String {
    match second {
        Some(second) => format!("{hour:02}:{minute:02}:{second:02}"),
        None => format!("{hour:02}:{minute:02}"),
    }
}

fn label_text(
    key: LabelKey,
    months: &[impl AsRef<str>],
    clock: &mut dyn FnMut(u32, u32, Option<u32>) -> String,
) -> String {
    let value = key & 0xff_ffff;
    match key >> 24 {
        0 => clock(value / 3_600, value % 3_600 / 60, Some(value % 60)),
        1 => clock(value / 60, value % 60, None),
        2 => value.to_string(),
        3 => months
            .get(value as usize - 1)
            .map_or_else(|| value.to_string(), |name| name.as_ref().to_owned()),
        _ => value.to_string(),
    }
}

#[cfg(test)]
mod tests;
