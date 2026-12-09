//! Yahoo Finance ETF listings on supported central-European exchanges, named by suffix.
//!
//! Their charts do not use the New York session. We normalize Yahoo's local-midnight daily stamps
//! to UTC dates and use a weekday UTC grid. All of these exchanges trade 09:00 to 17:30 in Central
//! European time ([`is_open`]), which says when a quote is current; intraday candles are still cut
//! on UTC, and exchange holidays are not modeled.

/// Quote currency for a supported Yahoo European ETF listing.
pub fn currency(symbol: &str) -> Option<&'static str> {
    let suffix = symbol.rsplit_once('.')?.1.to_ascii_uppercase();
    Some(match suffix.as_str() {
        "PA" | "DE" | "AS" | "MI" | "MC" | "BR" | "VI" => "EUR",
        "SW" => "CHF",
        _ => return None,
    })
}

/// The UTC midnight of the local trading date to which Yahoo's daily candle belongs.
pub fn day_open_ms(symbol: &str, stamp_ms: i64) -> Option<i64> {
    currency(symbol)?;
    Some((stamp_ms + offset_ms(stamp_ms)).div_euclid(DAY_MS) * DAY_MS)
}

/// Whether the exchange `symbol` is listed on trades at `t_ms`: a weekday from 09:00 to 17:30
/// Central European time (the continuous session of Paris, Amsterdam, Brussels, Frankfurt's Xetra,
/// Milan, Madrid, Vienna and Zurich). Holidays count as weekdays. `false` for a symbol that is not
/// a supported listing.
pub fn is_open(symbol: &str, t_ms: i64) -> bool {
    if currency(symbol).is_none() {
        return false;
    }
    let local = t_ms + offset_ms(t_ms);
    let into_day = local.rem_euclid(DAY_MS);
    crate::market::session::is_weekday(local.div_euclid(DAY_MS))
        && (9 * HOUR_MS..17 * HOUR_MS + HOUR_MS / 2).contains(&into_day)
}

/// Central European time's offset from UTC at `t_ms`: one hour, two in summer time.
fn offset_ms(t_ms: i64) -> i64 {
    let (year, _, _) = crate::calendar::civil_from_days(t_ms.div_euclid(DAY_MS));
    let daylight = eu_dst_start_ms(year) <= t_ms && t_ms < eu_dst_end_ms(year);
    if daylight { 2 * HOUR_MS } else { HOUR_MS }
}

const DAY_MS: i64 = 86_400_000;
const HOUR_MS: i64 = 3_600_000;

fn eu_dst_start_ms(year: i64) -> i64 {
    last_sunday(year, 3) * DAY_MS + HOUR_MS
}

fn eu_dst_end_ms(year: i64) -> i64 {
    last_sunday(year, 10) * DAY_MS + HOUR_MS
}

fn last_sunday(year: i64, month: i64) -> i64 {
    let next_month = if month == 12 {
        crate::calendar::days_from_civil(year + 1, 1, 1)
    } else {
        crate::calendar::days_from_civil(year, month + 1, 1)
    };
    let last = next_month - 1;
    last - (last + 4).rem_euclid(7)
}

#[cfg(test)]
mod tests {
    use super::currency;

    const DAY_MS: i64 = 86_400_000;
    const HOUR_MS: i64 = 3_600_000;

    #[test]
    fn maps_yahoo_exchange_suffixes_to_quote_currencies() {
        for (symbol, expected) in [("DCAM.PA", "EUR"), ("VUSA.AS", "EUR"), ("SPY.SW", "CHF")] {
            assert_eq!(currency(symbol), Some(expected), "{symbol}");
        }
        assert_eq!(currency("SPY"), None);
        assert_eq!(currency("EWJ.T"), None);
    }

    #[test]
    fn a_daily_stamp_around_the_clock_changes_keeps_its_trading_date() {
        let day = crate::calendar::days_from_civil;
        // Monday 30 March 2026, the day after summer time began: local midnight is 22:00 UTC the
        // evening before, and the exchange's open 07:00 UTC.
        for stamp in [
            day(2026, 3, 30) * DAY_MS - 2 * HOUR_MS,
            day(2026, 3, 30) * DAY_MS + 7 * HOUR_MS,
        ] {
            assert_eq!(
                super::day_open_ms("DCAM.PA", stamp),
                Some(day(2026, 3, 30) * DAY_MS)
            );
        }
        // Friday 23 October, still summer time, and Monday 26 October, the day after it ended.
        assert_eq!(
            super::day_open_ms("DCAM.PA", day(2026, 10, 23) * DAY_MS - 2 * HOUR_MS),
            Some(day(2026, 10, 23) * DAY_MS)
        );
        assert_eq!(
            super::day_open_ms("DCAM.PA", day(2026, 10, 26) * DAY_MS - HOUR_MS),
            Some(day(2026, 10, 26) * DAY_MS)
        );
    }

    #[test]
    fn the_exchanges_trade_from_nine_to_half_past_five_central_european_time() {
        let day = crate::calendar::days_from_civil;
        let at =
            |date: i64, hour: i64, minute: i64| date * DAY_MS + hour * HOUR_MS + minute * 60_000;
        // Wednesday 2 December 2026, winter time: 09:00 local is 08:00 UTC.
        let winter = day(2026, 12, 2);
        assert!(!super::is_open("DCAM.PA", at(winter, 7, 59)));
        assert!(super::is_open("DCAM.PA", at(winter, 8, 0)));
        assert!(super::is_open("DCAM.PA", at(winter, 16, 29)));
        assert!(!super::is_open("DCAM.PA", at(winter, 16, 30)));
        // Wednesday 1 July 2026, summer time: 09:00 local is 07:00 UTC.
        let summer = day(2026, 7, 1);
        assert!(!super::is_open("DCAM.PA", at(summer, 6, 59)));
        assert!(super::is_open("DCAM.PA", at(summer, 7, 0)));
        assert!(!super::is_open("DCAM.PA", at(summer, 15, 30)));
        // Not at the weekend, and not for a symbol that is no European listing.
        assert!(!super::is_open("DCAM.PA", at(day(2026, 12, 5), 12, 0)));
        assert!(!super::is_open("AAPL", at(winter, 12, 0)));
    }

    #[test]
    fn maps_a_daily_stamp_to_the_central_european_trading_date_across_dst() {
        let day = crate::calendar::days_from_civil;
        assert_eq!(
            super::day_open_ms("DCAM.PA", day(2026, 1, 5) * DAY_MS - HOUR_MS),
            Some(day(2026, 1, 5) * DAY_MS)
        );
        assert_eq!(
            super::day_open_ms("DCAM.PA", day(2026, 7, 6) * DAY_MS - 2 * HOUR_MS),
            Some(day(2026, 7, 6) * DAY_MS)
        );
    }
}
