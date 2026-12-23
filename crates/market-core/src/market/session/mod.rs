//! The regular US equity session in New York time: Monday to Friday, 09:30 to 16:00, to 13:00 on
//! the exchanges' half days ([`is_early_close`]), with the clock changes New York made at the time
//! ([`eastern_offset_ms`]).
//!
//! A half day needs its close, since trades go on being reported after it. The bar grid,
//! [`is_open`] and Pine's `session.*` count a holiday as a weekday; what must know when trading
//! really stopped, or how many bars lie between two moments, asks [`is_trading_day`].
//!
//! A chart may show more of a stock's day than the regular session ([`SessionMode`]).
//!
//! The forex trading day, which rolls over at 17:00 New York on the same clock, is [`forex`].

pub mod forex;
mod toronto;

use crate::calendar::{civil_from_days, days_from_civil};
use crate::market::bucket::Grid;
use crate::market::quote::ExtendedSession;
use serde::{Deserialize, Serialize};
use std::ops::Range;
use std::sync::LazyLock;

const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 86_400_000;
const MONDAY: i64 = 0;
const THURSDAY: i64 = 3;
const FRIDAY: i64 = 4;
const SATURDAY: i64 = 5;
const SUNDAY: i64 = 6;

/// The session opens this far into the New York day: 09:30.
pub const OPEN_MS: i64 = 9 * HOUR_MS + HOUR_MS / 2;
/// A full session closes this far into the New York day: 16:00.
pub const CLOSE_MS: i64 = 16 * HOUR_MS;
/// A half day closes this far into the New York day: 13:00.
pub const EARLY_CLOSE_MS: i64 = 13 * HOUR_MS;
/// The pre market begins this far into the New York day: 04:00.
pub const PRE_MARKET_MS: i64 = 4 * HOUR_MS;
/// The post market ends this far into the New York day, and the next day's night begins: 20:00.
pub const NIGHT_MS: i64 = 20 * HOUR_MS;
const LATE_REPORT_MS: i64 = 60_000;

/// Which hours of a US stock an intraday chart shows, as TradingView's session menu lists them.
/// A day, week or month is the regular session's whatever is chosen.
#[derive(
    Clone, Copy, Debug, Default, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize,
)]
pub enum SessionMode {
    /// 09:30 to 16:00 New York.
    #[default]
    Regular,
    /// 04:00 to 20:00: the pre and post market too.
    Extended,
    /// 20:00 to 20:00: the night as well, the off-exchange venues' included.
    Hours24,
    /// 21:00 to 20:00: the night the exchanges themselves trade.
    Hours23,
}

impl SessionMode {
    pub fn is_regular(&self) -> bool {
        *self == Self::Regular
    }

    /// Where a stock's intraday buckets are cut when its chart shows these hours.
    pub fn grid(self) -> Grid {
        match self {
            Self::Regular => Grid::UsEquities,
            Self::Extended => Grid::UsExtended,
            Self::Hours24 => Grid::Us24h,
            Self::Hours23 => Grid::Us23h,
        }
    }
}

/// Cboe starts calculating `^VIX` this far into the New York day: 03:15.
pub const CBOE_OPEN_MS: i64 = 3 * HOUR_MS + HOUR_MS / 4;
/// How long after the stock close Cboe goes on calculating it: to 16:15, 13:15 on a half day.
pub const CBOE_LATE_MS: i64 = HOUR_MS / 4;

/// UTC offset of America/New_York at `t_ms`, in milliseconds: -5 h, or -4 h during daylight time
/// ([`daylight_time`]).
pub fn eastern_offset_ms(t_ms: i64) -> i64 {
    let (year, ..) = civil_from_days(t_ms.div_euclid(DAY_MS));
    if daylight_time(year).contains(&t_ms) {
        -4 * HOUR_MS
    } else {
        -5 * HOUR_MS
    }
}

