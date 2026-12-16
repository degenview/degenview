//! When the Saudi Exchange (Tadawul) trades shares. Its week runs Sunday to Thursday; Friday and
//! Saturday are the weekend. Continuous trading runs from 10:00 to 15:00 on the Riyadh clock, UTC+3
//! all year ([`RIYADH_ZONE`]). Yahoo Finance reports that session as the market's regular one
//! (measured 2026-12-15, `2222.SR`: `regular` 07:00 to 12:00 UTC, no pre or post market) and
//! stamps one more price at the close, with no volume. Holidays count as the day of the week they
//! fall on, as they do for the European listings.

use crate::market::bucket::RIYADH_ZONE;

const DAY_MS: i64 = 86_400_000;
const HOUR_MS: i64 = 3_600_000;

/// The session, as milliseconds into the Riyadh day.
const OPEN: i64 = 10 * HOUR_MS;
const CLOSE: i64 = 15 * HOUR_MS;

/// 1970-01-01 (day 0) was a Thursday, which is 3 from Monday.
const FRIDAY: i64 = 4;
const SATURDAY: i64 = 5;

/// Whether the exchange's week has a session on the Riyadh calendar day `local_day`: Sunday to
/// Thursday.
pub fn is_trading_day(local_day: i64) -> bool {
    !matches!((local_day + 3).rem_euclid(7), FRIDAY | SATURDAY)
}

/// Whether the exchange trades shares at `t_ms`.
pub fn is_open(t_ms: i64) -> bool {
    let local = RIYADH_ZONE.local_ms(t_ms);
    is_trading_day(local.div_euclid(DAY_MS)) && (OPEN..CLOSE).contains(&local.rem_euclid(DAY_MS))
}

/// Whether `open_ms` is the very moment a session shuts: the one price Yahoo stamps there is the
/// closing auction's, and no candle opens at it.
pub fn is_close(open_ms: i64) -> bool {
    let local = RIYADH_ZONE.local_ms(open_ms);
    is_trading_day(local.div_euclid(DAY_MS)) && local.rem_euclid(DAY_MS) == CLOSE
}

/// The instant the session of the Riyadh day that holds `t_ms` shuts.
pub fn close_ms(t_ms: i64) -> i64 {
    let local_day = RIYADH_ZONE.local_ms(t_ms).div_euclid(DAY_MS);
    RIYADH_ZONE.utc_ms(local_day * DAY_MS + CLOSE)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sunday 2026-12-13 at `hour:minute` on the Riyadh clock.
    fn sunday(hour: i64, minute: i64) -> i64 {
        1_797_206_400_000 - DAY_MS - 3 * HOUR_MS + hour * HOUR_MS + minute * 60_000
    }

    #[test]
    fn it_trades_from_ten_to_three() {
        assert!(!is_open(sunday(9, 59)));
        assert!(is_open(sunday(10, 0)));
        assert!(is_open(sunday(14, 59)));
        assert!(!is_open(sunday(15, 0)));
        assert!(!is_open(sunday(20, 0)));
    }

    #[test]
    fn its_week_is_sunday_to_thursday() {
        // Sunday 13th to Thursday 17th trade, Friday and Saturday do not.
        let days: Vec<bool> = (0..7)
            .map(|day| is_open(sunday(11, 0) + day * DAY_MS))
            .collect();
        assert_eq!(days, [true, true, true, true, true, false, false]);
    }

    #[test]
    fn the_print_at_the_close_is_no_candle_of_the_session() {
        assert!(is_close(sunday(15, 0)));
        assert!(!is_close(sunday(14, 55)));
        assert!(!is_close(sunday(15, 5)));
        // Nor on a Friday.
        assert!(!is_close(sunday(15, 0) + 5 * DAY_MS));
        assert_eq!(close_ms(sunday(11, 0)), sunday(15, 0));
    }
}
