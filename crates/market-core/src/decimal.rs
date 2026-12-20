//! Numbers as decimals.

/// `value` without the noise of binary floating point (`454.11000000000007` for `151.37 * 3`):
/// rounded to 15 significant digits, the most an `f64` holds exactly in decimal. It drops no digit
/// a quote carries: a market cap such as `TOTAL` has 15, `1725565071861.83`.
pub fn without_float_noise(value: f64) -> f64 {
    format!("{value:.14e}").parse().unwrap_or(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_goes_and_every_digit_of_a_quote_stays() {
        assert_eq!(without_float_noise(151.37 * 3.0), 454.11);
        assert_eq!(without_float_noise(0.1 + 0.2), 0.3);
        assert_eq!(
            without_float_noise(1_725_565_071_861.83),
            1_725_565_071_861.83
        );
        assert_eq!(without_float_noise(f64::INFINITY), f64::INFINITY);
        assert!(without_float_noise(f64::NAN).is_nan());
    }
}
