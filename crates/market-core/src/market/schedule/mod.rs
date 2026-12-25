//! When an exchange trades: a week of sessions written on a clock. One type for every exchange
//! whose hours are not a session grid's (`Grid::is_us_session`, which also knows its holidays and
//! half days), so that a new exchange is data and not another branch. Which market keeps which is
//! `DataSource::schedule`.
//!
//! A schedule may name a [`Calendar`] of the days its exchange is shut or closes early; without
//! one (every exchange but Borsa Istanbul so far) holidays are not modeled and count as the day of
//! the week they fall on.

mod bist;

#[cfg(test)]
mod tests;

use crate::calendar::{civil_from_days, days_from_civil};
use crate::market::bucket::{
    ISTANBUL_ZONE, MOSCOW_ZONE, RIYADH_ZONE, VIETNAM_ZONE, ZoneRules, gcd,
};
use crate::market::session::eastern_offset_ms;

const DAY_MS: i64 = 86_400_000;
const HOUR_MS: i64 = 3_600_000;
const MINUTE_MS: i64 = 60_000;

/// Days of the week, a bit each from Monday (bit 0) to Sunday (bit 6).
type Days = u8;
const MONDAY_TO_FRIDAY: Days = 0b001_1111;
const SUNDAY_TO_THURSDAY: Days = 0b100_1111;
const WEEKEND: Days = 0b110_0000;

/// How much of a week a market trades, its holidays not counted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OpenWeek {
    /// How long it is open.
    pub ms: i64,
    /// On how many days.
    pub days: i64,
}

/// The clock a schedule's sessions are written on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Clock {
    /// A zone held as data.
    Zone(&'static ZoneRules),
    /// Central European time: UTC+1, UTC+2 in summer, by the European Union's rule.
    CentralEurope,
    /// New York's: UTC-5, UTC-4 in summer, by the United States' rule.
    NewYork,
}

impl Clock {
    /// The clock's reading at the instant `utc_ms`, as milliseconds since the epoch of that clock.
    pub fn local_ms(self, utc_ms: i64) -> i64 {
        match self {
            Self::Zone(zone) => zone.local_ms(utc_ms),
            Self::CentralEurope => utc_ms + central_europe_offset_ms(utc_ms),
            Self::NewYork => utc_ms + eastern_offset_ms(utc_ms),
        }
    }
}

/// A session held on each of `days`, from `open` up to `close`, both into the day.
#[derive(Debug, Eq, PartialEq)]
struct Window {
    days: Days,
    open: i64,
    close: i64,
}

/// What an exchange does on a day of its calendar.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Day {
    /// Its sessions as the week says.
    Regular,
    /// Shut all day.
    Shut,
    /// Every session ends by this time into the day (and one that starts after it does not run).
    Early(i64),
}

/// The days an exchange is shut or closes early, beside its weekly sessions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Calendar {
    /// Holidays are not modeled.
    None,
    /// Borsa Istanbul's ([`bist`]).
    Bist,
}

impl Calendar {
    /// The last year whose religious holidays the calendar holds, where it has a table of them.
    fn last_year(self) -> Option<i64> {
        match self {
            Self::None => None,
            Self::Bist => Some(bist::last_year()),
        }
    }

    /// What the exchange does on the day `day` of its clock (days since the epoch).
    fn day(self, day: i64) -> Day {
        match self {
            Self::None => Day::Regular,
            Self::Bist => bist::day(day),
        }
    }
}

/// The sessions of an exchange's week.
#[derive(Debug, Eq, PartialEq)]
pub struct Schedule {
    clock: Clock,
    windows: &'static [Window],
    calendar: Calendar,
}

impl Schedule {
    /// Whether the exchange trades at `t_ms`: from each session's open up to its close.
    pub fn is_open(&self, t_ms: i64) -> bool {
        self.sessions_at(t_ms)
            .any(|(open, close, into_day)| (open..close).contains(&into_day))
    }

    /// How much of its week the exchange trades.
    pub fn open_week(&self) -> OpenWeek {
        OpenWeek {
            ms: self
                .windows
                .iter()
                .map(|window| (window.close - window.open) * i64::from(window.days.count_ones()))
                .sum(),
            days: self
                .windows
                .iter()
                .fold(0, |days, window| days | window.days)
                .count_ones()
                .into(),
        }
    }

    /// The last year whose religious holidays the schedule's calendar holds; `None` without a
    /// table. A later year reads as having none, so whatever tests the calendar against the
    /// clock asks this.
    pub fn calendar_last_year(&self) -> Option<i64> {
        self.calendar.last_year()
    }

    /// The longest length, an hour at most, that fits a whole number of times between a UTC
    /// midnight and every moment a session opens or shuts.
    pub(crate) fn step_ms(&self) -> i64 {
        let clock = match self.clock {
            Clock::Zone(zone) => zone.step_ms(),
            // Whole hours from UTC.
            Clock::CentralEurope | Clock::NewYork => HOUR_MS,
        };
        self.windows
            .iter()
            .flat_map(|window| [window.open, window.close])
            .fold(clock, gcd)
    }

