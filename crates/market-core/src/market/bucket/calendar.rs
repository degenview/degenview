//! The bars a series can have, counted past the data it holds: where the bar a number of steps
//! before or after another one opens. On a market with closing hours the nights and weekends are
//! not bars, a half day holds fewer of them and a holiday none. A currency pair's weekend holds
//! none either; its bank holidays are traded through ([`session::forex`]).

use super::{
    DAY_MS, DAYS_BEFORE_FIRST_MONDAY, Grid, bucket_start_ms, first_monday, month_index,
    month_start_ms,
};
use crate::calendar::civil_from_days;
use crate::market::session::{self, Exchanges, forex};
use crate::{Kline, TimeUnit, Timeframe};
use std::sync::LazyLock;

/// The grid a series' bars are cut on and their length.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Calendar {
    pub grid: Grid,
    pub timeframe: Timeframe,
}

/// What a time taken from any chart of a market is on one of them ([`Calendar::resolve`]).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Resolved {
    /// The time to look for among the bars.
    pub at: i64,
    /// It says a date, not a moment of trading: where no bar holds it, it is the next bar's.
    pub is_date: bool,
}

impl Calendar {
    /// What `time` is among these bars, whichever chart of the market it was taken from. A bar of
    /// a day or longer is stamped with its date, hours or days before the first trade it holds
    /// and, on the forex grid, hours after it. So a date is the first session from it on, and
    /// among dated bars a moment of trading is the date it counts for.
    pub fn resolve(self, time: i64) -> Resolved {
        let time = within_reach(time);
        let intraday = self.timeframe.is_intraday();
        if self.stock() {
            let date = session::bar_day(time);
            // Extended hours trade through a midnight. There it cannot be told from the bar that
            // opens at it, and is that bar.
            let is_date = !self.grid.is_trading(time)
                && (time == date * DAY_MS || time == session::midnight_ms(date));
            if intraday && !is_date {
                return Resolved {
                    at: self.last_traded(time),
                    is_date,
                };
            }
            let mut day = if is_date {
                date
            } else {
                // The evening of a 24 hour chart is already the next date's.
                Grid::Us24h.session_day(time)
            };
            while !self.grid.exchanges().is_trading_day(day) {
                day += 1;
            }
            return Resolved {
                at: self.grid.day_open_ms(day),
                is_date,
            };
        }
        if self.grid.is_forex_day() {
            return Resolved {
                at: if intraday {
                    time
                } else {
                    self.grid.dated_ms(time)
                },
                is_date: time.rem_euclid(DAY_MS) == 0,
            };
        }
        let is_date = self.grid.bucket_start_ms(Timeframe::DAY_1, time) == time;
        let mut at = time;
        while is_date && !self.grid.is_traded(Timeframe::DAY_1, at) {
            at += DAY_MS;
        }
        Resolved { at, is_date }
    }

    /// `time` where a stock's session is open, else a moment in the last bar of the session before:
    /// the hours after a close are no bar of the next day.
    fn last_traded(self, time: i64) -> i64 {
        let mut day = self.grid.session_day(time);
        while !self.grid.exchanges().is_trading_day(day) || self.grid.day_open_ms(day) > time {
            day -= 1;
        }
        time.min(self.grid.day_close_ms(day) - 1_000)
    }

    /// Whether these bars are shorter than a day.
    pub fn is_shorter_than_a_day(self) -> bool {
        self.timeframe.nominal_ms() < DAY_MS
    }

    /// When `candle` stopped trading. On a market with a New York session, a bar shorter than a
    /// day ends with itself or with the last hours its chart draws of its day, and a longer one
    /// as [`session::traded_until`] says; any other market trades to the end of its bar.
    pub fn traded_until(self, candle: &Kline) -> i64 {
        if !self.grid.is_us_session() {
            return candle.close_time;
        }
        if !self.is_shorter_than_a_day() {
            return session::traded_until(candle.close_time);
        }
        let day = self.grid.session_day(candle.open_time);
        candle.close_time.min(self.grid.day_close_ms(day))
    }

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

    /// When the bar stamped `open` starts to trade: its stamp, except for a stock's day, week or
    /// month, which is stamped at a midnight, hours before (a weekend or holiday before) the first
    /// session it holds.
    pub fn opens_at(self, open: i64) -> i64 {
        self.first_session(open)
            .map_or(open, |day| self.grid.day_open_ms(day))
    }

    /// Whether these bars are told by a date: a day or longer, on any market. A shorter bar is
    /// told by the moment it opens, in the viewer's time zone.
    pub fn is_dated(self) -> bool {
        !self.timeframe.is_intraday()
    }

    /// The date (days since the epoch) the bar stamped `open` is called by, `None` for one that is
    /// not [dated](Self::is_dated). The one answer to it: no time zone moves it. A stock's day,
    /// week or month is called by its first session, any other bar by the trading day its stamp
    /// falls on. Takes what [`Self::opens_at`] answers too.
    pub fn trading_date(self, open: i64) -> Option<i64> {
        self.is_dated().then(|| {
            self.first_session(open)
                .unwrap_or_else(|| self.grid.trading_day(open))
        })
    }

    /// The date of the first session in a stock's day, week or month; `None` for any other bar.
    /// A day is stamped with its date, so it is that date even where the holiday rules say the
    /// exchange was shut (a custom series' row, history older than those rules). A longer bar is
    /// stamped before it trades.
    fn first_session(self, open: i64) -> Option<i64> {
        if !self.holds_sessions() {
            return None;
        }
        let mut day = session::bar_day(open);
        while self.timeframe != Timeframe::DAY_1 && !self.grid.exchanges().is_trading_day(day) {
            day += 1;
        }
        Some(day)
    }

    /// Whether these are a stock's days, weeks or months, whose stamps are not when they trade.
    pub fn holds_sessions(self) -> bool {
        self.stock() && self.is_dated()
    }

