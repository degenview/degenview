//! The bars a series can have, counted past the data it holds: where the bar a number of steps
//! before or after another one opens. On a market with closing hours the nights, weekends and
//! holidays ([`session::is_holiday`]) are not bars, and a half day holds fewer of them. Closures
//! the exchanges call once are in none of the rules and count as trading days. A currency pair's
//! bars are its trading days' ([`forex`]): the weekend holds none, and neither do the two days a
//! year [`forex::holidays`] names.

use std::sync::LazyLock;

use super::{DAY_MS, Grid, bucket_start_ms, first_monday, month_index, month_start_ms};
use crate::calendar::civil_from_days;
use crate::market::session::{self, forex};
use crate::{TimeUnit, Timeframe};

/// The grid a series' bars are cut on and their length.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Calendar {
    pub grid: Grid,
    pub timeframe: Timeframe,
}

/// The trading a stock's day, week or month bar holds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Sessions {
    /// Where its first session opens.
    pub open_ms: i64,
    /// Where its last session closes, 13:00 New York on a half day.
    pub close_ms: i64,
    /// The trading date of that last session, as days since the epoch.
    pub last_day: i64,
}

impl Calendar {
    /// Bars from the one that opens at `from` to the moment `to`: a whole number where `to` is a
    /// bar's open, negative before `from`.
    pub fn steps(self, from: i64, to: i64) -> f64 {
        let (from, to) = (within_reach(from), within_reach(to));
        let stamp = self.stamp(from);
        self.position(stamp.on_grid(to)) - self.position(stamp.on_grid(from))
    }

    /// The moment `steps` bars after (before, if negative) the bar that opens at `from`.
    pub fn after(self, from: i64, steps: f64) -> i64 {
        let from = within_reach(from);
        let stamp = self.stamp(from);
        let far = FAR_MS as f64 / self.timeframe.nominal_ms() as f64;
        let steps = steps.clamp(-far, far);
        stamp.off_grid(self.moment(self.position(stamp.on_grid(from)) + steps))
    }

    /// The sessions of the stock's day, week or month bar stamped `open` (any moment of its
    /// bucket will do). `None` on any other bar, and on a bucket the rules leave without a
    /// trading day.
    pub fn sessions(self, open: i64) -> Option<Sessions> {
        if !self.stock() || self.timeframe.is_intraday() {
            return None;
        }
        let start = self
            .grid
            .bucket_start_ms(self.timeframe, within_reach(open));
        let next = self.grid.next_bucket_start_ms(self.timeframe, start);
        let mut days = (start.div_euclid(DAY_MS)..next.div_euclid(DAY_MS))
            .filter(|&day| TradingDays::stock().holds(day));
        let first = days.next()?;
        let last = days.next_back().unwrap_or(first);
        Some(Sessions {
            open_ms: session::open_ms(first),
            close_ms: session::close_ms(last),
            last_day: last,
        })
    }

    /// When the bar stamped `open` starts to trade: its stamp, except for a stock's day, week or
    /// month, which is stamped at a midnight, hours before (a weekend or holiday before) the first
    /// session it holds.
    pub fn opens_at(self, open: i64) -> i64 {
        self.sessions(open)
            .map_or(open, |sessions| sessions.open_ms)
    }

    /// Bars from the one that opens at `from` to the first that starts to trade at or after `to`
    /// (negative before `from`): the bar TradingView puts a time on.
    pub fn bars_to_reach(self, from: i64, to: i64) -> i64 {
        let to = within_reach(to);
        let reaches = |bars: i64| self.opens_at(self.after(from, bars as f64)) >= to;
        // The count by position is off by the part of a bar a stock's stamp lies ahead of its
        // session: close in from there.
        let mut bars = self.steps(from, to).floor() as i64;
        for _ in 0..8 {
            if !reaches(bars) {
                break;
            }
            bars -= 1;
        }
        for _ in 0..16 {
            if reaches(bars) {
                break;
            }
            bars += 1;
        }
        bars
    }

    /// How the series that has a bar opening at `open` stamps its bars: a provider need not stamp
    /// them where the grid's own buckets open.
    fn stamp(self, open: i64) -> Stamp {
        let by_the_day = matches!(
            self.timeframe.unit(),
            TimeUnit::Day | TimeUnit::Week | TimeUnit::Month
        );
        if self.stock() && by_the_day && open == session::midnight_ms(open.div_euclid(DAY_MS)) {
            Stamp::NewYorkMidnight
        } else {
            Stamp::After(open - self.grid.bucket_start_ms(self.timeframe, open))
        }
    }

    fn stock(self) -> bool {
        self.grid == Grid::UsEquities
    }

    /// How long the trading day `day` is.
    fn day_span(self, day: i64) -> i64 {
        if self.stock() {
            session::close_ms(day) - session::open_ms(day)
        } else {
            DAY_MS
        }
    }

    /// Bars a trading day `span` long holds, for an intraday length.
    fn bars_in(self, span: i64) -> i64 {
        let length = self.timeframe.nominal_ms();
        (span + length - 1) / length
    }

    /// How long bar number `index` of `day` is: the last one is cut short where the day ends.
    fn bar_ms(self, day: i64, index: i64) -> i64 {
        let length = self.timeframe.nominal_ms();
        (self.day_span(day) - index * length).min(length)
    }

    /// `ms` into the trading day `day` as a number of its bars.
    fn bars_into(self, day: i64, ms: i64) -> f64 {
        let span = self.day_span(day);
        let ms = ms.clamp(0, span);
        if ms == span {
            return self.bars_in(span) as f64;
        }
        let length = self.timeframe.nominal_ms();
        let index = ms / length;
        index as f64 + (ms - index * length) as f64 / self.bar_ms(day, index) as f64
    }

    /// The inverse of `bars_into`, for less than all of the day's bars.
    fn ms_into(self, day: i64, bars: f64) -> i64 {
        let last = self.bars_in(self.day_span(day)) - 1;
        let index = (bars.floor() as i64).clamp(0, last);
        let part = bars - index as f64;
        index * self.timeframe.nominal_ms() + (part * self.bar_ms(day, index) as f64).round() as i64
    }

