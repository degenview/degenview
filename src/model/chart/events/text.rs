//! The figures of corporate events as people write them.

/// A per-share amount: at least two decimals, as money is written, and as many of the first four
/// as it needs. A smaller amount keeps its significant digits.
pub fn amount(value: f64) -> String {
    if value != 0.0 && value.abs() < 0.0001 {
        return format!("{value}");
    }
    let mut text = format!("{value:.4}");
    let point = text.find('.').unwrap_or(text.len());
    while text.len() > point + 3 && text.ends_with('0') {
        text.pop();
    }
    text
}

/// A split as "new:old", the way it is announced: 4:1 forward, 1:10 reverse.
pub fn ratio(old_shares: f64, new_shares: f64) -> String {
    format!("{}:{}", shares(new_shares), shares(old_shares))
}

fn shares(value: f64) -> String {
    let text = format!("{value:.4}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_amount_reads_as_money_without_losing_digits() {
        for (value, text) in [
            (0.25, "0.25"),
            (1.0, "1.00"),
            (0.5, "0.50"),
            (0.205, "0.205"),
            (0.1234, "0.1234"),
            (0.000012, "0.000012"),
        ] {
            assert_eq!(amount(value), text, "{value}");
        }
    }

    #[test]
    fn a_ratio_is_never_written_backwards() {
        assert_eq!(ratio(1.0, 4.0), "4:1");
        assert_eq!(ratio(1.0, 10.0), "10:1");
        assert_eq!(ratio(10.0, 1.0), "1:10");
        assert_eq!(ratio(2.0, 3.0), "3:2");
    }
}