    /// Whether a session shuts at the very moment `t_ms`.
    pub fn is_close(&self, t_ms: i64) -> bool {
        self.sessions_at(t_ms)
            .any(|(_, close, into_day)| close == into_day)
    }

    /// The sessions of the clock's day that holds `t_ms` as their open and close, each with how
    /// far into that day it is. None on a day the calendar shuts the exchange; on an early close
    /// a session ends where the day does.
    fn sessions_at(&self, t_ms: i64) -> impl Iterator<Item = (i64, i64, i64)> {
        let local = self.clock.local_ms(t_ms);
        let number = local.div_euclid(DAY_MS);
        // 1970-01-01 (day 0) was a Thursday, which is 3 from Monday.
        let day = 1 << (number + 3).rem_euclid(7);
        let into_day = local.rem_euclid(DAY_MS);
        let kind = self.calendar.day(number);
        self.windows
            .iter()
            .filter(move |window| window.days & day != 0 && kind != Day::Shut)
            .map(move |window| match kind {
                Day::Early(end) => (window.open, window.close.min(end), into_day),
                _ => (window.open, window.close, into_day),
            })
    }
}

const fn at(hour: i64, minute: i64) -> i64 {
    hour * HOUR_MS + minute * MINUTE_MS
}

const fn window(days: Days, open: i64, close: i64) -> Window {
    Window { days, open, close }
}

/// The continuous session of Paris, Amsterdam, Brussels, Frankfurt's Xetra, Milan, Madrid,
/// Vienna and Zurich.
pub static CENTRAL_EUROPE: Schedule = Schedule {
    clock: Clock::CentralEurope,
    windows: &[window(MONDAY_TO_FRIDAY, at(9, 0), at(17, 30))],
    calendar: Calendar::None,
};

/// The Saudi Exchange (Tadawul): continuous trading, Sunday to Thursday. Yahoo Finance reports
/// this as the market's regular session (measured 2026-12-15, `2222.SR`).
pub static TADAWUL: Schedule = Schedule {
    clock: Clock::Zone(&RIYADH_ZONE),
    windows: &[window(SUNDAY_TO_THURSDAY, at(10, 0), at(15, 0))],
    calendar: Calendar::None,
};

/// HOSE, HNX and UPCOM: a morning and an afternoon session, the opening and closing auctions
/// inside them and no trade over lunch.
pub static VIETNAM: Schedule = Schedule {
    clock: Clock::Zone(&VIETNAM_ZONE),
    windows: &[
        window(MONDAY_TO_FRIDAY, at(9, 0), at(11, 30)),
        window(MONDAY_TO_FRIDAY, at(13, 0), at(14, 45)),
    ],
    calendar: Calendar::None,
};

/// The Moscow Exchange's shares: a morning, a main (its closing auction inside it) and an evening
/// session on weekdays with short breaks between them, and one session at the weekend.
pub static MOEX: Schedule = Schedule {
    clock: Clock::Zone(&MOSCOW_ZONE),
    windows: &[
        window(MONDAY_TO_FRIDAY, at(6, 50), at(9, 50)),
        window(MONDAY_TO_FRIDAY, at(9, 50), at(18, 50)),
        window(MONDAY_TO_FRIDAY, at(19, 5), at(23, 50)),
        window(WEEKEND, at(9, 50), at(19, 0)),
    ],
    calendar: Calendar::None,
};

/// The Bolsa de Valores de Colombia's shares. The exchange moves its hours with US summer time,
/// keeping New York's: 09:30 to 16:00 in Bogotá in winter, 08:30 to 15:00 in summer (measured
/// 2026-12-18 on Yahoo's bars of `ECOPETROL.CL`).
pub static BVC: Schedule = Schedule {
    clock: Clock::NewYork,
    windows: &[window(MONDAY_TO_FRIDAY, at(9, 30), at(16, 0))],
    calendar: Calendar::None,
};

/// Borsa Istanbul's shares: the continuous session, weekdays 10:00 to 18:00 in Istanbul (the
/// opening auction before it and the closing session after it are not counted). The hours are the
/// exchange's published ones; its holidays and half days are its calendar's ([`bist`]).
pub static BIST: Schedule = Schedule {
    clock: Clock::Zone(&ISTANBUL_ZONE),
    windows: &[window(MONDAY_TO_FRIDAY, at(10, 0), at(18, 0))],
    calendar: Calendar::Bist,
};

/// Central European time's offset from UTC at `t_ms`: one hour, two from the last Sunday of March
/// to the last Sunday of October, both changes at 01:00 UTC.
fn central_europe_offset_ms(t_ms: i64) -> i64 {
    let (year, ..) = civil_from_days(t_ms.div_euclid(DAY_MS));
    let change = |month| last_sunday(year, month) * DAY_MS + HOUR_MS;
    if (change(3)..change(10)).contains(&t_ms) {
        2 * HOUR_MS
    } else {
        HOUR_MS
    }
}

/// Days since the epoch of the last Sunday of a month before December.
fn last_sunday(year: i64, month: i64) -> i64 {
    let last = days_from_civil(year, month + 1, 1) - 1;
    last - (last + 4).rem_euclid(7)
}
