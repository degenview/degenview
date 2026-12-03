//! The forex trading day: from 17:00 New York to 17:00 New York, named after the date it closes on,
//! so the day that opens on Sunday evening is Monday's. A week trades from Sunday 17:00 to Friday
//! 17:00; the two trading days that would close on Saturday and Sunday hold no prices. This is how
//! FX desks and TradingView cut a currency pair's days, weeks and months (`OANDA:EURUSD`), and why a
//! daily forex chart has no Sunday candle.
//!
//! Which days hold prices takes no bank holiday into account: the market trades through most of
//! them, thinly. Only counting bars still to come asks [`holidays`].

use super::{eastern_offset_ms, is_weekday, local_instant};
use crate::calendar::days_from_civil;

const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 86_400_000;

/// The New York wall-clock time a trading day opens (and the one before it closes): 17:00.
pub const ROLLOVER_MS: i64 = 17 * HOUR_MS;

/// The trading day (days since the epoch, named after the New York date it closes on) that holds
/// `t_ms`.
pub fn trading_day(t_ms: i64) -> i64 {
    (t_ms + eastern_offset_ms(t_ms) + DAY_MS - ROLLOVER_MS).div_euclid(DAY_MS)
}

/// The instant trading day `day` opens: 17:00 New York on the date before it, in UTC milliseconds.
pub fn day_open_ms(day: i64) -> i64 {
    local_instant(day - 1, ROLLOVER_MS)
}

/// Whether trading day `day` holds prices: it closes on a weekday.
pub fn is_trading_day(day: i64) -> bool {
    is_weekday(day)
}

/// The trading days of `year` that get no bars, in order: those closing on New Year's Day and on
/// Christmas Day, when either is a weekday. Tiingo, whose bars are cut on these days, sent at most
/// two half hours on each from 2023 to 2026 (measured 2026-12-04, `EURUSD`).
pub fn holidays(year: i64) -> impl Iterator<Item = i64> {
    [days_from_civil(year, 1, 1), days_from_civil(year, 12, 25)]
        .into_iter()
        .filter(|&day| is_trading_day(day))
}

/// Whether the market trades at `t_ms`.
pub fn is_open(t_ms: i64) -> bool {
    is_trading_day(trading_day(t_ms))
}

/// When the market last closed, while it is shut at `t_ms`.
pub fn closed_since(t_ms: i64) -> Option<i64> {
    if is_open(t_ms) {
        return None;
    }
    let mut day = trading_day(t_ms);
    while !is_trading_day(day - 1) {
        day -= 1;
    }
    Some(day_open_ms(day))
}

/// How long the market traded between `from_ms` and `to_ms`, counted over a week at the most
/// (callers ask whether hours are missing). The week opens and closes on a half hour.
pub fn open_between(from_ms: i64, to_ms: i64) -> i64 {
    const STEP_MS: i64 = HOUR_MS / 2;
    let to_ms = to_ms.min(from_ms.saturating_add(7 * DAY_MS));
    let mut at = from_ms;
    let mut open = 0;
    while at < to_ms {
        let next = ((at.div_euclid(STEP_MS) + 1) * STEP_MS).min(to_ms);
        if is_open(at) {
            open += next - at;
        }
        at = next;
    }
    open
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(year: i64, month: i64, date: i64, hour: i64, minute: i64) -> i64 {
        days_from_civil(year, month, date) * DAY_MS + hour * HOUR_MS + minute * 60_000
    }

    #[test]
    fn a_shut_market_closed_on_friday_at_five_new_york_time() {
        let friday_close = utc(2026, 11, 27, 22, 0);
        assert_eq!(closed_since(friday_close - 1), None);
        assert_eq!(closed_since(friday_close), Some(friday_close));
        assert_eq!(closed_since(utc(2026, 11, 29, 21, 59)), Some(friday_close));
        assert_eq!(closed_since(utc(2026, 11, 29, 22, 0)), None);
    }

    #[test]
    fn a_trading_day_opens_at_five_in_the_evening_new_york_time_the_day_before() {
        // Winter (EST, UTC-5): Monday 30 Nov 2026 opens on Sunday 29 Nov at 22:00 UTC.
        let monday = days_from_civil(2026, 11, 30);
        assert_eq!(day_open_ms(monday), utc(2026, 11, 29, 22, 0));
        assert_eq!(trading_day(utc(2026, 11, 29, 22, 0)), monday);
        assert_eq!(trading_day(utc(2026, 11, 29, 21, 59)), monday - 1);
        assert_eq!(trading_day(utc(2026, 11, 30, 21, 59)), monday);
        // Summer (EDT, UTC-4): Wednesday 15 Jul 2026 opens on Tuesday at 21:00 UTC.
        let wednesday = days_from_civil(2026, 7, 15);
        assert_eq!(day_open_ms(wednesday), utc(2026, 7, 14, 21, 0));
        assert_eq!(trading_day(utc(2026, 7, 14, 21, 0)), wednesday);
        assert_eq!(trading_day(utc(2026, 7, 14, 20, 59)), wednesday - 1);
    }

    #[test]
    fn the_week_trades_from_sunday_evening_to_friday_evening() {
        // Friday 27 Nov 2026 closes at 22:00 UTC; nothing trades until Sunday 29 Nov 22:00 UTC.
        assert!(is_open(utc(2026, 11, 27, 21, 59)));
        assert!(!is_open(utc(2026, 11, 27, 22, 0)));
        assert!(!is_open(utc(2026, 11, 28, 12, 0)));
        assert!(!is_open(utc(2026, 11, 29, 21, 59)));
        assert!(is_open(utc(2026, 11, 29, 22, 0)));
    }

    #[test]
    fn a_weekend_is_no_time_the_market_traded() {
        let friday = utc(2026, 11, 27, 21, 50);
        assert_eq!(open_between(friday, utc(2026, 11, 29, 22, 0)), 10 * 60_000);
        assert_eq!(open_between(friday, utc(2026, 11, 29, 22, 5)), 15 * 60_000);
        assert_eq!(open_between(friday, friday), 0);
        assert_eq!(open_between(friday, friday - HOUR_MS), 0);
    }

    #[test]
    fn a_clock_change_on_a_weekend_leaves_every_trading_day_whole() {
        // The US clocks went forward on Sunday 8 Mar 2026 at 02:00: Friday closed at 22:00 UTC
        // (EST), Monday opened at 21:00 UTC (EDT), each a 24-hour day.
        let monday = days_from_civil(2026, 3, 9);
        assert_eq!(day_open_ms(monday), utc(2026, 3, 8, 21, 0));
        assert_eq!(day_open_ms(monday + 1) - day_open_ms(monday), DAY_MS);
        let friday = days_from_civil(2026, 3, 6);
        assert_eq!(day_open_ms(friday + 1), utc(2026, 3, 6, 22, 0));
    }
}