/// When New York kept daylight time in `year`, in UTC milliseconds: since 2007 from 02:00 on the
/// second Sunday of March to 02:00 on the first Sunday of November, before that on the dates of
/// the law of the day. The app tests these against the zone database for every hour since 1918.
fn daylight_time(year: i64) -> Range<i64> {
    // The changes in UTC: 02:00 EST is 07:00 UTC in spring, 02:00 EDT is 06:00 UTC in autumn.
    let spring = |day: i64| day * DAY_MS + 7 * HOUR_MS;
    let autumn = |day: i64| day * DAY_MS + 6 * HOUR_MS;
    let (from, to) = match year {
        ..1918 => return 0..0,
        // War time ran from February 1942 to September 1945 without a break.
        1942 => return spring(days_from_civil(1942, 2, 9))..i64::MAX,
        1943 | 1944 => return i64::MIN..i64::MAX,
        1945 => return i64::MIN..autumn(days_from_civil(1945, 9, 30)),
        1918..=1920 => (last_sunday(year, 3), last_sunday(year, 10)),
        // New York's own rule ended in September until 1954.
        1921..=1954 => (last_sunday(year, 4), last_sunday(year, 9)),
        // The oil crisis started these two early.
        1974 => (days_from_civil(1974, 1, 6), last_sunday(year, 10)),
        1975 => (last_sunday(year, 2), last_sunday(year, 10)),
        1955..=1986 => (last_sunday(year, 4), last_sunday(year, 10)),
        1987..=2006 => (nth_sunday(year, 4, 1), last_sunday(year, 10)),
        _ => (nth_sunday(year, 3, 2), nth_sunday(year, 11, 1)),
    };
    spring(from)..autumn(to)
}

/// Days since the epoch of the last Sunday of a month, January to November.
fn last_sunday(year: i64, month: i64) -> i64 {
    nth_sunday(year, month + 1, 1) - 7
}

/// Days since the epoch of the `nth` Sunday of a month.
pub(crate) fn nth_sunday(year: i64, month: i64, nth: i64) -> i64 {
    nth_weekday(year, month, SUNDAY, nth)
}

/// Days since the epoch of the `nth` `wanted` weekday of a month.
fn nth_weekday(year: i64, month: i64, wanted: i64, nth: i64) -> i64 {
    let first = days_from_civil(year, month, 1);
    first + (wanted - weekday(first)).rem_euclid(7) + (nth - 1) * 7
}

/// The weekday of `day` (days since the epoch), Monday = 0. 1970-01-01 was a Thursday.
fn weekday(day: i64) -> i64 {
    (day + 3).rem_euclid(7)
}

/// The New York calendar day (days since the epoch) that holds `t_ms`.
pub fn local_day(t_ms: i64) -> i64 {
    (t_ms + eastern_offset_ms(t_ms)).div_euclid(DAY_MS)
}

/// The trading date (days since the epoch) of the bar stamped `open_time`. A US stock's bar is
/// stamped at New York midnight (Alpaca's day, week and month), at UTC midnight (a length folded
/// from them, like `3M`) or inside its session, and all three fall on the bar's date in UTC. Not
/// [`local_day`]: a UTC midnight is still the evening before in New York.
pub fn bar_day(open_time: i64) -> i64 {
    open_time.div_euclid(DAY_MS)
}

/// When the bar ending at `close_time` stopped trading: the close of the last session that had
/// opened by then, or the bar's own end where that is earlier. A bar of a day or longer ends with
/// its calendar period (the next bar's stamp), hours or a weekend after its last trade, so its
/// `close_time` is not what was known when it closed.
pub fn traded_until(close_time: i64) -> i64 {
    let mut day = local_day(close_time);
    // Across the spring clock change a stock's week ends just after midnight on Monday.
    while !is_trading_day(day) || open_ms(day) > close_time {
        day -= 1;
    }
    close_time.min(close_ms(day))
}

/// Whether the New York day `day` is a weekday.
pub fn is_weekday(day: i64) -> bool {
    weekday(day) < SATURDAY
}

/// Whether the exchange trades on New York day `day`: a weekday that is no [`is_holiday`].
pub fn is_trading_day(day: i64) -> bool {
    is_weekday(day) && !is_holiday(day)
}

/// Whether the exchange is shut all day for a holiday on `day`, by the rules of the NYSE
/// calendar. A holiday on a weekend is taken on the nearest weekday, except that New Year's Day
/// on a Saturday is not taken at all. Closures the exchanges call once are not in it.
pub fn is_holiday(day: i64) -> bool {
    holidays().binary_search(&day).is_ok()
}

/// The years holidays and half days are listed for: from the founding of the exchange's constituted board to a
/// century and more ahead.
const HOLIDAY_YEARS: std::ops::RangeInclusive<i64> = 1817..=2199;

/// Every holiday ([`is_holiday`]) of [`HOLIDAY_YEARS`], in order, as days since the epoch. Listed
/// once: counting bars asks for the holidays before a day many times a frame.
pub fn holidays() -> &'static [i64] {
    static HOLIDAYS: LazyLock<Vec<i64>> =
        LazyLock::new(|| HOLIDAY_YEARS.flat_map(rule_holidays).collect());
    &HOLIDAYS
}