    /// When trading in the bar stamped `open` stops, for a stock's day, week or month: the close of
    /// its last session, hours before the next bar's stamp. `None` for any other bar, which ends
    /// where its own times say.
    pub fn closes_at(self, open: i64) -> Option<i64> {
        self.holds_sessions().then(|| {
            let start = self.grid.bucket_start_ms(self.timeframe, open);
            self.grid.session_end_ms(self.timeframe, start)
        })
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
        } else if self.grid.is_forex_day() && by_the_day && open.rem_euclid(DAY_MS) == 0 {
            // Yahoo's days of a future or a pair ([`Grid::dated_ms`]).
            Stamp::TradingDate
        } else {
            Stamp::After(open - self.grid.bucket_start_ms(self.timeframe, open))
        }
    }

    fn stock(self) -> bool {
        self.grid.is_us_session()
    }

    /// How long the trading day `day` is.
    fn day_span(self, day: i64) -> i64 {
        if self.stock() {
            self.grid.day_close_ms(day) - self.grid.day_open_ms(day)
        } else {
            DAY_MS
        }
    }

    /// Bars a trading day `span` long holds, for an intraday length: those of each of its runs
    /// ([`Grid::CboeFull`] has two), the last of a run cut short.
    fn bars_in(self, span: i64) -> i64 {
        let length = self.timeframe.nominal_ms();
        let bars = |run: i64| (run + length - 1) / length;
        match self.grid.second_anchor_ms().filter(|&second| span > second) {
            Some(second) => bars(second) + bars(span - second),
            None => bars(span),
        }
    }

    /// Where bar number `index` of a day `span` long opens, from the day's open, and where the
    /// run that holds it ends.
    fn bar_run(self, span: i64, index: i64) -> (i64, i64) {
        let length = self.timeframe.nominal_ms();
        match self.grid.second_anchor_ms().filter(|&second| span > second) {
            Some(second) => {
                let first = (second + length - 1) / length;
                if index < first {
                    (index * length, second)
                } else {
                    (second + (index - first) * length, span)
                }
            }
            None => (index * length, span),
        }
    }

    /// How long bar number `index` of `day` is: the last one is cut short where the day ends.
    fn bar_ms(self, day: i64, index: i64) -> i64 {
        let length = self.timeframe.nominal_ms();
        let (open, end) = self.bar_run(self.day_span(day), index);
        (end - open).min(length)
    }

    /// `ms` into the trading day `day` as a number of its bars.
    fn bars_into(self, day: i64, ms: i64) -> f64 {
        let span = self.day_span(day);
        let ms = ms.clamp(0, span);
        if ms == span {
            return self.bars_in(span) as f64;
        }
        let length = self.timeframe.nominal_ms();
        // The run that holds `ms`, and the number of bars before it.
        let (anchor, before) = match self.grid.second_anchor_ms() {
            Some(second) if ms >= second => (second, (second + length - 1) / length),
            _ => (0, 0),
        };
        let index = before + (ms - anchor) / length;
        let open = self.bar_run(span, index).0;
        index as f64 + (ms - open) as f64 / self.bar_ms(day, index) as f64
    }

    /// The inverse of `bars_into`, for less than all of the day's bars.
    fn ms_into(self, day: i64, bars: f64) -> i64 {
        let last = self.bars_in(self.day_span(day)) - 1;
        let index = (bars.floor() as i64).clamp(0, last);
        let part = bars - index as f64;
        let open = self.bar_run(self.day_span(day), index).0;
        open + (part * self.bar_ms(day, index) as f64).round() as i64
    }

    /// Bars a full stock day holds, and how many of them a half day lacks.
    fn stock_day_bars(self) -> (i64, i64) {
        // The session's length before and after the stock close's own, which a half day moves.
        let lead = session::open_ms(0) - self.grid.day_open_ms(0);
        let late = self.grid.day_close_ms(0) - session::close_ms(0);
        let full = self.bars_in(lead + session::CLOSE_MS - session::OPEN_MS + late);
        let half = self.bars_in(lead + session::EARLY_CLOSE_MS - session::OPEN_MS + late);
        (full, full - half)
    }

    /// Intraday bars of a stock's trading days before `day`, from a fixed origin.
    fn stock_bars_before(self, day: i64) -> i64 {
        let (full, lacking) = self.stock_day_bars();
        let exchanges = self.grid.exchanges();
        trading_days_before(exchanges, day) * full - half_days_before(exchanges, day) * lacking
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
        let exchanges = self.grid.exchanges();
        let trading_day_at = |bars: f64| (bars / full as f64).floor() as i64;
        let mut index = trading_day_at(position);
        for _ in 0..32 {
            let day = nth_trading_day(exchanges, index);
            let short = half_days_before(exchanges, day) * lacking;
            let next = trading_day_at(position + short as f64);
            if next == index {
                break;
            }
            index = next;
        }
        let start = |index: i64| self.stock_bars_before(nth_trading_day(exchanges, index)) as f64;
        while start(index) > position {
            index -= 1;
        }
        while start(index + 1) <= position {
            index += 1;
        }
        (nth_trading_day(exchanges, index), position - start(index))
    }

    /// `t` as a number of bars from a fixed origin, whole at a bar's open.
    fn position(self, t: i64) -> f64 {
        if self.grid.is_forex_day() {
            return self.forex_position(forex_dated(t - self.session_open_ms()));
        }
        let length = self.timeframe.nominal_ms();
        match self.timeframe.unit() {
            TimeUnit::Second | TimeUnit::Minute | TimeUnit::Hour => {
                if self.stock() {
                    let day = self.grid.session_day(t);
                    let within = if self.grid.exchanges().is_trading_day(day) {
                        self.bars_into(day, t - self.grid.day_open_ms(day))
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
                let exchanges = self.grid.exchanges();
                let within = if trades(exchanges, bucket, count) {
                    (t - bucket * count * DAY_MS) as f64 / (count * DAY_MS) as f64
                } else {
                    0.0
                };
                traded_before(exchanges, bucket, count) as f64 + within
            }
            // Months are counted from January and start again each year.
            TimeUnit::Month => {
                let count = i64::from(self.timeframe.count());
                let start = bucket_start_ms(self.timeframe, t);
                let next = self.grid.next_bucket_start_ms(self.timeframe, start);
                let month = month_index(start.div_euclid(DAY_MS));
                let per_year = (12 + count - 1) / count;
                let index = month.div_euclid(12) * per_year + month.rem_euclid(12) / count;
                index as f64 + (t - start) as f64 / (next - start).max(1) as f64
            }
            TimeUnit::Day => t as f64 / length as f64,
            // Weeks are counted from each year's first Monday.
            TimeUnit::Week => {
                let count = i64::from(self.timeframe.count());
                let start = bucket_start_ms(self.timeframe, t);
                let next = self.grid.next_bucket_start_ms(self.timeframe, start);
                let day = start.div_euclid(DAY_MS);
                let year = civil_from_days(day).0;
                let index = weeks_before(year, count) + (day - first_monday(year)) / (count * 7);
                index as f64 + (t - start) as f64 / (next - start).max(1) as f64
            }
        }
    }

    /// The inverse of `position`.
    fn moment(self, position: f64) -> i64 {
        if self.grid.is_forex_day() {
            return forex_instant(self.forex_moment(position)) + self.session_open_ms();
        }
        let length = self.timeframe.nominal_ms();
        match self.timeframe.unit() {
            TimeUnit::Second | TimeUnit::Minute | TimeUnit::Hour => {
                let (day, bars) = self.day_of(position);
                let within = self.ms_into(day, bars);
                if self.stock() {
                    self.grid.day_open_ms(day) + within
                } else {
                    day * DAY_MS + within
                }
            }
            TimeUnit::Day if self.stock() => {
                let count = i64::from(self.timeframe.count());
                let index = position.floor();
                nth_traded(self.grid.exchanges(), index as i64, count) * count * DAY_MS
                    + ((position - index) * (count * DAY_MS) as f64).round() as i64
            }
            TimeUnit::Month => {
                let count = i64::from(self.timeframe.count());
                let per_year = (12 + count - 1) / count;
                let index = position.floor() as i64;
                let month = index.div_euclid(per_year) * 12 + index.rem_euclid(per_year) * count;
                let start = month_start_ms(month);
                let next = self.grid.next_bucket_start_ms(self.timeframe, start);
                start + ((position - index as f64) * (next - start) as f64).round() as i64
            }
            TimeUnit::Day => (position * length as f64).round() as i64,
            TimeUnit::Week => {
                let count = i64::from(self.timeframe.count());
                let index = position.floor() as i64;
                let (mut year, mut rest) = (1970, index);
                while rest < 0 {
                    year -= 1;
                    rest += weeks_in(year, count);
                }
                while rest >= weeks_in(year, count) {
                    rest -= weeks_in(year, count);
                    year += 1;
                }
                let start = (first_monday(year) + rest * count * 7) * DAY_MS;
                let next = self.grid.next_bucket_start_ms(self.timeframe, start);
                start + ((position - index as f64) * (next - start) as f64).round() as i64
            }
        }
    }
}

/// Counting on the forex grid. On the clock of [`forex_dated`] a currency pair is a market that
/// trades the whole of every weekday, its buckets cut where the UTC grid cuts them, except that a
/// month opens with its first weekday.
impl Calendar {
    /// The same lengths counted round the clock: what weeks and months of dates are.
    fn on_utc(self) -> Self {
        Self {
            grid: Grid::Utc,
            ..self
        }
    }

    /// What the clock of [`forex_dated`] is moved by for this calendar: intraday bars count from
    /// their session's open, longer ones are whole trading days.
    fn session_open_ms(self) -> i64 {
        if self.timeframe.is_intraday() {
            self.grid.session_open_ms()
        } else {
            0
        }
    }

    /// The runs of buckets of an intraday length that hold trading in a session, as bucket numbers
    /// from its open, `first..past`: a bucket is a bar where any of the market's windows touches
    /// it. A pair's day is one run of all its buckets.
    fn forex_runs(self) -> Vec<(i64, i64)> {
        let length = self.timeframe.nominal_ms();
        let mut runs: Vec<(i64, i64)> = Vec::new();
        for &(from, to) in self.grid.session_windows() {
            let (first, past) = (
                from.div_euclid(length),
                (to + length - 1).div_euclid(length),
            );
            match runs.last_mut() {
                Some(run) if first <= run.1 => run.1 = run.1.max(past),
                _ => runs.push((first, past)),
            }
        }
        runs
    }

    /// How many bars a trading day holds at an intraday length.
    fn forex_bars_per_day(self) -> i64 {
        self.forex_runs()
            .iter()
            .map(|(first, past)| past - first)
            .sum()
    }

    /// `ms` into a session as a number of its bars: whole at a bar's open, and, in the hours the
    /// market is shut, the open of the bar after them.
    fn forex_bars_into(self, ms: i64) -> f64 {
        let ms = ms.clamp(0, DAY_MS);
        if ms == DAY_MS {
            return self.forex_bars_per_day() as f64;
        }
        let length = self.timeframe.nominal_ms();
        let bucket = ms / length;
        let runs = self.forex_runs();
        let before: i64 = runs
            .iter()
            .map(|(first, past)| (bucket.min(*past) - first).max(0))
            .sum();
        if runs
            .iter()
            .any(|(first, past)| (*first..*past).contains(&bucket))
        {
            let bar = length.min(DAY_MS - bucket * length);
            before as f64 + (ms - bucket * length) as f64 / bar as f64
        } else {
            before as f64
        }
    }

    /// The inverse of `forex_bars_into`, for less than all of the day's bars.
    fn forex_ms_into(self, bars: f64) -> i64 {
        let mut index = (bars.floor() as i64).clamp(0, self.forex_bars_per_day() - 1);
        let part = bars - index as f64;
        let length = self.timeframe.nominal_ms();
        let mut bucket = 0;
        for (first, past) in self.forex_runs() {
            if index < past - first {
                bucket = first + index;
                break;
            }
            index -= past - first;
        }
        let bar = length.min(DAY_MS - bucket * length);
        bucket * length + (part * bar as f64).round() as i64
    }

    /// `position` of the dated instant `at`.
    fn forex_position(self, at: i64) -> f64 {
        match self.timeframe.unit() {
            TimeUnit::Second | TimeUnit::Minute | TimeUnit::Hour => {
                let day = at.div_euclid(DAY_MS);
                let within = if forex::is_trading_day(day) {
                    self.forex_bars_into(at - day * DAY_MS)
                } else {
                    0.0
                };
                (weekdays_before(day) * self.forex_bars_per_day()) as f64 + within
            }
            TimeUnit::Day => {
                let count = i64::from(self.timeframe.count());
                let bucket = at.div_euclid(count * DAY_MS);
                let within = if has_weekday(bucket, count) {
                    (at - bucket * count * DAY_MS) as f64 / (count * DAY_MS) as f64
                } else {
                    0.0
                };
                weekday_buckets_before(bucket, count) as f64 + within
            }
            TimeUnit::Week => self.on_utc().position(at),
            TimeUnit::Month => {
                let index = self.on_utc().position(at).floor();
                let (open, end) = self.forex_month(index);
                index + (at - open).max(0) as f64 / (end - open) as f64
            }
        }
    }

    /// The inverse of `forex_position`, as a dated instant.
    fn forex_moment(self, position: f64) -> i64 {
        match self.timeframe.unit() {
            TimeUnit::Second | TimeUnit::Minute | TimeUnit::Hour => {
                let per_day = self.forex_bars_per_day() as f64;
                let weekday = (position / per_day).floor();
                let day = nth_weekday(weekday as i64);
                day * DAY_MS + self.forex_ms_into(position - weekday * per_day)
            }
            TimeUnit::Day => {
                let count = i64::from(self.timeframe.count());
                let index = position.floor();
                nth_weekday_bucket(index as i64, count) * count * DAY_MS
                    + ((position - index) * (count * DAY_MS) as f64).round() as i64
            }
            TimeUnit::Week => self.on_utc().moment(position),
            TimeUnit::Month => {
                let index = position.floor();
                let (open, end) = self.forex_month(index);
                open + ((position - index) * (end - open) as f64).round() as i64
            }
        }
    }

    /// Where month bucket number `index` lies on the dated clock: from the first weekday it opens
    /// with to the first of the month after it, so every place in it is a date of its own months.
    fn forex_month(self, index: f64) -> (i64, i64) {
        let first = self.on_utc().moment(index);
        let open = nth_weekday(weekdays_before(first.div_euclid(DAY_MS))) * DAY_MS;
        (open, self.on_utc().moment(index + 1.0))
    }
}

/// `t` on a currency pair's own clock: midnight UTC of its trading day plus how far through that
/// day it is, so the evening a day opens on belongs to it. A trading day is 24 hours long except
/// the Sunday ones the clocks change on, which hold no prices: theirs is spread over the date, so
/// the clock runs forward through them and reads back.
fn forex_dated(t: i64) -> i64 {
    let day = forex::trading_day(t);
    let (open, length) = forex_day(day);
    day * DAY_MS + ((t - open) as f64 * DAY_MS as f64 / length as f64).round() as i64
}

/// The inverse of `forex_dated`.
fn forex_instant(at: i64) -> i64 {
    let (open, length) = forex_day(at.div_euclid(DAY_MS));
    open + (at.rem_euclid(DAY_MS) as f64 * length as f64 / DAY_MS as f64).round() as i64
}

/// When trading day `day` opens and how long it lasts.
fn forex_day(day: i64) -> (i64, i64) {
    let open = forex::day_open_ms(day);
    (open, forex::day_open_ms(day + 1) - open)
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
    /// At the UTC midnight of the trading date: hours after the day opened, one more or less of
    /// them once New York changes its clocks.
    TradingDate,
}

impl Stamp {
    /// The moment `t` of the series in the grid's own time.
    fn on_grid(self, t: i64) -> i64 {
        match self {
            Self::After(phase) => t - phase,
            Self::NewYorkMidnight => t + session::eastern_offset_ms(t),
            Self::TradingDate => forex::day_open_ms(t.div_euclid(DAY_MS)) + t.rem_euclid(DAY_MS),
        }
    }

    /// The inverse of `on_grid`.
    fn off_grid(self, t: i64) -> i64 {
        match self {
            Self::After(phase) => t + phase,
            Self::NewYorkMidnight => {
                session::midnight_ms(t.div_euclid(DAY_MS)) + t.rem_euclid(DAY_MS)
            }
            Self::TradingDate => {
                let day = forex::trading_day(t);
                day * DAY_MS + (t - forex::day_open_ms(day))
            }
        }
    }
}

/// Weekdays from a fixed Monday up to `day` (days since the epoch), `day` not counted.
fn weekdays_before(day: i64) -> i64 {
    let since_monday = day + DAYS_BEFORE_FIRST_MONDAY;
    since_monday.div_euclid(7) * 5 + since_monday.rem_euclid(7).min(5)
}

/// The weekday that has `index` weekdays before it.
fn nth_weekday(index: i64) -> i64 {
    index.div_euclid(5) * 7 + index.rem_euclid(5) - DAYS_BEFORE_FIRST_MONDAY
}

/// How many of `dates` (in order) lie from the epoch up to `until`, `until` not counted; negative
/// before the epoch. Both are counted in days, or both in buckets.
fn dated_before(dates: &[i64], until: i64) -> i64 {
    let before = |end: i64| dates.partition_point(|&date| date < end) as i64;
    before(until) - before(0)
}

/// Half days from 1970 up to `day` (days since the epoch), `day` not counted; negative before it.
fn half_days_before(exchanges: Exchanges, day: i64) -> i64 {
    dated_before(exchanges.early_closes(), day)
}

/// Days a stock trades from the same origin as [`weekdays_before`] up to `day`.
fn trading_days_before(exchanges: Exchanges, day: i64) -> i64 {
    weekdays_before(day) - dated_before(exchanges.holidays(), day)
}

/// The trading day that has `index` trading days before it.
fn nth_trading_day(exchanges: Exchanges, index: i64) -> i64 {
    nth_counted(index, nth_weekday, |day| {
        trading_days_before(exchanges, day)
    })
}

/// The unit (a day, or a bucket of days) that has `index` counted ones before it. `before` is how
/// many are counted up to a unit, and `nth` finds a unit as if there were no holidays: a first
/// guess, which the holidays on the way put early.
fn nth_counted(index: i64, nth: impl Fn(i64) -> i64, before: impl Fn(i64) -> i64) -> i64 {
    let mut guess = index;
    for _ in 0..32 {
        let off = index - before(nth(guess));
        if off == 0 {
            break;
        }
        guess += off;
    }
    let mut unit = nth(guess);
    while before(unit) > index {
        unit -= 1;
    }
    while before(unit + 1) <= index {
        unit += 1;
    }
    unit
}

/// Whether a stock trades on any day of bucket `bucket`, `count` days long: a bucket that holds
/// only a weekend and holidays has no bar.
fn trades(exchanges: Exchanges, bucket: i64, count: i64) -> bool {
    (0..count).any(|day| exchanges.is_trading_day(bucket * count + day))
}

/// Whether bucket `bucket` has a day that is no weekend.
fn has_weekday(bucket: i64, count: i64) -> bool {
    (0..count).any(|day| session::is_weekday(bucket * count + day))
}

/// How the buckets repeat against the week: every seven of them span whole weeks.
const CYCLE: i64 = 7;

/// Buckets with a weekday from the first bucket up to `bucket`, not counted.
fn weekday_buckets_before(bucket: i64, count: i64) -> i64 {
    let per_cycle = (0..CYCLE).filter(|&b| has_weekday(b, count)).count() as i64;
    let cycle = bucket.div_euclid(CYCLE);
    let within = (cycle * CYCLE..bucket)
        .filter(|&b| has_weekday(b, count))
        .count() as i64;
    cycle * per_cycle + within
}

/// The bucket with a weekday that has `index` of them before it.
fn nth_weekday_bucket(index: i64, count: i64) -> i64 {
    let per_cycle = (0..CYCLE).filter(|&b| has_weekday(b, count)).count() as i64;
    let first = index.div_euclid(per_cycle) * CYCLE;
    (first..first + CYCLE)
        .filter(|&b| has_weekday(b, count))
        .nth(index.rem_euclid(per_cycle) as usize)
        .unwrap_or(first)
}

/// The longest run of days a stock does not trade: a weekend with a holiday on one side of it,
/// and in Toronto with both of Christmas's days off.
#[cfg(test)]
fn longest_closure(exchanges: Exchanges) -> i64 {
    match exchanges {
        Exchanges::UnitedStates => 3,
        Exchanges::Toronto => 4,
    }
}

/// The buckets of `count` days that have a weekday and yet no trading day, in order: those whose
/// weekdays are all holidays. Listed once for each length that can have one, since counting bars
/// asks many times a frame.
fn shut_buckets(exchanges: Exchanges, count: i64) -> &'static [i64] {
    use Exchanges::{Toronto, UnitedStates};
    macro_rules! listed {
        ($exchanges:expr, $count:expr) => {{
            static LIST: LazyLock<Vec<i64>> =
                LazyLock::new(|| list_shut_buckets($exchanges, $count));
            &LIST
        }};
    }
    match (exchanges, count) {
        // A day's bucket is shut where the day is a holiday.
        (_, 1) => exchanges.holidays(),
        (UnitedStates, 2) => listed!(UnitedStates, 2),
        (UnitedStates, 3) => listed!(UnitedStates, 3),
        (Toronto, 2) => listed!(Toronto, 2),
        (Toronto, 3) => listed!(Toronto, 3),
        (Toronto, 4) => listed!(Toronto, 4),
        // A longer bucket always reaches a trading day.
        _ => &[],
    }
}

