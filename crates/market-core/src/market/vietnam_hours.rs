//! When Vietnam's exchanges trade. HOSE, HNX and UPCOM keep the same weekday hours on the Ho Chi
//! Minh clock, UTC+7 all year: a morning session from 09:00 to 11:30 and an afternoon session
//! from 13:00 to 14:45 (the opening and closing auctions are inside them). The lunch break holds
//! no trade. Holidays count as weekdays, as they do for the European listings.

use crate::market::bucket::VIETNAM_ZONE;

const DAY_MS: i64 = 86_400_000;
const HOUR_MS: i64 = 3_600_000;
const MINUTE_MS: i64 = 60_000;

/// The sessions of a trading day, as milliseconds into the Ho Chi Minh day.
const SESSIONS: [(i64, i64); 2] = [
    (9 * HOUR_MS, 11 * HOUR_MS + 30 * MINUTE_MS),
    (13 * HOUR_MS, 14 * HOUR_MS + 45 * MINUTE_MS),
];

/// Whether Vietnam's exchanges trade at `t_ms`.
pub fn is_open(t_ms: i64) -> bool {
    let local = VIETNAM_ZONE.local_ms(t_ms);
    let into_day = local.rem_euclid(DAY_MS);
    crate::market::session::is_weekday(local.div_euclid(DAY_MS))
        && SESSIONS
            .iter()
            .any(|(open, close)| (*open..*close).contains(&into_day))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Monday 2026-12-14 at `hour:minute` on the Ho Chi Minh clock.
    fn monday(hour: i64, minute: i64) -> i64 {
        1_797_206_400_000 - 7 * HOUR_MS + (hour * 60 + minute) * MINUTE_MS
    }

    #[test]
    fn it_trades_in_the_two_sessions_and_not_at_lunch() {
        assert!(!is_open(monday(8, 59)));
        assert!(is_open(monday(9, 0)));
        assert!(is_open(monday(11, 29)));
        assert!(!is_open(monday(11, 30)));
        assert!(!is_open(monday(12, 59)));
        assert!(is_open(monday(13, 0)));
        assert!(is_open(monday(14, 44)));
        assert!(!is_open(monday(14, 45)));
        assert!(!is_open(monday(21, 0)));
    }

    #[test]
    fn it_is_shut_at_the_weekend() {
        let saturday = monday(10, 0) + 5 * DAY_MS;
        assert!(!is_open(saturday));
        assert!(!is_open(saturday + DAY_MS));
        assert!(is_open(saturday + 2 * DAY_MS));
    }
}