    /// Bars a full stock day holds, and how many of them a half day lacks.
    fn stock_day_bars(self) -> (i64, i64) {
        let full = self.bars_in(session::CLOSE_MS - session::OPEN_MS);
        let half = self.bars_in(session::EARLY_CLOSE_MS - session::OPEN_MS);
        (full, full - half)
    }

    /// Intraday bars of a stock's trading days before `day`, from a fixed origin.
    fn stock_bars_before(self, day: i64) -> i64 {
        let (full, lacking) = self.stock_day_bars();
        TradingDays::stock().before(day, 1) * full - half_days_before(day) * lacking
    }

    /// The trading day that holds intraday `position`, and how many bars into it that is.
    fn day_of(self, position: f64) -> (i64, f64) {
        if !self.stock() {
            let per_day = self.bars_in(DAY_MS) as f64;
            let day = (position / per_day).floor();
            return (day as i64, position - day * per_day);
        }
        // Half days put a trading day later than counting full days says: close in on it.
        let (full, lacking) = self.stock_day_bars();
        let trading_day_at = |bars: f64| (bars / full as f64).floor() as i64;
        let mut index = trading_day_at(position);
        for _ in 0..32 {
            let short = half_days_before(TradingDays::stock().nth(index, 1)) * lacking;
            let next = trading_day_at(position + short as f64);
            if next == index {
                break;
            }
            index = next;
        }
        let start = |index: i64| self.stock_bars_before(TradingDays::stock().nth(index, 1)) as f64;
        while start(index) > position {
            index -= 1;
        }
        while start(index + 1) <= position {
            index += 1;
        }
        (TradingDays::stock().nth(index, 1), position - start(index))
    }

    /// [`Calendar::position`] on the forex grid, whose days run from 17:00 New York and are named
    /// by the date they close on.
    fn forex_position(self, t: i64) -> f64 {
        let day = forex::trading_day(t);
        let count = i64::from(self.timeframe.count());
        let days = TradingDays::forex();
        match self.timeframe.unit() {
            TimeUnit::Second | TimeUnit::Minute | TimeUnit::Hour => {
                let within = if days.holds(day) {
                    self.bars_into(day, t - forex::day_open_ms(day))
                } else {
                    0.0
                };
                (days.before(day, 1) * self.bars_in(DAY_MS)) as f64 + within
            }
            TimeUnit::Day => {
                let bucket = day.div_euclid(count);
                let within = if days.trades(bucket, count) {
                    (t - forex::day_open_ms(bucket * count)) as f64 / (count * DAY_MS) as f64
                } else {
                    0.0
                };
                days.before(bucket, count) as f64 + within
            }
            TimeUnit::Week | TimeUnit::Month => {
                let start = self.grid.bucket_start_ms(self.timeframe, t);
                let next = self.grid.next_bucket_start_ms(self.timeframe, t);
                let first = forex::trading_day(start);
                let index = if self.timeframe.unit() == TimeUnit::Month {
                    month_number(first, count)
                } else {
                    week_number(first, count)
                };
                index as f64 + (t - start) as f64 / (next - start).max(1) as f64
            }
        }
    }

    /// The inverse of `forex_position`.
    fn forex_moment(self, position: f64) -> i64 {
        let count = i64::from(self.timeframe.count());
        let index = position.floor();
        let part = position - index;
        let index = index as i64;
        let bucket_of = |first: i64| {
            let inside = forex::day_open_ms(first);
            let start = self.grid.bucket_start_ms(self.timeframe, inside);
            let next = self.grid.next_bucket_start_ms(self.timeframe, inside);
            start + (part * (next - start) as f64).round() as i64
        };
        match self.timeframe.unit() {
            TimeUnit::Second | TimeUnit::Minute | TimeUnit::Hour => {
                let per_day = self.bars_in(DAY_MS) as f64;
                let whole = (position / per_day).floor();
                let day = TradingDays::forex().nth(whole as i64, 1);
                forex::day_open_ms(day) + self.ms_into(day, position - whole * per_day)
            }
            TimeUnit::Day => {
                let day = TradingDays::forex().nth(index, count) * count;
                forex::day_open_ms(day) + (part * (count * DAY_MS) as f64).round() as i64
            }
            // Past the 1st, which a weekend may hold.
            TimeUnit::Month => {
                bucket_of(month_start_ms(month_of_number(index, count)).div_euclid(DAY_MS) + 3)
            }
            TimeUnit::Week => bucket_of(first_day_of_week_number(index, count)),
        }
    }

    /// `t` as a number of bars from a fixed origin, whole at a bar's open.
    fn position(self, t: i64) -> f64 {
        if self.grid == Grid::Forex {
            return self.forex_position(t);
        }
        let length = self.timeframe.nominal_ms();
        match self.timeframe.unit() {
            TimeUnit::Second | TimeUnit::Minute | TimeUnit::Hour => {
                if self.stock() {
                    let day = session::local_day(t);
                    let within = if TradingDays::stock().holds(day) {
                        self.bars_into(day, t - session::open_ms(day))
                    } else {
                        0.0
                    };
                    self.stock_bars_before(day) as f64 + within
                } else {
                    let day = t.div_euclid(DAY_MS);
                    (day * self.bars_in(DAY_MS)) as f64 + self.bars_into(day, t - day * DAY_MS)
                }
            }
            TimeUnit::Day if self.stock() => {
                let count = i64::from(self.timeframe.count());
                let bucket = t.div_euclid(count * DAY_MS);
                let within = if TradingDays::stock().trades(bucket, count) {
                    (t - bucket * count * DAY_MS) as f64 / (count * DAY_MS) as f64
                } else {
                    0.0
                };
                TradingDays::stock().before(bucket, count) as f64 + within
            }
            // Months are counted from January and start again each year.
            TimeUnit::Month => {
                let count = i64::from(self.timeframe.count());
                let start = bucket_start_ms(self.timeframe, t);
                let next = self.grid.next_bucket_start_ms(self.timeframe, start);
                let index = month_number(start.div_euclid(DAY_MS), count);
                index as f64 + (t - start) as f64 / (next - start).max(1) as f64
            }
            TimeUnit::Day => t as f64 / length as f64,
            // Weeks are counted from each year's first Monday.
            TimeUnit::Week => {
                let count = i64::from(self.timeframe.count());
                let start = bucket_start_ms(self.timeframe, t);
                let next = self.grid.next_bucket_start_ms(self.timeframe, start);
                let index = week_number(start.div_euclid(DAY_MS), count);
                index as f64 + (t - start) as f64 / (next - start).max(1) as f64
            }
        }
    }