fn list_shut_buckets(exchanges: Exchanges, count: i64) -> Vec<i64> {
    let mut shut: Vec<i64> = exchanges
        .holidays()
        .iter()
        .map(|day| day.div_euclid(count))
        .filter(|&bucket| !trades(exchanges, bucket, count))
        .collect();
    shut.dedup();
    shut
}

/// Buckets with a bar from the first bucket up to `bucket`, not counted: those with a weekday,
/// less the shut ones.
fn traded_before(exchanges: Exchanges, bucket: i64, count: i64) -> i64 {
    weekday_buckets_before(bucket, count) - dated_before(shut_buckets(exchanges, count), bucket)
}

/// The bucket with a bar that has `index` of them before it.
fn nth_traded(exchanges: Exchanges, index: i64, count: i64) -> i64 {
    nth_counted(
        index,
        |guess| nth_weekday_bucket(guess, count),
        |bucket| traded_before(exchanges, bucket, count),
    )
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
        for grid in [Grid::Utc, Grid::UsEquities, Grid::Forex] {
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
        // Wednesday's last bar, then the four of Christmas Eve, a half day, then past Christmas
        // and the weekend.
        let wednesday = utc(2026, 12, 23, 20, 30);
        assert_eq!(hourly.after(wednesday, 5.0), utc(2026, 12, 28, 14, 30));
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
    fn a_stocks_bars_of_several_days_skip_the_buckets_with_no_trading_day() {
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

    /// A holiday holds no bar, ahead of the data or between two moments: the days TradingView
    /// leaves off a stock's axis (AAPL, 2026-12-03).
    #[test]
    fn a_stocks_bars_skip_the_exchanges_holidays() {
        let daily = calendar(Grid::UsEquities, Timeframe::DAY_1);
        let christmas_eve = utc(2026, 12, 24, 14, 30);
        assert_eq!(daily.after(christmas_eve, 1.0), utc(2026, 12, 28, 14, 30));
        assert_eq!(daily.steps(christmas_eve, utc(2026, 12, 28, 14, 30)), 1.0);
        // New Year's Day, then Martin Luther King Jr. Day.
        let new_years_eve = utc(2026, 12, 31, 14, 30);
        assert_eq!(daily.after(new_years_eve, 1.0), utc(2027, 1, 4, 14, 30));
        assert_eq!(daily.after(new_years_eve, 11.0), utc(2027, 1, 19, 14, 30));
        assert_eq!(daily.after(utc(2027, 1, 19, 14, 30), -11.0), new_years_eve);
        // Every trading day of six years, one bar each, either way.
        let from = utc(2026, 1, 5, 14, 30);
        let first = days_from_civil(2026, 1, 5);
        let days = (first..days_from_civil(2032, 1, 5)).filter(|d| session::is_trading_day(*d));
        for (index, day) in days.enumerate() {
            let at = day * DAY_MS + (from - first * DAY_MS);
            assert_eq!(daily.after(from, index as f64), at);
            assert_eq!(daily.steps(from, at), index as f64);
        }
    }

    /// What lets [`shut_buckets`] list only lengths up to [`longest_closure`].
    #[test]
    fn no_closure_outlasts_a_long_weekend() {
        for exchanges in [Exchanges::UnitedStates, Exchanges::Toronto] {
            let all = exchanges.holidays();
            let mut run = 0;
            for day in all[0]..all[all.len() - 1] {
                run = if exchanges.is_trading_day(day) {
                    0
                } else {
                    run + 1
                };
                assert!(
                    run <= longest_closure(exchanges),
                    "{:?}",
                    civil_from_days(day)
                );
            }
        }
    }

    /// The listed shut buckets are the ones a walk over every bucket finds.
    #[test]
    fn a_bucket_of_any_length_is_counted_when_it_has_a_trading_day() {
        for exchanges in [Exchanges::UnitedStates, Exchanges::Toronto] {
            for count in 1..=6 {
                let first = days_from_civil(1960, 1, 1) / count;
                let from = traded_before(exchanges, first, count);
                let mut walked = 0;
                for bucket in first..days_from_civil(2050, 1, 1) / count {
                    assert_eq!(
                        traded_before(exchanges, bucket, count) - from,
                        walked,
                        "{exchanges:?} {count}D {bucket}"
                    );
                    walked += i64::from(trades(exchanges, bucket, count));
                }
            }
        }
    }

    /// A currency pair's bars still to come are the grid's own buckets that hold a trading day:
    /// none at the weekend, across both clock changes and months that open on one.
    #[test]
    fn a_currency_pairs_bars_skip_the_weekend() {
        let hourly = calendar(Grid::Forex, Timeframe::HOUR_1);
        // Friday 2026-11-27, the last hour before the 17:00 New York close; the week reopens at
        // 17:00 on Sunday.
        let last = utc(2026, 11, 27, 21, 0);
        assert_eq!(hourly.after(last, 1.0), utc(2026, 11, 29, 22, 0));
        assert_eq!(hourly.steps(last, utc(2026, 11, 29, 22, 0)), 1.0);
        for (tf, steps) in [
            (Timeframe::HOUR_1, 6000),
            (Timeframe::HOUR_4, 1500),
            (timeframe(7, TimeUnit::Hour), 1000),
            (Timeframe::DAY_1, 600),
            (timeframe(2, TimeUnit::Day), 300),
            (timeframe(3, TimeUnit::Day), 200),
            (Timeframe::WEEK_1, 120),
            (timeframe(3, TimeUnit::Week), 60),
            (Timeframe::MONTH_1, 40),
            (Timeframe::MONTH_3, 12),
        ] {
            let calendar = calendar(Grid::Forex, tf);
            let from = Grid::Forex.bucket_start_ms(tf, utc(2026, 2, 3, 12, 0));
            let mut at = from;
            for step in 1..steps {
                // The next bucket with a trading day in it.
                loop {
                    at = Grid::Forex.next_bucket_start_ms(tf, at);
                    let end = Grid::Forex.next_bucket_start_ms(tf, at);
                    if (forex::trading_day(at)..=forex::trading_day(end - 1))
                        .any(forex::is_trading_day)
                    {
                        break;
                    }
                }
                assert_eq!(calendar.after(from, f64::from(step)), at, "{tf:?} {step}");
                assert_eq!(calendar.steps(from, at), f64::from(step), "{tf:?} {step}");
                assert_eq!(calendar.after(at, f64::from(-step)), from, "{tf:?} -{step}");
            }
        }
    }

    /// A place between two bars reads back as itself and lies between them: through weekends, both
    /// clock changes and months that open on a weekend.
    #[test]
    fn a_place_between_two_of_a_currency_pairs_bars_reads_back() {
        for tf in [
            Timeframe::HOUR_4,
            Timeframe::DAY_1,
            timeframe(3, TimeUnit::Day),
            Timeframe::WEEK_1,
            Timeframe::MONTH_1,
            Timeframe::MONTH_3,
        ] {
            let calendar = calendar(Grid::Forex, tf);
            let from = Grid::Forex.bucket_start_ms(tf, utc(2025, 2, 3, 12, 0));
            for bar in 0..60 {
                let mut before = calendar.after(from, f64::from(bar));
                for part in 1..=100 {
                    let steps = f64::from(bar) + f64::from(part) / 100.0;
                    let at = calendar.after(from, steps);
                    assert!(at > before, "{tf:?} {steps}: {at} after {before}");
                    before = at;
                    let back = calendar.steps(from, at);
                    assert!((back - steps).abs() < 1e-3, "{tf:?} {steps}: {back}");
                }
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

    /// Times past the data on `^VIX`'s day: its bars count from 03:15 and again from 09:30, and a
    /// slot and the time it stands for stay each other's inverse across both and a weekend.
    #[test]
    fn a_vix_calendar_steps_through_both_runs_of_a_day() {
        let calendar = calendar(Grid::CboeFull, Timeframe::HOUR_1);
        // Wednesday 2 December 2026, 15:30 New York: the day's last hour but one.
        let from = utc(2026, 12, 2, 20, 30);
        let mut at = from;
        let mut seen = Vec::new();
        for _ in 0..10 {
            at = Grid::CboeFull.following_end_ms(Timeframe::HOUR_1, at) - 1;
            at = Grid::CboeFull.bucket_start_ms(Timeframe::HOUR_1, at);
            seen.push(at);
        }
        for (slot, &open) in seen.iter().enumerate() {
            let steps = calendar.position(open) - calendar.position(from);
            assert_eq!(steps.round() as i64, slot as i64 + 1, "slot {slot}");
            assert_eq!(
                calendar.moment(calendar.position(open)),
                open,
                "slot {slot}"
            );
        }
        // Thursday: 03:15, then hourly to 09:15, which the stock open cuts to a quarter hour.
        assert_eq!(seen[0], utc(2026, 12, 3, 8, 15));
        assert_eq!(seen[6], utc(2026, 12, 3, 14, 15));
        assert_eq!(seen[7], utc(2026, 12, 3, 14, 30));
    }

    /// A grain's bars still to come skip the afternoon it is shut: after the 14:00 New York bar of
    /// corn the next opens at 20:00, nineteen bars to the day.
    #[test]
    fn a_grains_bars_skip_its_closed_hours() {
        let hourly = calendar(Grid::Grains, Timeframe::HOUR_1);
        // Tuesday 2026-12-01, 14:00 New York (19:00 UTC); 20:00 that evening is 01:00 UTC.
        let last = utc(2026, 12, 1, 19, 0);
        let open = utc(2026, 12, 2, 1, 0);
        assert_eq!(hourly.after(last, 1.0), open);
        assert_eq!(hourly.steps(last, open), 1.0);
        assert_eq!(hourly.after(open, -1.0), last);
        // The morning break leaves a bar: 08:00 holds the session's last 45 minutes, 09:00 its
        // first half hour.
        assert_eq!(
            hourly.after(utc(2026, 12, 2, 13, 0), 1.0),
            utc(2026, 12, 2, 14, 0)
        );
        assert_eq!(hourly.after(open, 19.0), utc(2026, 12, 3, 1, 0));
    }

    /// A future's hour of break leaves no bar, and a pair keeps all twenty-four.
    #[test]
    fn a_futures_break_and_a_pairs_day_count_their_bars() {
        let gold = calendar(Grid::Globex, Timeframe::HOUR_1);
        // Tuesday 16:00 New York (21:00 UTC); the market is back at 18:00.
        let last = utc(2026, 12, 1, 21, 0);
        let open = utc(2026, 12, 1, 23, 0);
        assert_eq!(gold.after(last, 1.0), open);
        assert_eq!(gold.after(open, 23.0), utc(2026, 12, 2, 23, 0));
        let pair = calendar(Grid::Forex, Timeframe::HOUR_1);
        assert_eq!(pair.after(last, 1.0), utc(2026, 12, 1, 22, 0));
        assert_eq!(
            pair.after(utc(2026, 12, 1, 22, 0), 24.0),
            utc(2026, 12, 2, 22, 0)
        );
    }

    /// Whatever the grid and the length, bars still to come read back as the bars they are, each
    /// a bucket the market trades in, and none that trades is left out.
    #[test]
    fn the_bars_to_come_are_the_buckets_the_market_trades_in() {
        for grid in [Grid::Forex, Grid::Globex, Grid::Grains] {
            for tf in [
                Timeframe::MINUTE_30,
                Timeframe::HOUR_1,
                timeframe(2, TimeUnit::Hour),
                timeframe(3, TimeUnit::Hour),
                Timeframe::HOUR_4,
                timeframe(7, TimeUnit::Hour),
            ] {
                let calendar = calendar(grid, tf);
                let trades = |start: i64| {
                    (start..grid.next_bucket_start_ms(tf, start))
                        .step_by(300_000)
                        .any(|t| grid.trades_at(t))
                };
                // Wednesday 2026-12-02, 10:00 New York, into the week after the next.
                let from = grid.bucket_start_ms(tf, utc(2026, 12, 2, 15, 0));
                let mut at = from;
                for step in 1..300 {
                    loop {
                        at = grid.next_bucket_start_ms(tf, at);
                        if trades(at) {
                            break;
                        }
                    }
                    let n = f64::from(step);
                    assert_eq!(calendar.after(from, n), at, "{grid:?} {tf:?} {step}");
                    assert_eq!(calendar.steps(from, at), n, "{grid:?} {tf:?} {step}");
                    assert_eq!(calendar.after(at, -n), from, "{grid:?} {tf:?} -{step}");
                }
            }
        }
    }

    #[test]
    fn a_day_or_longer_bar_is_called_by_its_date_a_stocks_by_its_first_session() {
        let day = |month, day| Some(days_from_civil(2026, month, day));
        let daily = calendar(Grid::UsEquities, Timeframe::DAY_1);
        // Stamped at UTC midnight and at New York midnight; 09:30 New York is 14:30 UTC.
        for stamp in [utc(2026, 12, 22, 0, 0), utc(2026, 12, 22, 5, 0)] {
            assert_eq!(daily.opens_at(stamp), utc(2026, 12, 22, 14, 30));
            assert_eq!(daily.trading_date(stamp), day(12, 22));
            assert_eq!(daily.trading_date(daily.opens_at(stamp)), day(12, 22));
        }
        // A daily bar there is on a day the rules call shut (Saturday, Labor Day) keeps its date.
        for date in [5, 7] {
            assert_eq!(daily.trading_date(utc(2026, 9, date, 0, 0)), day(9, date));
            assert_eq!(
                daily.opens_at(utc(2026, 9, date, 0, 0)),
                utc(2026, 9, date, 13, 30)
            );
        }
        // Monday 7 September is Labor Day: the week opens on Tuesday.
        let weekly = calendar(Grid::UsEquities, Timeframe::WEEK_1);
        assert_eq!(weekly.trading_date(utc(2026, 9, 7, 4, 0)), day(9, 8));
        // A shorter bar is told by its moment.
        let hourly = calendar(Grid::UsEquities, Timeframe::HOUR_1);
        assert_eq!(hourly.trading_date(utc(2026, 12, 22, 14, 30)), None);
        // Another market's day is dated too, and nothing moves its open.
        let crypto = calendar(Grid::Utc, Timeframe::DAY_1);
        assert_eq!(crypto.trading_date(utc(2026, 12, 22, 0, 0)), day(12, 22));
        assert_eq!(
            crypto.opens_at(utc(2026, 12, 22, 0, 0)),
            utc(2026, 12, 22, 0, 0)
        );
        // A currency day opens the evening before the date it is called by.
        let currency = calendar(Grid::Forex, Timeframe::DAY_1);
        assert_eq!(currency.trading_date(utc(2026, 12, 21, 22, 0)), day(12, 22));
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
    /// York): the bars ahead that a time reaches. The weekends hold none; 25 December and 1 January
    /// are bars like any other.
    #[test]
    fn a_time_reaches_the_forex_bar_tradingview_puts_it_on() {
        let last = utc(2026, 12, 3, 22, 0);
        let hourly = calendar(Grid::Forex, Timeframe::HOUR_1);
        for (to, bars) in [
            (utc(2026, 12, 6, 23, 0), 25),
            (utc(2026, 12, 7, 17, 0), 43),
            (utc(2026, 12, 11, 17, 0), 139),
            (utc(2026, 12, 24, 23, 0), 361),
            (utc(2026, 12, 31, 23, 0), 481),
            (utc(2027, 3, 1, 17, 0), 1483),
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

    /// Yahoo writes a future's or a pair's day at the UTC midnight of its trading date, hours after
    /// it opened, and those hours are one more or less once New York changes its clocks.
    #[test]
    fn a_day_written_by_its_trading_date_keeps_that_stamp_across_a_clock_change() {
        for grid in [Grid::Globex, Grid::Forex] {
            let daily = calendar(grid, Timeframe::DAY_1);
            // New York moved its clocks on 14 March and on 7 November 2027.
            for (friday, monday) in [
                (utc(2027, 3, 12, 0, 0), utc(2027, 3, 15, 0, 0)),
                (utc(2027, 11, 5, 0, 0), utc(2027, 11, 8, 0, 0)),
            ] {
                assert_eq!(daily.after(friday, 1.0), monday, "{grid:?}");
                assert_eq!(daily.after(monday, -1.0), friday, "{grid:?}");
                assert_eq!(daily.steps(friday, monday), 1.0, "{grid:?}");
                assert_eq!(daily.bars_to_reach(friday, monday), 1, "{grid:?}");
            }
        }
    }

    fn resolved(calendar: Calendar, time: i64) -> (i64, bool) {
        let Resolved { at, is_date } = calendar.resolve(time);
        (at, is_date)
    }

    /// A stock's day is stamped at New York midnight (Alpaca) or UTC midnight (Yahoo): either is
    /// the date's session, and a date with none is the next session's.
    #[test]
    fn a_stocks_date_is_its_first_session() {
        for timeframe in [Timeframe::HOUR_1, Timeframe::DAY_1, Timeframe::WEEK_1] {
            let calendar = calendar(Grid::UsEquities, timeframe);
            for (stamp, session) in [
                // A Thursday in winter.
                (utc(2026, 12, 3, 5, 0), utc(2026, 12, 3, 14, 30)),
                (utc(2026, 12, 3, 0, 0), utc(2026, 12, 3, 14, 30)),
                // The week of Labor Day, and August, which began on a Saturday.
                (utc(2026, 9, 7, 4, 0), utc(2026, 9, 8, 13, 30)),
                (utc(2026, 8, 1, 0, 0), utc(2026, 8, 3, 13, 30)),
            ] {
                assert_eq!(resolved(calendar, stamp), (session, true), "{timeframe:?}");
            }
        }
    }

    #[test]
    fn a_moment_of_trading_is_itself_among_hours_and_its_date_among_days() {
        let moment = utc(2026, 12, 3, 16, 45);
        let hourly = calendar(Grid::UsEquities, Timeframe::HOUR_1);
        assert_eq!(resolved(hourly, moment), (moment, false));
        let daily = calendar(Grid::UsEquities, Timeframe::DAY_1);
        assert_eq!(
            resolved(daily, moment),
            (utc(2026, 12, 3, 14, 30), false),
            "the session of that day"
        );
        // 19:30 on Wednesday in New York is Thursday in UTC.
        let evening = utc(2026, 12, 3, 0, 30);
        assert_eq!(resolved(daily, evening).0, utc(2026, 12, 2, 14, 30));
        // From 20:00 on it is the night of a 24 hour chart, which counts for Thursday.
        let night = utc(2026, 12, 3, 1, 0);
        assert_eq!(resolved(daily, night).0, utc(2026, 12, 3, 14, 30));
        // Midnight UTC is 19:00 there, a bar of the extended hours.
        let extended = calendar(Grid::UsExtended, Timeframe::HOUR_1);
        let bar = utc(2026, 12, 3, 0, 0);
        assert_eq!(resolved(extended, bar), (bar, false));
    }

    #[test]
    fn a_forex_evening_counts_for_the_next_date_and_a_weekend_date_for_monday() {
        // Sunday 18:00 New York opens Monday.
        let sunday = utc(2026, 12, 6, 23, 0);
        let daily = calendar(Grid::Globex, Timeframe::DAY_1);
        assert_eq!(resolved(daily, sunday), (utc(2026, 12, 7, 0, 0), false));
        let hourly = calendar(Grid::Globex, Timeframe::HOUR_1);
        assert_eq!(resolved(hourly, sunday), (sunday, false));
        // 1 August 2026 is a Saturday.
        let weekly = calendar(Grid::WeekdayUtc, Timeframe::WEEK_1);
        let first = utc(2026, 8, 1, 0, 0);
        assert_eq!(resolved(weekly, first), (utc(2026, 8, 3, 0, 0), true));
        let crypto = calendar(Grid::Utc, Timeframe::WEEK_1);
        assert_eq!(resolved(crypto, first), (first, true));
    }
}
