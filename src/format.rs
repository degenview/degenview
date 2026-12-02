use degenview_market_core::calendar::civil_from_days;
use degenview_market_core::market::currency::is_dollar_quote;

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

/// `amount` as a sum of `quote`: the sign of a dollar (or a coin pegged to one), euro or pound
/// before it, any other currency's code after it, and nothing when the market names none.
pub fn in_currency(amount: &str, quote: Option<&str>) -> String {
    match quote {
        Some(quote) if is_dollar_quote(quote) => format!("${amount}"),
        Some("EUR") => format!("€{amount}"),
        Some("GBP") => format!("£{amount}"),
        Some(quote) => format!("{amount} {quote}"),
        None => amount.to_owned(),
    }
}

/// A prediction market's 0…1 probability: `66.5%`.
pub fn chance(value: f64) -> String {
    format!("{:.1}%", (value * 100.0).clamp(0.0, 100.0))
}

/// The chart card's price line, in the market's `currency`: `$68,432.15`, `€55,994.00`,
/// `152.345 JPY` (two to eight decimals, as many as the price needs). A market quoted in
/// `places` decimals is written with exactly those: `1.42300 CAD`.
pub fn headline(value: f64, currency: &str, places: Option<u8>) -> String {
    let written = places.map_or(8, usize::from);
    let text = format!("{:.written$}", value.abs());
    let (integer, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let fraction = match places {
        Some(_) => fraction.to_owned(),
        None => format!("{:0<2}", fraction.trim_end_matches('0')),
    };
    let sign = if value < 0.0 { "-" } else { "" };
    let amount = format!("{}.{fraction}", group_thousands(integer));
    format!("{sign}{}", in_currency(&amount, Some(currency)))
}

/// A sum of money in `currency`, to the cent: `$1,204.60`, `-€38.00`, `12.50 SEK`. A sum carries
/// cents and no more, so the long tail of a float (`4.306069999`) is rounded away, and a sum that
/// rounds to nothing carries no sign.
pub fn amount(value: f64, currency: &str) -> String {
    decimals(value, currency, 2)
}

/// `value` in `currency`, written with at most `max` decimals and at least cents: `$68,432.15`,
/// `€55,994.00`, `152.345 JPY`.
fn decimals(value: f64, currency: &str, max: usize) -> String {
    let text = format!("{:.max$}", value.abs());
    let (integer, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let fraction = fraction.trim_end_matches('0');
    let fraction = format!("{fraction:0<2}");
    let body = format!("{}.{fraction}", group_thousands(integer));
    let rounds_to_nothing = !body
        .chars()
        .any(|character| character.is_ascii_digit() && character != '0');
    let sign = if value < 0.0 && !rounds_to_nothing {
        "-"
    } else {
        ""
    };
    format!("{sign}{}", in_currency(&body, Some(currency)))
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
    fn a_headline_is_written_in_the_markets_currency() {
        use super::headline;
        assert_eq!(headline(68_432.15, "USD", None), "$68,432.15");
        assert_eq!(headline(2.0, "USDT", None), "$2.00");
        assert_eq!(headline(0.000_012_34, "USDC", None), "$0.00001234");
        assert_eq!(headline(55_994.0, "EUR", None), "€55,994.00");
        assert_eq!(headline(-12.5, "EUR", None), "-€12.50");
        assert_eq!(headline(152.345, "JPY", None), "152.345 JPY");
        assert_eq!(headline(0.052, "BTC", None), "0.052 BTC");
        assert_eq!(headline(1.423, "CAD", Some(5)), "1.42300 CAD");
        assert_eq!(headline(1.423_157, "CAD", Some(5)), "1.42316 CAD");
    }

    #[test]
    fn an_amount_is_written_to_the_cent() {
        use super::amount;
        assert_eq!(amount(1_204.6, "USD"), "$1,204.60");
        assert_eq!(amount(55_994.0, "EUR"), "€55,994.00");
        assert_eq!(amount(-38.0, "EUR"), "-€38.00");
        assert_eq!(amount(12.5, "SEK"), "12.50 SEK");
        // A sum is cents: the long tail a float carries is rounded away.
        assert_eq!(amount(4.306_069_999, "USD"), "$4.31");
        assert_eq!(amount(-699.060_74, "USD"), "-$699.06");
        // A sum that rounds to nothing carries no sign.
        assert_eq!(amount(-0.001, "USD"), "$0.00");
    }

    #[test]
    fn a_chance_is_a_percentage_within_bounds() {
        assert_eq!(super::chance(0.665), "66.5%");
        assert_eq!(super::chance(1.2), "100.0%");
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