    /// The inverse of `position`.
    fn moment(self, position: f64) -> i64 {
        if self.grid == Grid::Forex {
            return self.forex_moment(position);
        }
        let length = self.timeframe.nominal_ms();
        match self.timeframe.unit() {
            TimeUnit::Second | TimeUnit::Minute | TimeUnit::Hour => {
                let (day, bars) = self.day_of(position);
                let within = self.ms_into(day, bars);
                if self.stock() {
                    session::open_ms(day) + within
                } else {
                    day * DAY_MS + within
                }
            }
            TimeUnit::Day if self.stock() => {
                let count = i64::from(self.timeframe.count());
                let index = position.floor();
                TradingDays::stock().nth(index as i64, count) * count * DAY_MS
                    + ((position - index) * (count * DAY_MS) as f64).round() as i64
            }
            TimeUnit::Month => {
                let count = i64::from(self.timeframe.count());
                let index = position.floor() as i64;
                let start = month_start_ms(month_of_number(index, count));
                let next = self.grid.next_bucket_start_ms(self.timeframe, start);
                start + ((position - index as f64) * (next - start) as f64).round() as i64
            }
            TimeUnit::Day => (position * length as f64).round() as i64,
            TimeUnit::Week => {
                let count = i64::from(self.timeframe.count());
                let index = position.floor() as i64;
                let start = first_day_of_week_number(index, count) * DAY_MS;
                let next = self.grid.next_bucket_start_ms(self.timeframe, start);
                start + ((position - index as f64) * (next - start) as f64).round() as i64
            }
        }
    }
}

/// Ten thousand years either side of 1970: as far as bars are counted. A time is whatever a
/// script's input or a saved drawing holds, and counting weeks goes year by year.
const FAR_MS: i64 = 10_000 * 366 * DAY_MS;

fn within_reach(t: i64) -> i64 {
    t.clamp(-FAR_MS, FAR_MS)
}

/// Where a series stamps its bars against the grid's buckets.
#[derive(Clone, Copy)]
enum Stamp {
    /// This long after the bucket opens.
    After(i64),
    /// At New York midnight, which is another UTC hour in winter than in summer.
    NewYorkMidnight,
}

impl Stamp {
    /// The moment `t` of the series in the grid's own time.
    fn on_grid(self, t: i64) -> i64 {
        match self {
            Self::After(phase) => t - phase,
            Self::NewYorkMidnight => t + session::eastern_offset_ms(t),
        }
    }

    /// The inverse of `on_grid`.
    fn off_grid(self, t: i64) -> i64 {
        match self {
            Self::After(phase) => t + phase,
            Self::NewYorkMidnight => {
                session::midnight_ms(t.div_euclid(DAY_MS)) + t.rem_euclid(DAY_MS)
            }
        }
    }
}

/// The years whose holidays and half days are counted; outside them every weekday is a full
/// trading day.
const COUNTED: std::ops::Range<i64> = 1900..2200;

/// Every stock holiday of those years, in order. Counting is asked for on every frame and every
/// drawing, so the rules ([`session::holidays`]) are run once.
static HOLIDAYS: LazyLock<Vec<i64>> =
    LazyLock::new(|| COUNTED.flat_map(session::holidays).collect());

/// Every currency pair's day without bars of those years, in order ([`forex::holidays`]).
static FOREX_HOLIDAYS: LazyLock<Vec<i64>> =
    LazyLock::new(|| COUNTED.flat_map(forex::holidays).collect());

/// Every half day of those years, in order.
static HALF_DAYS: LazyLock<Vec<i64>> =
    LazyLock::new(|| COUNTED.flat_map(session::early_closes).collect());

/// Half days before `day` (days since the epoch), from a fixed origin.
fn half_days_before(day: i64) -> i64 {
    HALF_DAYS.partition_point(|&half| half < day) as i64
}

/// Whether bucket `bucket` holds a weekday, holiday or not.
fn has_weekdays(bucket: i64, count: i64) -> bool {
    (0..count).any(|day| session::is_weekday(bucket * count + day))
}

/// How the buckets repeat against the week: every seven of them span whole weeks.
const CYCLE: i64 = 7;

/// Buckets with a weekday from the first bucket up to `bucket`, not counted.
fn weekday_buckets_before(bucket: i64, count: i64) -> i64 {
    let per_cycle = (0..CYCLE).filter(|&b| has_weekdays(b, count)).count() as i64;
    let cycle = bucket.div_euclid(CYCLE);
    let within = (cycle * CYCLE..bucket)
        .filter(|&b| has_weekdays(b, count))
        .count() as i64;
    cycle * per_cycle + within
}

/// The bucket with a weekday that has `index` of them before it.
fn nth_weekday_bucket(index: i64, count: i64) -> i64 {
    let per_cycle = (0..CYCLE).filter(|&b| has_weekdays(b, count)).count() as i64;
    let first = index.div_euclid(per_cycle) * CYCLE;
    (first..first + CYCLE)
        .filter(|&b| has_weekdays(b, count))
        .nth(index.rem_euclid(per_cycle) as usize)
        .unwrap_or(first)
}

