//! Money and rates as text. What an account is worth is the crate's `valuation`; this is only how
//! the figures are written.

use degenview_brokers::Decimal;

/// `1,234.56` with the currency's mark: `$` and `€` and `£` lead, anything else follows as a code.
/// Yen and dong have no fraction.
pub fn money(value: Decimal, currency: &str) -> String {
    let (places, mark, leads) = match currency {
        "USD" => (2, "$", true),
        "EUR" => (2, "€", true),
        "GBP" => (2, "£", true),
        "JPY" => (0, "¥", true),
        "VND" => (0, "₫", true),
        code => (2, code, false),
    };
    let rounded = value.round_dp(places);
    let width = places as usize;
    let text = format!("{:.width$}", rounded.abs(), width = width);
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let mut grouped = String::new();
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    let sign = if rounded.is_sign_negative() && !rounded.is_zero() {
        "-"
    } else {
        ""
    };
    if leads {
        match fraction {
            "" => format!("{sign}{mark}{grouped}"),
            fraction => format!("{sign}{mark}{grouped}.{fraction}"),
        }
    } else {
        format!("{sign}{grouped}.{fraction} {mark}")
    }
}

/// A fee rate as a percent: `0.006` is `0.60%`, `0.00045` is `0.045%`.
pub fn percent(rate: Decimal) -> String {
    format!("{}%", two_places((rate * Decimal::ONE_HUNDRED).round_dp(4)))
}

/// `value` with two decimals, or the more that it has.
pub fn two_places(value: Decimal) -> Decimal {
    let mut value = value.normalize();
    if value.scale() < 2 {
        value.rescale(2);
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    #[test]
    fn money_groups_thousands_and_marks_the_currency() {
        assert_eq!(money(d("1234567.891"), "USD"), "$1,234,567.89");
        assert_eq!(money(d("0.5"), "EUR"), "€0.50");
        assert_eq!(money(d("-12.3"), "GBP"), "-£12.30");
        assert_eq!(money(d("1000"), "USDC"), "1,000.00 USDC");
        assert_eq!(money(d("47700"), "VND"), "₫47,700");
        assert_eq!(money(d("1234.5"), "JPY"), "¥1,234");
        assert_eq!(money(d("-0.4"), "JPY"), "¥0");
        assert_eq!(money(d("-0.001"), "USD"), "$0.00");
    }

    #[test]
    fn a_fee_rate_is_a_percent() {
        assert_eq!(percent(d("0.006")), "0.60%");
        assert_eq!(percent(d("0.0035")), "0.35%");
        assert_eq!(percent(d("0")), "0.00%");
        // Not 0.02% and 0.04%.
        assert_eq!(percent(d("0.00015")), "0.015%");
        assert_eq!(percent(d("0.00045")), "0.045%");
    }
}
