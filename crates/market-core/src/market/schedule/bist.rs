//! The days Borsa Istanbul's equity market is shut or closes early.
//!
//! The national holidays fall on fixed dates, so they are a rule and hold in any year: 1 January,
//! 23 April, 1 May, 19 May, 15 July, 30 August and 29 October, with the eve of Republic Day,
//! 28 October, a half day. The religious holidays follow the lunar calendar and Turkey's
//! announcement, so they are a table, [`BAYRAMS`]: **a year that is not in it has none, and the
//! exchange reads as open on them. Add the next year when Borsa Istanbul publishes its holiday
//! schedule (the "Equity Market Holiday Schedule" appendix, each December).**
//!
//! Checked 2026-12-21 against the exchange's 2026 schedule (every date below) and against
//! Yahoo Finance's bars of `THYAO.IS`: no bar on any closed weekday of 2026, one on each half day
//! ending with the 12:30 half hour, so a half day closes at 13:00 (the schedule does not say it;
//! the press does). Closures the government adds around a holiday (administrative leave, a bridge
//! day) are announced late and not in it. A holiday on a weekend is not moved to a weekday.

use super::Day;
use crate::calendar::civil_from_days;
use crate::market::session::is_weekday;

const HOUR_MS: i64 = 3_600_000;

/// Where a half day ends: 13:00 in Istanbul.
const HALF_DAY_CLOSE: i64 = 13 * HOUR_MS;

/// A religious holiday: its eve, a half day, and its days, shut. Each is (month, day) of the year.
struct Bayram {
    year: i64,
    eve: (i64, i64),
    shut: &'static [(i64, i64)],
}

/// Ramadan Feast and Eid al-Adha. 2026 is the exchange's own schedule; 2027 is the Diyanet's
/// calendar (8 March a Monday, 15 May a Saturday), not yet the exchange's.
const BAYRAMS: [Bayram; 4] = [
    Bayram {
        year: 2026,
        eve: (3, 19),
        shut: &[(3, 20), (3, 21), (3, 22)],
    },
    Bayram {
        year: 2026,
        eve: (5, 26),
        shut: &[(5, 27), (5, 28), (5, 29), (5, 30)],
    },
    Bayram {
        year: 2027,
        eve: (3, 8),
        shut: &[(3, 9), (3, 10), (3, 11)],
    },
    Bayram {
        year: 2027,
        eve: (5, 15),
        shut: &[(5, 16), (5, 17), (5, 18), (5, 19)],
    },
];

/// The national holidays that shut the exchange.
const HOLIDAYS: [(i64, i64); 7] = [(1, 1), (4, 23), (5, 1), (5, 19), (7, 15), (8, 30), (10, 29)];

/// The eve of Republic Day.
const REPUBLIC_EVE: (i64, i64) = (10, 28);

/// The last year whose bayrams the table holds: a later year reads as having none.
pub(super) fn last_year() -> i64 {
    BAYRAMS
        .iter()
        .map(|bayram| bayram.year)
        .max()
        .unwrap_or_default()
}

/// What the exchange does on the day `day` (days since the epoch, on its clock).
pub(super) fn day(day: i64) -> Day {
    if !is_weekday(day) {
        return Day::Regular;
    }
    let (year, month, date) = civil_from_days(day);
    let this = (month, date);
    if HOLIDAYS.contains(&this) {
        return Day::Shut;
    }
    if this == REPUBLIC_EVE {
        return Day::Early(HALF_DAY_CLOSE);
    }
    for bayram in BAYRAMS.iter().filter(|bayram| bayram.year == year) {
        if bayram.shut.contains(&this) {
            return Day::Shut;
        }
        if bayram.eve == this {
            return Day::Early(HALF_DAY_CLOSE);
        }
    }
    Day::Regular
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::days_from_civil;

    fn of(year: i64, month: i64, date: i64) -> Day {
        day(days_from_civil(year, month, date))
    }

    /// Every date of the exchange's 2026 schedule, and the weekdays around them that trade.
    #[test]
    fn the_2026_schedule_is_the_exchanges() {
        for (month, date) in [
            (1, 1),
            (3, 20),
            (4, 23),
            (5, 1),
            (5, 19),
            (5, 27),
            (5, 28),
            (5, 29),
            (7, 15),
            (10, 29),
        ] {
            assert_eq!(of(2026, month, date), Day::Shut, "{month}-{date}");
        }
        for (month, date) in [(3, 19), (5, 26), (10, 28)] {
            assert_eq!(
                of(2026, month, date),
                Day::Early(HALF_DAY_CLOSE),
                "{month}-{date}"
            );
        }
        // 25 May, the Monday before the eve, and the days either side of the others trade.
        for (month, date) in [
            (5, 25),
            (3, 18),
            (3, 23),
            (4, 22),
            (4, 24),
            (5, 18),
            (5, 20),
            (12, 31),
        ] {
            assert_eq!(of(2026, month, date), Day::Regular, "{month}-{date}");
        }
    }

    /// 2027's religious holidays are the Diyanet's: a Saturday eve is no trading day, and 19 May
    /// is both a bayram day and the Youth and Sports Day.
    #[test]
    fn the_2027_bayrams_are_the_diyanets() {
        assert_eq!(of(2027, 3, 8), Day::Early(HALF_DAY_CLOSE));
        assert_eq!(of(2027, 3, 11), Day::Shut);
        assert_eq!(of(2027, 3, 12), Day::Regular);
        assert_eq!(of(2027, 5, 15), Day::Regular, "a Saturday");
        assert_eq!(of(2027, 5, 17), Day::Shut);
        assert_eq!(of(2027, 5, 19), Day::Shut);
        assert_eq!(of(2027, 5, 20), Day::Regular);
    }

    /// The fixed holidays hold in a year with no table, a bayram of it does not.
    #[test]
    fn a_year_with_no_bayram_table_keeps_the_fixed_holidays_only() {
        assert_eq!(of(2030, 4, 23), Day::Shut);
        assert_eq!(of(2030, 10, 29), Day::Shut);
        assert_eq!(of(2030, 10, 28), Day::Early(HALF_DAY_CLOSE));
        assert_eq!(of(2030, 1, 1), Day::Shut);
        // A holiday on a weekend is not moved: Victory Day 2026 is a Sunday.
        assert_eq!(of(2026, 8, 30), Day::Regular);
        assert_eq!(of(2026, 8, 31), Day::Regular);
    }

    /// The table lists each bayram once, eve first, with every day after it consecutive.
    #[test]
    fn each_bayram_is_an_eve_followed_by_consecutive_days() {
        for bayram in &BAYRAMS {
            let eve = days_from_civil(bayram.year, bayram.eve.0, bayram.eve.1);
            for (index, &(month, date)) in bayram.shut.iter().enumerate() {
                assert_eq!(
                    days_from_civil(bayram.year, month, date),
                    eve + 1 + index as i64,
                    "{} {month}-{date}",
                    bayram.year
                );
            }
        }
    }
}
