//! When the Moscow Exchange trades shares. On weekdays the morning session opens at 06:50, the
//! main session runs from 09:50 to 18:50 (its closing auction is inside it) and the evening
//! session from 19:05 to 23:50, with short breaks between them; on Saturdays and Sundays one
//! session runs from 09:50 to 19:00. All of it on the Moscow clock, UTC+3. Holidays count as the
//! day of the week they fall on, as they do for the European listings.

use crate::market::bucket::MOSCOW_ZONE;
use crate::market::session::is_weekday;

const DAY_MS: i64 = 86_400_000;
const HOUR_MS: i64 = 3_600_000;
const MINUTE_MS: i64 = 60_000;

const fn at(hour: i64, minute: i64) -> i64 {
    hour * HOUR_MS + minute * MINUTE_MS
}

/// The sessions of a weekday, as milliseconds into the Moscow day, the breaks between them
/// left out.
const WEEKDAY: [(i64, i64); 3] = [
    (at(6, 50), at(9, 50)),
    (at(9, 50), at(18, 50)),
    (at(19, 5), at(23, 50)),
];

/// The weekend's one session.
const WEEKEND: (i64, i64) = (at(9, 50), at(19, 0));

/// Whether the Moscow Exchange trades shares at `t_ms`.
pub fn is_open(t_ms: i64) -> bool {
    let local = MOSCOW_ZONE.local_ms(t_ms);
    let into_day = local.rem_euclid(DAY_MS);
    if is_weekday(local.div_euclid(DAY_MS)) {
        WEEKDAY
            .iter()
            .any(|(open, close)| (*open..*close).contains(&into_day))
    } else {
        (WEEKEND.0..WEEKEND.1).contains(&into_day)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Monday 2026-12-14 at `hour:minute` on the Moscow clock.
    fn monday(hour: i64, minute: i64) -> i64 {
        1_797_206_400_000 - 3 * HOUR_MS + at(hour, minute)
    }

    #[test]
    fn a_weekday_trades_from_the_morning_to_the_end_of_the_evening() {
        assert!(!is_open(monday(6, 49)));
        assert!(is_open(monday(6, 50)));
        assert!(is_open(monday(9, 49)));
        assert!(is_open(monday(9, 50)));
        assert!(is_open(monday(18, 49)));
        assert!(!is_open(monday(18, 50)));
        assert!(!is_open(monday(19, 4)));
        assert!(is_open(monday(19, 5)));
        assert!(is_open(monday(23, 49)));
        assert!(!is_open(monday(23, 50)));
        assert!(!is_open(monday(3, 0)));
    }

    #[test]
    fn the_weekend_has_one_session() {
        let saturday = monday(0, 0) + 5 * DAY_MS;
        assert!(!is_open(saturday + at(9, 49)));
        assert!(is_open(saturday + at(9, 50)));
        assert!(is_open(saturday + at(18, 59)));
        assert!(!is_open(saturday + at(19, 0)));
        assert!(!is_open(saturday + at(21, 0)));
        let sunday = saturday + DAY_MS;
        assert!(is_open(sunday + at(12, 0)));
        // The next Monday's morning is a weekday's.
        assert!(is_open(sunday + DAY_MS + at(7, 0)));
        assert!(!is_open(sunday + at(7, 0)));
    }
}