/// The days a market with closed weekends has bars on: its weekdays, less its holidays.
#[derive(Clone, Copy)]
struct TradingDays {
    /// Every holiday of the [`COUNTED`] years, in order.
    holidays: &'static [i64],
}

impl TradingDays {
    fn stock() -> Self {
        Self {
            holidays: &HOLIDAYS,
        }
    }

    fn forex() -> Self {
        Self {
            holidays: &FOREX_HOLIDAYS,
        }
    }

    /// Whether `day` (days since the epoch) has bars.
    fn holds(self, day: i64) -> bool {
        session::is_weekday(day) && self.holidays.binary_search(&day).is_err()
    }

    /// Whether any day of bucket `bucket`, `count` days long, has bars: a bucket that holds only a
    /// weekend or a holiday has no bar.
    fn trades(self, bucket: i64, count: i64) -> bool {
        (0..count).any(|day| self.holds(bucket * count + day))
    }

    /// Buckets up to `bucket` (not counted) that a holiday leaves without a bar, from a fixed
    /// origin.
    fn closed_before(self, bucket: i64, count: i64) -> i64 {
        let day = bucket * count;
        let holidays = &self.holidays[..self.holidays.partition_point(|&holiday| holiday < day)];
        // Every holiday is a closed day of its own.
        if count == 1 {
            return holidays.len() as i64;
        }
        let mut previous = None;
        holidays
            .iter()
            .map(|holiday| holiday.div_euclid(count))
            .filter(|&b| previous.replace(b) != Some(b) && !self.trades(b, count))
            .count() as i64
    }

    /// Buckets with a bar from the first bucket up to `bucket`, not counted.
    fn before(self, bucket: i64, count: i64) -> i64 {
        weekday_buckets_before(bucket, count) - self.closed_before(bucket, count)
    }

    /// The bucket with a bar that has `index` of them before it.
    fn nth(self, index: i64, count: i64) -> i64 {
        // Holidays put it later than counting weekdays says: close in on it.
        let mut bucket = nth_weekday_bucket(index, count);
        for _ in 0..32 {
            let next = nth_weekday_bucket(index + self.closed_before(bucket, count), count);
            if next == bucket {
                break;
            }
            bucket = next;
        }
        while !self.trades(bucket, count) || self.before(bucket, count) < index {
            bucket += 1;
        }
        while self.before(bucket, count) > index || !self.trades(bucket, count) {
            bucket -= 1;
        }
        bucket
    }
}

/// The number of the bucket of `count` months that begins in the month of `day`.
fn month_number(day: i64, count: i64) -> i64 {
    let month = month_index(day);
    let per_year = (12 + count - 1) / count;
    month.div_euclid(12) * per_year + month.rem_euclid(12) / count
}

/// The first month of the bucket `month_number` gives `index`.
fn month_of_number(index: i64, count: i64) -> i64 {
    let per_year = (12 + count - 1) / count;
    index.div_euclid(per_year) * 12 + index.rem_euclid(per_year) * count
}

/// The number of the bucket of `count` weeks that holds `day`.
fn week_number(day: i64, count: i64) -> i64 {
    let year = civil_from_days(day).0;
    weeks_before(year, count) + (day - first_monday(year)) / (count * 7)
}

/// The Monday the bucket `week_number` gives `index` begins on.
fn first_day_of_week_number(index: i64, count: i64) -> i64 {
    let (mut year, mut rest) = (1970, index);
    while rest < 0 {
        year -= 1;
        rest += weeks_in(year, count);
    }
    while rest >= weeks_in(year, count) {
        rest -= weeks_in(year, count);
        year += 1;
    }
    first_monday(year) + rest * count * 7
}

/// Bars of `count` weeks that `year` holds, the last one cut short.
fn weeks_in(year: i64, count: i64) -> i64 {
    let weeks = (first_monday(year + 1) - first_monday(year)) / 7;
    (weeks + count - 1) / count
}

