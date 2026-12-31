//! When an exchange trades: a week of sessions written on a clock. One type for every exchange
//! whose hours are not a session grid's (`Grid::is_us_session`, which also knows its holidays and
//! half days), so that a new exchange is data and not another branch. Which market keeps which is
//! `DataSource::schedule`.
//!
//! Holidays are not modeled: they count as the day of the week they fall on.

#[cfg(test)]
mod tests;

use crate::calendar::{civil_from_days, days_from_civil};
use crate::market::bucket::{
    HONG_KONG_ZONE, KOLKATA_ZONE, MOSCOW_ZONE, RIYADH_ZONE, TAIPEI_ZONE, TOKYO_ZONE, VIETNAM_ZONE,
    ZoneRules, gcd,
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

/// The sessions of an exchange's week.
#[derive(Debug, Eq, PartialEq)]
pub struct Schedule {
    clock: Clock,
    windows: &'static [Window],
}

impl Schedule {
    /// Whether the exchange trades at `t_ms`: from each session's open up to its close.
    pub fn is_open(&self, t_ms: i64) -> bool {
        self.sessions_at(t_ms)
            .any(|(window, into_day)| (window.open..window.close).contains(&into_day))
    }

    /// Whether the date that holds `t_ms` has a session and, at `now_ms`, none of it has opened
    /// yet. A date the week does not name (a special weekend session) is never one.
    pub fn is_before_open(&self, t_ms: i64, now_ms: i64) -> bool {
        let date = self.clock.local_ms(t_ms).div_euclid(DAY_MS);
        let day = 1 << (date + 3).rem_euclid(7);
        self.windows
            .iter()
            .filter(|window| window.days & day != 0)
            .map(|window| window.open)
            .min()
            .is_some_and(|open| self.clock.local_ms(now_ms) < date * DAY_MS + open)
    }

    /// The last session close after `from_ms` and no later than a session of a date before
    /// `to_ms`: where the trading of a bar that runs from one to the other ends. `None` where no
    /// session of those dates closes after `from_ms`.
    pub fn last_close_ms(&self, from_ms: i64, to_ms: i64) -> Option<i64> {
        let from = self.clock.local_ms(from_ms);
        let last = self.clock.local_ms(to_ms - 1);
        let close = (from.div_euclid(DAY_MS)..=last.div_euclid(DAY_MS))
            .flat_map(|date| {
                let day = 1 << (date + 3).rem_euclid(7);
                self.windows
                    .iter()
                    .filter(move |window| window.days & day != 0)
                    .map(move |window| date * DAY_MS + window.close)
            })
            .filter(|close| *close > from)
            .max()?;
        Some(from_ms + (close - from))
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

    /// Whether the date that holds `t_ms` has had a session shut by then and none trades. A day
    /// the week does not name (a special weekend session) has none.
    pub fn is_after_close(&self, t_ms: i64) -> bool {
        !self.is_open(t_ms)
            && self
                .sessions_at(t_ms)
                .any(|(window, into_day)| into_day >= window.close)
    }

    /// Whether a session shuts at the very moment `t_ms`.
    pub fn is_close(&self, t_ms: i64) -> bool {
        self.sessions_at(t_ms)
            .any(|(window, into_day)| window.close == into_day)
    }

    /// The sessions of the clock's day that holds `t_ms`, each with how far into that day it is.
    fn sessions_at(&self, t_ms: i64) -> impl Iterator<Item = (&Window, i64)> {
        let local = self.clock.local_ms(t_ms);
        // 1970-01-01 (day 0) was a Thursday, which is 3 from Monday.
        let day = 1 << (local.div_euclid(DAY_MS) + 3).rem_euclid(7);
        let into_day = local.rem_euclid(DAY_MS);
        self.windows
            .iter()
            .filter(move |window| window.days & day != 0)
            .map(move |window| (window, into_day))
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
};

/// The National Stock Exchange of India: continuous trading, its pre-open auction not counted.
/// Yahoo Finance reports this as the regular session (measured 2026-12-25, `RELIANCE.NS`).
pub static NSE: Schedule = Schedule {
    clock: Clock::Zone(&KOLKATA_ZONE),
    windows: &[window(MONDAY_TO_FRIDAY, at(9, 15), at(15, 30))],
};

/// The Saudi Exchange (Tadawul): continuous trading, Sunday to Thursday. Yahoo Finance reports
/// this as the market's regular session (measured 2026-12-15, `2222.SR`).
pub static TADAWUL: Schedule = Schedule {
    clock: Clock::Zone(&RIYADH_ZONE),
    windows: &[window(SUNDAY_TO_THURSDAY, at(10, 0), at(15, 0))],
};

/// HOSE, HNX and UPCOM: a morning and an afternoon session, the opening and closing auctions
/// inside them and no trade over lunch.
pub static VIETNAM: Schedule = Schedule {
    clock: Clock::Zone(&VIETNAM_ZONE),
    windows: &[
        window(MONDAY_TO_FRIDAY, at(9, 0), at(11, 30)),
        window(MONDAY_TO_FRIDAY, at(13, 0), at(14, 45)),
    ],
};

/// The Taiwan Stock Exchange and the Taipei Exchange: one session, its closing auction (13:25 to
/// 13:30) inside it.
pub static TAIWAN: Schedule = Schedule {
    clock: Clock::Zone(&TAIPEI_ZONE),
    windows: &[window(MONDAY_TO_FRIDAY, at(9, 0), at(13, 30))],
};

/// The Tokyo Stock Exchange since 5 November 2024, when its close moved from 15:00 to 15:30. The
/// closing auction (15:25 to 15:30) is inside, and there is no trade over lunch.
pub static TOKYO: Schedule = Schedule {
    clock: Clock::Zone(&TOKYO_ZONE),
    windows: &[
        window(MONDAY_TO_FRIDAY, at(9, 0), at(11, 30)),
        window(MONDAY_TO_FRIDAY, at(12, 30), at(15, 30)),
    ],
};

/// The Hong Kong exchange: no trade over lunch, and the closing auction (16:00 to 16:10) inside the
/// afternoon session. Its half days, which end at noon, are holidays' eves and not modeled.
pub static HONG_KONG: Schedule = Schedule {
    clock: Clock::Zone(&HONG_KONG_ZONE),
    windows: &[
        window(MONDAY_TO_FRIDAY, at(9, 30), at(12, 0)),
        window(MONDAY_TO_FRIDAY, at(13, 0), at(16, 10)),
    ],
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
};

/// The Bolsa de Valores de Colombia's shares. The exchange moves its hours with US summer time,
/// keeping New York's: 09:30 to 16:00 in Bogotá in winter, 08:30 to 15:00 in summer (measured
/// 2026-12-18 on Yahoo's bars of `ECOPETROL.CL`).
pub static BVC: Schedule = Schedule {
    clock: Clock::NewYork,
    windows: &[window(MONDAY_TO_FRIDAY, at(9, 30), at(16, 0))],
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
