//! Yahoo Finance ETF listings on supported central-European exchanges, named by suffix.
//!
//! Their charts do not use the New York session. We normalize Yahoo's local-midnight daily stamps
//! to UTC dates and use a weekday UTC grid; exchange holidays and intraday session hours are not
//! modeled yet.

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
    let (year, _, _) = crate::calendar::civil_from_days(stamp_ms.div_euclid(DAY_MS));
    let daylight = eu_dst_start_ms(year) <= stamp_ms && stamp_ms < eu_dst_end_ms(year);
    let offset = if daylight { 2 * HOUR_MS } else { HOUR_MS };
    Some((stamp_ms + offset).div_euclid(DAY_MS) * DAY_MS)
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