/// Bars of `count` weeks from 1970 up to `year`, negative before it.
fn weeks_before(year: i64, count: i64) -> i64 {
    if year >= 1970 {
        (1970..year).map(|y| weeks_in(y, count)).sum()
    } else {
        -(year..1970).map(|y| weeks_in(y, count)).sum::<i64>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::days_from_civil;

    const HOUR: i64 = 3_600_000;

    fn utc(year: i64, month: i64, day: i64, hour: i64, minute: i64) -> i64 {
        days_from_civil(year, month, day) * DAY_MS + hour * HOUR + minute * 60_000
    }

    fn calendar(grid: Grid, timeframe: Timeframe) -> Calendar {
        Calendar { grid, timeframe }
    }

    #[test]
    fn a_market_that_never_closes_steps_by_its_length() {
        let hourly = calendar(Grid::Utc, Timeframe::HOUR_1);
        let from = utc(2026, 11, 27, 23, 0);
        assert_eq!(hourly.after(from, 3.0), from + 3 * HOUR);
        assert_eq!(hourly.after(from, -30.0), from - 30 * HOUR);
        assert_eq!(hourly.steps(from, from + 3 * HOUR), 3.0);
        assert_eq!(hourly.steps(from, from + HOUR / 2), 0.5);
    }

    #[test]
    fn a_stocks_next_bar_after_the_close_is_the_next_session() {
        let half_hours = calendar(Grid::UsEquities, Timeframe::MINUTE_30);
        // Friday 2026-11-20, the 15:30 New York bar (20:30 UTC); Monday opens 14:30 UTC.
        let last = utc(2026, 11, 20, 20, 30);
        let monday = utc(2026, 11, 23, 14, 30);
        assert_eq!(half_hours.after(last, 1.0), monday);
        assert_eq!(half_hours.after(monday, -1.0), last);
        assert_eq!(half_hours.steps(last, monday), 1.0);
        // Thirteen half hours a session.
        assert_eq!(half_hours.after(monday, 13.0), utc(2026, 11, 24, 14, 30));
        // A moment in the night is where the next session starts.
        assert_eq!(half_hours.steps(last, utc(2026, 11, 22, 3, 0)), 1.0);
    }

    #[test]
    fn a_stocks_hours_follow_daylight_saving_time() {
        let hourly = calendar(Grid::UsEquities, Timeframe::HOUR_1);
        // The week of 2026-10-26 opens at 13:30 UTC, the week after (New York back on standard
        // time since 11-01) at 14:30.
        let friday_last = utc(2026, 10, 30, 19, 30);
        assert_eq!(hourly.after(friday_last, 1.0), utc(2026, 11, 2, 14, 30));
    }

    #[test]
    fn a_stocks_days_skip_the_weekend_and_keep_their_hour() {
        let daily = calendar(Grid::UsEquities, Timeframe::DAY_1);
        let friday = utc(2026, 11, 27, 5, 0);
        assert_eq!(daily.after(friday, 1.0), utc(2026, 11, 30, 5, 0));
        assert_eq!(daily.after(friday, 6.0), utc(2026, 12, 7, 5, 0));
        assert_eq!(daily.steps(friday, utc(2026, 12, 7, 5, 0)), 6.0);
    }

    /// Alpaca stamps a day, a week and a month at New York midnight, so the UTC hour of a bar
    /// still to come is another one past a clock change.
    #[test]
    fn a_stocks_days_stay_at_new_york_midnight_across_the_clock_changes() {
        let daily = calendar(Grid::UsEquities, Timeframe::DAY_1);
        let friday = utc(2027, 3, 12, 5, 0);
        let monday = utc(2027, 3, 15, 4, 0);
        assert_eq!(daily.after(friday, 1.0), monday);
        assert_eq!(daily.after(monday, -1.0), friday);
        assert_eq!(daily.steps(friday, monday), 1.0);
        let autumn = utc(2026, 10, 30, 4, 0);
        assert_eq!(daily.after(autumn, 1.0), utc(2026, 11, 2, 5, 0));
        let monthly = calendar(Grid::UsEquities, Timeframe::MONTH_1);
        let october = utc(2026, 10, 1, 4, 0);
        // November opens on the Sunday the clocks go back, still at the summer offset.
        assert_eq!(monthly.after(october, 1.0), utc(2026, 11, 1, 4, 0));
        assert_eq!(monthly.after(october, 2.0), utc(2026, 12, 1, 5, 0));
    }

    /// A time input holds whatever was typed into it: counting to it neither overflows nor runs
    /// on for years.
    #[test]
    fn a_time_out_of_all_reach_is_counted_to_the_edge_of_it() {
        for grid in [Grid::Utc, Grid::UsEquities] {
            for timeframe in [
                Timeframe::MINUTE_1,
                Timeframe::DAY_1,
                Timeframe::WEEK_1,
                Timeframe::MONTH_1,
            ] {
                let calendar = calendar(grid, timeframe);
                let from = utc(2026, 11, 2, 15, 0);
                for far in [i64::MIN, i64::MAX] {
                    assert!(calendar.steps(from, far).is_finite());
                    assert!(calendar.steps(far, from).is_finite());
                    calendar.after(far, 3.0);
                }
                for steps in [f64::MIN, f64::MAX] {
                    calendar.after(from, steps);
                }
            }
        }
    }

    /// A length that does not divide the day leaves its last bar short: a place inside that bar
    /// must still read back as itself, or what is dropped there jumps.
    #[test]
    fn a_place_between_two_bars_reads_back_where_a_days_last_bar_is_short() {
        for (grid, timeframe) in [
            (Grid::Utc, timeframe(7, TimeUnit::Hour)),
            (Grid::Utc, timeframe(22, TimeUnit::Minute)),
            (Grid::UsEquities, Timeframe::HOUR_1),
            (Grid::UsEquities, timeframe(4, TimeUnit::Hour)),
            (Grid::UsEquities, timeframe(15, TimeUnit::Hour)),
        ] {
            let calendar = calendar(grid, timeframe);
            let from = grid.bucket_start_ms(timeframe, utc(2026, 11, 30, 15, 0));
            for tenth in -2000..2000 {
                let steps = f64::from(tenth) / 10.0 + 0.05;
                let at = calendar.after(from, steps);
                let back = calendar.steps(from, at);
                assert!(
                    (back - steps).abs() < 1e-3,
                    "{grid:?} {timeframe:?} {steps}: {back}"
                );
            }
        }
    }

    /// A half day closes at 13:00: counting must land on the bars the sessions really hold, a year
    /// of them either way.
    #[test]
    fn counting_lands_on_every_session_bar_across_half_days() {
        for timeframe in [Timeframe::MINUTE_30, Timeframe::HOUR_1, Timeframe::HOUR_4] {
            let calendar = calendar(Grid::UsEquities, timeframe);
            let length = timeframe.nominal_ms();
            let first = days_from_civil(2026, 1, 5);
            let mut bars = Vec::new();
            for day in first..days_from_civil(2027, 1, 5) {
                if !session::is_trading_day(day) {
                    continue;
                }
                let mut at = session::open_ms(day);
                while at < session::close_ms(day) {
                    bars.push(at);
                    at += length;
                }
            }
            let middle = bars.len() / 2;
            for (index, &bar) in bars.iter().enumerate() {
                let steps = index as f64 - middle as f64;
                let from = bars[middle];
                assert_eq!(calendar.after(from, steps), bar, "{timeframe:?} {steps}");
                assert_eq!(calendar.steps(from, bar), steps, "{timeframe:?} {steps}");
                assert_eq!(
                    calendar.after(bar, -steps),
                    from,
                    "{timeframe:?} back {steps}"
                );
            }
        }
        let hourly = calendar(Grid::UsEquities, Timeframe::HOUR_1);
        // Wednesday's last bar, then the four of Christmas Eve, a half day, then Monday: the
        // Friday is Christmas.
        let wednesday = utc(2026, 12, 23, 20, 30);
        assert_eq!(hourly.after(wednesday, 5.0), utc(2026, 12, 28, 14, 30));
    }

    /// TradingView, `NASDAQ:AAPL` on 2026-12-03: the bars ahead of the last one, Wednesday
    /// 2026-12-02, that a time reaches. Weekends and the holidays of 25 December, 1 January and
    /// 18 January are not bars.
    #[test]
    fn a_time_reaches_the_first_stock_bar_that_opens_at_or_after_it() {
        let daily = calendar(Grid::UsEquities, Timeframe::DAY_1);
        // Stamped at New York midnight (Alpaca) and at UTC midnight (Yahoo).
        for last in [utc(2026, 12, 2, 5, 0), utc(2026, 12, 2, 0, 0)] {
            let reach = |month, day, hour, minute| {
                let year = if month == 12 || month == 11 {
                    2026
                } else {
                    2027
                };
                daily.bars_to_reach(last, utc(year, month, day, hour, minute))
            };
            // 09:30 New York is 14:30 UTC.
            assert_eq!(reach(12, 3, 14, 30), 1);
            assert_eq!(reach(12, 3, 5, 0), 1);
            assert_eq!(reach(12, 3, 14, 31), 2);
            assert_eq!(reach(12, 5, 17, 0), 3, "a Saturday");
            assert_eq!(reach(12, 7, 14, 30), 3);
            assert_eq!(reach(12, 16, 14, 30), 10);
            assert_eq!(reach(12, 24, 14, 30), 16);
            assert_eq!(reach(12, 25, 14, 30), 17, "Christmas");
            assert_eq!(reach(12, 28, 14, 30), 17);
            assert_eq!(reach(1, 4, 14, 30), 21);
            assert_eq!(reach(1, 19, 14, 30), 31);
            assert_eq!(reach(3, 1, 14, 30), 59);
            // Behind: the session of the last bar and the ones before it.
            assert_eq!(reach(12, 2, 13, 0), 0);
            assert_eq!(reach(12, 2, 14, 30), 0);
            assert_eq!(reach(11, 28, 17, 0), -2, "a Saturday");
            assert_eq!(reach(11, 26, 17, 0), -3, "Thanksgiving");
        }
        assert_eq!(
            daily.bars_to_reach(utc(2026, 12, 2, 0, 0), utc(2027, 12, 1, 14, 30)),
            250
        );
        let hourly = calendar(Grid::UsEquities, Timeframe::HOUR_1);
        // The 15:30 New York bar of 2026-12-02.
        let last = utc(2026, 12, 2, 20, 30);
        let reach =
            |day, hour, minute| hourly.bars_to_reach(last, utc(2026, 12, day, hour, minute));
        assert_eq!(reach(2, 20, 30), 0);
        assert_eq!(reach(2, 20, 31), 1);
        assert_eq!(reach(3, 14, 30), 1);
        assert_eq!(reach(3, 15, 29), 2);
        assert_eq!(reach(3, 21, 0), 8);
        assert_eq!(reach(7, 14, 30), 15);
        assert_eq!(reach(24, 14, 30), 106);
        assert_eq!(reach(24, 17, 30), 109);
        assert_eq!(reach(28, 14, 30), 110);
    }

    /// TradingView's `time` and `time_close` on `NASDAQ:AAPL` 1D, 1W and 1M.
    #[test]
    fn a_stocks_bar_holds_the_sessions_from_its_first_trading_day_to_its_last() {
        let sessions = |timeframe, open| {
            let sessions = calendar(Grid::UsEquities, timeframe)
                .sessions(open)
                .expect("a stock bar of a day or more");
            (sessions.open_ms, sessions.close_ms, sessions.last_day)
        };
        let day = |year, month, date| days_from_civil(year, month, date);
        // The day after Thanksgiving closes at 13:00, under either stamp.
        for stamp in [utc(2026, 11, 27, 0, 0), utc(2026, 11, 27, 5, 0)] {
            assert_eq!(
                sessions(Timeframe::DAY_1, stamp),
                (
                    utc(2026, 11, 27, 14, 30),
                    utc(2026, 11, 27, 18, 0),
                    day(2026, 11, 27)
                )
            );
        }
        // Martin Luther King Day: the week opens on Tuesday.
        assert_eq!(
            sessions(Timeframe::WEEK_1, utc(2026, 1, 19, 0, 0)),
            (
                utc(2026, 1, 20, 14, 30),
                utc(2026, 1, 23, 21, 0),
                day(2026, 1, 23)
            )
        );
        // Juneteenth: the week ends on Thursday.
        assert_eq!(
            sessions(Timeframe::WEEK_1, utc(2026, 6, 15, 0, 0)).2,
            day(2026, 6, 18)
        );
        // May 2026 ends on a weekend.
        assert_eq!(
            sessions(Timeframe::MONTH_1, utc(2026, 5, 1, 0, 0)),
            (
                utc(2026, 5, 1, 13, 30),
                utc(2026, 5, 29, 20, 0),
                day(2026, 5, 29)
            )
        );
        assert_eq!(
            calendar(Grid::UsEquities, Timeframe::HOUR_1).sessions(utc(2026, 11, 27, 14, 30)),
            None
        );
        assert_eq!(
            calendar(Grid::Utc, Timeframe::DAY_1).sessions(utc(2026, 11, 27, 0, 0)),
            None
        );
    }

    #[test]
    fn a_time_reaches_the_next_bar_of_a_market_that_never_closes() {
        let hourly = calendar(Grid::Utc, Timeframe::HOUR_1);
        let last = utc(2026, 12, 3, 11, 0);
        assert_eq!(hourly.bars_to_reach(last, last), 0);
        assert_eq!(hourly.bars_to_reach(last, last + 1), 1);
        assert_eq!(hourly.bars_to_reach(last, last + HOUR), 1);
        assert_eq!(hourly.bars_to_reach(last, last + HOUR + 1), 2);
        assert_eq!(hourly.bars_to_reach(last, last - 1), 0);
        assert_eq!(hourly.bars_to_reach(last, last - HOUR), -1);
        // A provider's daily bars stamped off the grid keep their hour.
        let daily = calendar(Grid::Utc, Timeframe::DAY_1);
        let stamped = utc(2026, 12, 2, 22, 0);
        assert_eq!(daily.bars_to_reach(stamped, utc(2026, 12, 3, 22, 0)), 1);
        assert_eq!(daily.bars_to_reach(stamped, utc(2026, 12, 3, 23, 0)), 2);
    }

    /// Thanksgiving week, with Thursday a holiday, counted in bars of several days.
    #[test]
    fn a_bucket_a_holiday_leaves_empty_is_no_bar() {
        for count in [1, 2, 3] {
            let tf = timeframe(count, TimeUnit::Day);
            let calendar = calendar(Grid::UsEquities, tf);
            let from = Grid::UsEquities.bucket_start_ms(tf, utc(2026, 11, 2, 0, 0));
            let mut at = from;
            for step in 1..200 {
                loop {
                    at = Grid::UsEquities.next_bucket_start_ms(tf, at);
                    let day = at.div_euclid(DAY_MS);
                    if (0..i64::from(count)).any(|i| session::is_trading_day(day + i)) {
                        break;
                    }
                }
                assert_eq!(calendar.after(from, f64::from(step)), at, "{count}D {step}");
                assert_eq!(
                    calendar.after(at, f64::from(-step)),
                    from,
                    "{count}D -{step}"
                );
            }
        }
    }

    /// The forex grid's own buckets are the truth: counting lands on each that holds prices, past
    /// the weekends, the clock changes and the months that begin on one.
    #[test]
    fn counting_lands_on_every_forex_bar() {
        for tf in [
            Timeframe::MINUTE_30,
            Timeframe::HOUR_1,
            Timeframe::HOUR_4,
            Timeframe::DAY_1,
            timeframe(3, TimeUnit::Day),
            Timeframe::WEEK_1,
            timeframe(2, TimeUnit::Week),
            Timeframe::MONTH_1,
            Timeframe::MONTH_3,
        ] {
            let grid = Grid::Forex;
            let calendar = calendar(grid, tf);
            // Thursday 3 December 2026, over a year of bars at the longer lengths.
            let from = grid.bucket_start_ms(tf, utc(2026, 12, 3, 15, 0));
            let mut at = from;
            for step in 1..300 {
                loop {
                    at = grid.next_bucket_start_ms(tf, at);
                    // A day or longer holds prices when any of its trading days does.
                    if (at..grid.next_bucket_start_ms(tf, at))
                        .step_by(3_600_000)
                        .any(|moment| {
                            let day = forex::trading_day(moment);
                            let year = civil_from_days(day).0;
                            grid.is_traded(tf, moment)
                                && !forex::holidays(year).any(|holiday| holiday == day)
                        })
                    {
                        break;
                    }
                }
                assert_eq!(calendar.after(from, f64::from(step)), at, "{tf:?} {step}");
                assert_eq!(calendar.steps(from, at), f64::from(step), "{tf:?} {step}");
                assert_eq!(calendar.after(at, f64::from(-step)), from, "{tf:?} -{step}");
                assert_eq!(
                    calendar.bars_to_reach(from, at),
                    i64::from(step),
                    "{tf:?} {step}"
                );
            }
        }
    }

    /// A time while the market is shut is the first bar after it.
    #[test]
    fn a_time_in_the_forex_weekend_reaches_the_sunday_evening_bar() {
        let hourly = calendar(Grid::Forex, Timeframe::HOUR_1);
        // Friday 27 November 2026, the last hour: 21:00 UTC.
        let last = utc(2026, 11, 27, 21, 0);
        assert_eq!(hourly.bars_to_reach(last, utc(2026, 11, 28, 12, 0)), 1);
        assert_eq!(hourly.after(last, 1.0), utc(2026, 11, 29, 22, 0));
        let daily = calendar(Grid::Forex, Timeframe::DAY_1);
        // Friday's day opens Thursday at 22:00 UTC; Monday's on Sunday.
        let friday = utc(2026, 11, 26, 22, 0);
        assert_eq!(daily.after(friday, 1.0), utc(2026, 11, 29, 22, 0));
        assert_eq!(daily.bars_to_reach(friday, utc(2026, 11, 28, 12, 0)), 1);
    }

    /// TradingView, `OANDA:EURUSD` on 2026-12-03, from the bar that opens at 22:00 UTC (17:00 New
    /// York): the bars ahead that a time reaches. The weekends hold none. Past 25 December each
    /// holiday takes 24 hourly bars off TradingView's count, whose Oanda feed has bars there:
    /// Tiingo's, which this grid is for, has none.
    #[test]
    fn a_time_reaches_the_forex_bar_tradingview_puts_it_on() {
        let last = utc(2026, 12, 3, 22, 0);
        let hourly = calendar(Grid::Forex, Timeframe::HOUR_1);
        for (to, bars) in [
            (utc(2026, 12, 6, 23, 0), 25),
            (utc(2026, 12, 7, 17, 0), 43),
            (utc(2026, 12, 11, 17, 0), 139),
            (utc(2026, 12, 24, 23, 0), 360),
            (utc(2026, 12, 31, 23, 0), 456),
            (utc(2027, 3, 1, 17, 0), 1435),
            (last + 14 * DAY_MS, 240),
            (utc(2026, 11, 28, 17, 0), -96),
        ] {
            assert_eq!(hourly.bars_to_reach(last, to), bars, "{to}");
        }
        let daily = calendar(Grid::Forex, Timeframe::DAY_1);
        for (to, bars) in [
            (utc(2026, 12, 5, 17, 0), 1),
            (utc(2026, 12, 6, 23, 0), 2),
            (utc(2026, 12, 11, 17, 0), 6),
            (last + 14 * DAY_MS, 10),
            (last + 1, 1),
            (utc(2026, 11, 28, 17, 0), -4),
        ] {
            assert_eq!(daily.bars_to_reach(last, to), bars, "{to}");
        }
    }

    /// Tiingo's `EURUSD` has no bars on the trading days that close on 25 December and 1 January,
    /// which open the evening before; a week that holds one still has its bar.
    #[test]
    fn a_currency_pair_has_no_bars_on_christmas_or_new_year() {
        let hourly = calendar(Grid::Forex, Timeframe::HOUR_1);
        // As downloaded: after the last hour of 24 December 2025 came 17:00 New York on the 25th.
        let last = utc(2025, 12, 24, 21, 0);
        assert_eq!(hourly.after(last, 1.0), utc(2025, 12, 25, 22, 0));
        assert_eq!(hourly.steps(last, utc(2025, 12, 25, 22, 0)), 1.0);
        // A moment in the closed day is the first bar after it.
        assert_eq!(hourly.bars_to_reach(last, utc(2025, 12, 25, 10, 0)), 1);

        let daily = calendar(Grid::Forex, Timeframe::DAY_1);
        // Christmas 2026 is a Friday: Thursday's day is followed by Monday's, opening on Sunday.
        let thursday = utc(2026, 12, 23, 22, 0);
        assert_eq!(daily.after(thursday, 1.0), utc(2026, 12, 27, 22, 0));
        // So is New Year 2027.
        let before_new_year = utc(2026, 12, 30, 22, 0);
        assert_eq!(daily.after(before_new_year, 1.0), utc(2027, 1, 3, 22, 0));

        let weekly = calendar(Grid::Forex, Timeframe::WEEK_1);
        let christmas_week = utc(2026, 12, 20, 22, 0);
        assert_eq!(weekly.after(christmas_week, 1.0), utc(2026, 12, 27, 22, 0));
    }

    #[test]
    fn weeks_and_months_follow_the_calendar() {
        let weekly = calendar(Grid::Utc, Timeframe::WEEK_1);
        let monday = utc(2026, 11, 23, 0, 0);
        assert_eq!(weekly.after(monday, 2.0), utc(2026, 12, 7, 0, 0));
        let monthly = calendar(Grid::Utc, Timeframe::MONTH_1);
        let november = utc(2026, 11, 1, 0, 0);
        assert_eq!(monthly.after(november, 3.0), utc(2027, 2, 1, 0, 0));
        assert_eq!(monthly.steps(november, utc(2027, 2, 1, 0, 0)), 3.0);
        let quarterly = calendar(Grid::Utc, Timeframe::MONTH_3);
        let october = utc(2026, 10, 1, 0, 0);
        assert_eq!(quarterly.after(october, 1.0), utc(2027, 1, 1, 0, 0));
        assert_eq!(quarterly.after(october, -3.0), utc(2026, 1, 1, 0, 0));
    }

    fn timeframe(count: u16, unit: TimeUnit) -> Timeframe {
        Timeframe::new(count, unit).expect("a timeframe")
    }

    /// The grid's own buckets are the truth: counting bars must land on them, across the year
    /// ends where a count of weeks or months starts again.
    #[test]
    fn counting_forward_and_back_lands_on_the_grids_buckets() {
        for tf in [
            timeframe(1, TimeUnit::Week),
            timeframe(2, TimeUnit::Week),
            timeframe(3, TimeUnit::Week),
            timeframe(5, TimeUnit::Week),
            timeframe(5, TimeUnit::Month),
            timeframe(2, TimeUnit::Day),
            timeframe(3, TimeUnit::Day),
        ] {
            let calendar = calendar(Grid::Utc, tf);
            let from = Grid::Utc.bucket_start_ms(tf, utc(2025, 11, 17, 0, 0));
            let mut at = from;
            for step in 1..80 {
                at = Grid::Utc.next_bucket_start_ms(tf, at);
                assert_eq!(calendar.after(from, f64::from(step)), at, "{tf:?} {step}");
                assert_eq!(calendar.steps(from, at), f64::from(step), "{tf:?} {step}");
                assert_eq!(calendar.after(at, f64::from(-step)), from, "{tf:?} -{step}");
            }
        }
    }

    #[test]
    fn a_stocks_bars_of_several_days_skip_the_buckets_that_are_all_weekend() {
        for count in [1, 2, 3, 4] {
            let tf = timeframe(count, TimeUnit::Day);
            let calendar = calendar(Grid::UsEquities, tf);
            let from = Grid::UsEquities.bucket_start_ms(tf, utc(2026, 11, 2, 0, 0));
            let mut at = from;
            for step in 1..40 {
                // The next bucket with a trading day in it.
                loop {
                    at = Grid::UsEquities.next_bucket_start_ms(tf, at);
                    let day = at.div_euclid(DAY_MS);
                    if (0..i64::from(count)).any(|i| session::is_trading_day(day + i)) {
                        break;
                    }
                }
                assert_eq!(calendar.after(from, f64::from(step)), at, "{count}D {step}");
                assert_eq!(calendar.steps(from, at), f64::from(step), "{count}D {step}");
            }
        }
    }

    #[test]
    fn every_step_reads_back() {
        for (grid, timeframe) in [
            (Grid::Utc, Timeframe::HOUR_4),
            (Grid::UsEquities, Timeframe::MINUTE_5),
            (Grid::UsEquities, Timeframe::DAY_1),
            (Grid::UsEquities, Timeframe::WEEK_1),
            (Grid::Utc, Timeframe::MONTH_1),
        ] {
            let calendar = calendar(grid, timeframe);
            let from = grid.bucket_start_ms(timeframe, utc(2026, 11, 24, 15, 0));
            for steps in -400..400 {
                let at = calendar.after(from, f64::from(steps));
                let back = calendar.steps(from, at);
                assert!(
                    (back - f64::from(steps)).abs() < 1e-6,
                    "{grid:?} {timeframe:?} {steps}: {back}"
                );
            }
        }
    }
}