fn rule_holidays(year: i64) -> impl Iterator<Item = i64> {
    // A date's day off: the Friday before a Saturday, the Monday after a Sunday.
    let taken = |month, date| {
        let day = days_from_civil(year, month, date);
        match weekday(day) {
            SATURDAY => day - 1,
            SUNDAY => day + 1,
            _ => day,
        }
    };
    let new_year = days_from_civil(year, 1, 1);
    let new_year = match weekday(new_year) {
        SATURDAY => None,
        _ => Some(taken(1, 1)),
    };
    [
        new_year,
        // Martin Luther King Jr. Day, since 1998.
        (year >= 1998).then(|| nth_weekday(year, 1, MONDAY, 3)),
        // Washington's Birthday, on its date until it moved to a Monday in 1971.
        Some(if year >= 1971 {
            nth_weekday(year, 2, MONDAY, 3)
        } else {
            taken(2, 22)
        }),
        // Good Friday.
        Some(easter(year) - 2),
        // Memorial Day, the last Monday of May since 1971 and 30 May before.
        Some(if year >= 1971 {
            nth_weekday(year, 6, MONDAY, 1) - 7
        } else {
            taken(5, 30)
        }),
        // Juneteenth, since 2022.
        (year >= 2022).then(|| taken(6, 19)),
        Some(taken(7, 4)),
        // Labor Day and Thanksgiving.
        Some(nth_weekday(year, 9, MONDAY, 1)),
        Some(nth_weekday(year, 11, THURSDAY, 4)),
        Some(taken(12, 25)),
    ]
    .into_iter()
    .flatten()
}

/// Easter Sunday of `year` in the Gregorian calendar, as days since the epoch.
fn easter(year: i64) -> i64 {
    let golden = year % 19;
    let (century, of_century) = (year / 100, year % 100);
    let solar = century - century / 4;
    let lunar = (century - (century + 8) / 25 + 1) / 3;
    // Days from 21 March to the full moon, then on to the Sunday after it.
    let moon = (19 * golden + solar - lunar + 15) % 30;
    let sunday = (32 + 2 * (century % 4) + 2 * (of_century / 4) - moon - of_century % 4) % 7;
    let late = (golden + 11 * moon + 22 * sunday) / 451;
    days_from_civil(year, 3, 22) + moon + sunday - 7 * late
}

/// Whether the session of New York day `day` closes at 13:00: the day after Thanksgiving, and
/// 3 July and 24 December when they fall Monday to Thursday (on a Friday the date is the holiday
/// itself). The rule of the NYSE calendar; closes the exchanges call once are not in it.
pub fn is_early_close(day: i64) -> bool {
    let (year, month, date) = civil_from_days(day);
    if !HOLIDAY_YEARS.contains(&year) {
        return false;
    }
    match (month, date) {
        (7, 3) | (12, 24) => weekday(day) < FRIDAY,
        (11, _) => day == nth_weekday(year, 11, THURSDAY, 4) + 1,
        _ => false,
    }
}

/// Whose days off and half days a session keeps. Every one of them runs on the New York clock,
/// which is Toronto's too.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum Exchanges {
    /// The US exchanges: [`is_holiday`] and [`is_early_close`].
    #[default]
    UnitedStates,
    /// The Toronto Stock Exchange and the TSX Venture Exchange.
    Toronto,
}

impl Exchanges {
    /// Every day shut for a holiday, in order, as days since the epoch.
    pub fn holidays(self) -> &'static [i64] {
        match self {
            Self::UnitedStates => holidays(),
            Self::Toronto => toronto::holidays(),
        }
    }

    /// Every half day, in order, as days since the epoch.
    pub fn early_closes(self) -> &'static [i64] {
        match self {
            Self::UnitedStates => early_closes(),
            Self::Toronto => toronto::early_closes(),
        }
    }

    pub fn is_holiday(self, day: i64) -> bool {
        self.holidays().binary_search(&day).is_ok()
    }

    pub fn is_trading_day(self, day: i64) -> bool {
        is_weekday(day) && !self.is_holiday(day)
    }

    pub fn is_early_close(self, day: i64) -> bool {
        self.early_closes().binary_search(&day).is_ok()
    }

    /// The instant the session of `day` closes (16:00, or 13:00 on a half day), in UTC
    /// milliseconds.
    pub fn close_ms(self, day: i64) -> i64 {
        let close = if self.is_early_close(day) {
            EARLY_CLOSE_MS
        } else {
            CLOSE_MS
        };
        local_instant(day, close)
    }
}

