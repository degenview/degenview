use degenview_market_core::calendar::civil_from_days;

pub fn price(value: f64) -> String {
    let magnitude = value.abs();
    let decimals = if magnitude >= 1_000.0 {
        2
    } else if magnitude >= 1.0 {
        4
    } else if magnitude >= 0.01 {
        6
    } else {
        8
    };
    let text = format!("{value:.decimals$}");
    if magnitude >= 1_000.0 {
        group_thousands(&text)
    } else {
        text
    }
}

/// The chart card's price line: `$68,432.15` (two to eight decimals, as many as the price needs),
/// or `66.5%` for a prediction market's 0…1 probability.
pub fn headline(value: f64, probability: bool) -> String {
    if probability {
        return format!("{:.1}%", (value * 100.0).clamp(0.0, 100.0));
    }
    let text = format!("{:.8}", value.abs());
    let (integer, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let fraction = fraction.trim_end_matches('0');
    let fraction = format!("{fraction:0<2}");
    let sign = if value < 0.0 { "-" } else { "" };
    format!("{sign}${}.{fraction}", group_thousands(integer))
}

pub(crate) fn group_thousands(text: &str) -> String {
    let (integer, fraction) = text.split_once('.').unwrap_or((text, ""));
    let (sign, digits) = integer
        .strip_prefix('-')
        .map_or(("", integer), |remaining| ("-", remaining));
    let mut output = String::new();
    for (index, character) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            output.push(',');
        }
        output.push(character);
    }
    if fraction.is_empty() {
        format!("{sign}{output}")
    } else {
        format!("{sign}{output}.{fraction}")
    }
}

/// `YYYY-MM-DD HH:MM` in UTC.
pub fn timestamp(epoch_ms: i64) -> String {
    let mut text = timestamp_seconds(epoch_ms);
    text.truncate("YYYY-MM-DD HH:MM".len());
    text
}

/// `YYYY-MM-DD HH:MM:SS` in UTC, for candles shorter than a minute.
pub fn timestamp_seconds(epoch_ms: i64) -> String {
    let seconds = epoch_ms.div_euclid(1_000);
    let days = seconds.div_euclid(86_400);
    let remainder = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        remainder / 3_600,
        remainder % 3_600 / 60,
        remainder % 60
    )
}

/// `YYYY-MM-DD HH:MM` shifted by `offset_secs` east of UTC.
pub fn timestamp_with_offset(epoch_ms: i64, offset_secs: i64) -> String {
    let mut text = timestamp_seconds_with_offset(epoch_ms, offset_secs);
    text.truncate("YYYY-MM-DD HH:MM".len());
    text
}

/// `YYYY-MM-DD HH:MM:SS` shifted by `offset_secs` east of UTC, for candles shorter than a minute.
pub fn timestamp_seconds_with_offset(epoch_ms: i64, offset_secs: i64) -> String {
    let shifted_ms = epoch_ms.saturating_add(offset_secs.saturating_mul(1_000));
    timestamp_seconds(shifted_ms)
}

/// `count` and the noun that agrees with it: "1 alert", "3 alerts".
pub(crate) fn plural<N>(count: N, one: &str, many: &str) -> String
where
    N: std::fmt::Display + PartialEq + From<u8>,
{
    let noun = if count == N::from(1) { one } else { many };
    format!("{count} {noun}")
}

#[cfg(test)]
mod tests {
    #[test]
    fn plural_agrees_with_one_and_with_every_other_count() {
        assert_eq!(super::plural(1usize, "alert", "alerts"), "1 alert");
        assert_eq!(super::plural(0usize, "alert", "alerts"), "0 alerts");
        assert_eq!(super::plural(3u32, "call", "calls"), "3 calls");
    }

    #[test]
    fn timestamps_parse_back_to_what_they_were_written_from() {
        for ms in [
            0i64,
            86_400_000,
            1_700_000_040_000,
            -86_400_000 * 400,
            4_102_444_800_000,
        ] {
            // Seconds are not written, so compare at minute precision.
            let minute = ms - ms.rem_euclid(60_000);
            assert_eq!(
                degenview_market_core::calendar::parse_timestamp(&super::timestamp(ms)),
                Some(minute),
                "{ms}"
            );
        }
    }

    #[test]
    fn a_timestamp_may_carry_its_seconds() {
        let ms = 1_700_000_022_000;
        assert_eq!(super::timestamp(ms), "2023-11-14 22:13");
        assert_eq!(super::timestamp_seconds(ms), "2023-11-14 22:13:42");
        assert_eq!(
            degenview_market_core::calendar::parse_timestamp("2023-11-14 22:13:42"),
            Some(ms)
        );
    }

    #[test]
    fn headline_uses_currency_or_probability() {
        assert_eq!(super::headline(68_432.15, false), "$68,432.15");
        assert_eq!(super::headline(2.0, false), "$2.00");
        assert_eq!(super::headline(0.000_012_34, false), "$0.00001234");
        assert_eq!(super::headline(0.665, true), "66.5%");
        assert_eq!(super::headline(1.2, true), "100.0%");
    }

    use super::*;

    #[test]
    fn price_precision_tracks_magnitude() {
        assert_eq!(price(67_432.19), "67,432.19");
        assert_eq!(price(1.23456), "1.2346");
        assert_eq!(price(0.00000278), "0.00000278");
    }

    #[test]
    fn timestamp_is_utc() {
        assert_eq!(timestamp(0), "1970-01-01 00:00");
        assert_eq!(timestamp(1_700_000_000_000), "2023-11-14 22:13");
    }

    #[test]
    fn timestamp_with_offset_shifts_by_seconds() {
        let ms = 1_700_000_022_000;
        assert_eq!(timestamp_with_offset(ms, 0), "2023-11-14 22:13");
        assert_eq!(timestamp_with_offset(ms, 3 * 3_600), "2023-11-15 01:13");
        assert_eq!(
            timestamp_seconds_with_offset(ms, 5 * 3_600 + 1_800),
            "2023-11-15 03:43:42"
        );
        assert_eq!(
            timestamp_seconds_with_offset(ms, -5 * 3_600),
            "2023-11-14 17:13:42"
        );
    }
}