/// The instant New York day `day` begins, in UTC milliseconds: what a provider may stamp a daily,
/// weekly or monthly bar with. A day the clocks change on still begins at the old offset.
pub fn midnight_ms(day: i64) -> i64 {
    // 04:00 UTC is at or just before New York midnight, and before the hour of either change.
    day * DAY_MS - eastern_offset_ms(day * DAY_MS + 4 * HOUR_MS)
}

/// Every half day ([`is_early_close`]) of [`HOLIDAY_YEARS`], in order, as days since the epoch.
/// Listed once, like [`holidays`].
pub fn early_closes() -> &'static [i64] {
    static HALF_DAYS: LazyLock<Vec<i64>> = LazyLock::new(|| {
        HOLIDAY_YEARS
            .flat_map(|year| {
                [
                    days_from_civil(year, 7, 3),
                    nth_weekday(year, 11, THURSDAY, 4) + 1,
                    days_from_civil(year, 12, 24),
                ]
            })
            .filter(|&day| is_early_close(day))
            .collect()
    });
    &HALF_DAYS
}

/// The instant the session of New York day `day` opens (09:30), in UTC milliseconds. A weekend
/// has no session, but the instant is as defined for any day.
pub fn open_ms(day: i64) -> i64 {
    local_instant(day, OPEN_MS)
}

/// The instant the session of New York day `day` closes (16:00, or 13:00 on a half day), in UTC
/// milliseconds.
pub fn close_ms(day: i64) -> i64 {
    let close = if is_early_close(day) {
        EARLY_CLOSE_MS
    } else {
        CLOSE_MS
    };
    local_instant(day, close)
}

/// Whether the regular session is open at `t_ms`.
pub fn is_open(t_ms: i64) -> bool {
    let day = local_day(t_ms);
    is_weekday(day) && (open_ms(day)..close_ms(day)).contains(&t_ms)
}

/// The day a trade at `t_ms` counts for (days since the epoch): its New York day, or the next one
/// after 20:00, where the exchanges' night session and their trade date begin. 20:00 itself is
/// still the post market's last instant, and so is the minute after it where no night follows: a
/// late report of a Friday's last trade is stamped there.
pub fn trade_date(t_ms: i64) -> i64 {
    let day = local_day(t_ms);
    let past = t_ms - local_instant(day, NIGHT_MS);
    let late_report = past <= LATE_REPORT_MS && !is_trading_day(day + 1);
    day + i64::from(past > 0 && !late_report)
}

/// When the night that leads into the trade date `date` begins: 20:00 New York the evening before.
pub fn night_open_ms(date: i64) -> i64 {
    local_instant(date - 1, NIGHT_MS)
}

/// Which extended session a trade at `t_ms` was made in: the night, the pre market or the post
/// market of its [`trade_date`]. `None` inside the regular session, and where that date has none.
pub fn extended_session(t_ms: i64) -> Option<ExtendedSession> {
    let date = trade_date(t_ms);
    if !is_trading_day(date) {
        None
    } else if t_ms < local_instant(date, PRE_MARKET_MS) {
        Some(ExtendedSession::Overnight)
    } else if t_ms < open_ms(date) {
        Some(ExtendedSession::Pre)
    } else if t_ms >= close_ms(date) {
        Some(ExtendedSession::Post)
    } else {
        None
    }
}

/// Whether the exchange is trading its regular session at `t_ms`: [`is_open`], and not a holiday.
pub fn is_trading(t_ms: i64) -> bool {
    is_open(t_ms) && is_trading_day(local_day(t_ms))
}

/// The first regular session that opens after `t_ms`, in UTC milliseconds.
pub fn next_open_ms(t_ms: i64) -> i64 {
    let mut day = local_day(t_ms);
    while !is_trading_day(day) || open_ms(day) <= t_ms {
        day += 1;
    }
    open_ms(day)
}

/// UTC milliseconds of the New York wall-clock time `ms_of_day` on `day`; a negative one is that
/// long before the day's midnight, the evening a night session opens on. The offset is the one in
/// force at noon that day: a clock change happens at 02:00 on a Sunday, which opens no session.
pub fn local_instant(day: i64, ms_of_day: i64) -> i64 {
    let noon_utc = day * DAY_MS + 17 * HOUR_MS;
    day * DAY_MS + ms_of_day - eastern_offset_ms(noon_utc)
}

#[cfg(test)]
mod tests;
