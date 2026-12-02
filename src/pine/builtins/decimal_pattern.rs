//! Number patterns (`#,##0.00`, `$#.##;($#.##)`, `#.#%`) as TradingView reads them. `str.tostring`
//! and `str.format()` share the syntax, which is Java's `DecimalFormat`, and differ in how they
//! round (measured on TradingView, 2026-12-02). Quoting and exponents (`0.##E0`) are not read.

/// Which digits a value is rounded from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rounding {
    /// `str.format()` and `log.*()`: the exact binary value, ties to even, so `1.005` with `#.##`
    /// is `1`. A negative value keeps its sign even when it rounds to zero (`-0`).
    Binary,
    /// `str.tostring()`: the shortest digits that read back as the value, halves away from zero,
    /// so `1.005` with `#.##` is `1.01`. A zero has no sign.
    Written,
}

/// The text before and after the digits.
#[derive(Clone, Copy, Debug)]
struct Affixes<'a> {
    prefix: &'a str,
    suffix: &'a str,
}

#[derive(Clone, Debug)]
pub struct DecimalPattern<'a> {
    positive: Affixes<'a>,
    /// The affixes after a `;`; without them a negative number is `-` and the positive ones.
    negative: Option<Affixes<'a>>,
    min_integer: usize,
    min_fraction: usize,
    max_fraction: usize,
    /// Digits between two commas of the integer part.
    group: Option<usize>,
    /// A point with no digit places after it (`#.`) is always written.
    bare_point: bool,
    /// 100 for a `%` pattern, 1000 for `‰`.
    scale: u32,
}

const PERMILLE: char = '\u{2030}';

fn is_number_character(c: char) -> bool {
    matches!(c, '#' | '0' | ',' | '.')
}

/// A subpattern as its affixes and the digit places between them.
fn split(part: &str) -> (Affixes<'_>, &str) {
    let start = part.find(is_number_character).unwrap_or(part.len());
    let end = part[start..]
        .find(|c| !is_number_character(c))
        .map_or(part.len(), |length| start + length);
    let affixes = Affixes {
        prefix: &part[..start],
        suffix: &part[end..],
    };
    (affixes, &part[start..end])
}

impl<'a> DecimalPattern<'a> {
    pub fn parse(pattern: &'a str) -> Self {
        let (first, second) = match pattern.split_once(';') {
            Some((first, second)) => (first, Some(second)),
            None => (pattern, None),
        };
        let (positive, places) = split(first);
        let (integer, fraction) = match places.split_once('.') {
            Some((integer, fraction)) => (integer, Some(fraction)),
            None => (places, None),
        };
        let count = |text: &str, wanted: char| text.chars().filter(|c| *c == wanted).count();
        let integer_hashes = count(integer, '#');
        let fraction_text = fraction.unwrap_or_default();
        let fraction_hashes = count(fraction_text, '#');
        let mut min_integer = count(integer, '0');
        let mut min_fraction = count(fraction_text, '0');
        let max_fraction = min_fraction + fraction_hashes;
        // A pattern with a point and no `0` still asks for one digit: `#.##` writes `0.5`, and
        // `.##` writes `5.0`.
        if min_integer + min_fraction == 0 && fraction.is_some() {
            if integer_hashes > 0 {
                min_integer = 1;
            } else if fraction_hashes > 0 {
                min_fraction = 1;
            }
        }
        let has_mark =
            |mark: char| positive.prefix.contains(mark) || positive.suffix.contains(mark);
        Self {
            positive,
            negative: second.map(|part| split(part).0),
            min_integer,
            min_fraction,
            max_fraction,
            group: integer
                .rfind(',')
                .map(|comma| integer.len() - comma - 1)
                .filter(|size| *size > 0),
            bare_point: fraction.is_some() && max_fraction == 0,
            scale: if has_mark('%') {
                100
            } else if has_mark(PERMILLE) {
                1000
            } else {
                1
            },
        }
    }

    /// `x` written with this pattern; `x` is not NaN. An infinity is `∞`.
    pub fn format(&self, x: f64, rounding: Rounding) -> String {
        let scaled = x * f64::from(self.scale);
        let body = if scaled.is_finite() {
            self.body(&self.digits(scaled.abs(), rounding))
        } else {
            "\u{221e}".to_owned()
        };
        let negative = match rounding {
            Rounding::Binary => x < 0.0,
            Rounding::Written => x < 0.0 && body.contains(|c: char| c != '0' && c != '.'),
        };
        self.affixed(negative, &body)
    }

    /// An int with every one of its digits, which an `f64` would lose past 2^53.
    pub fn format_int(&self, value: i64) -> String {
        let digits = u128::from(value.unsigned_abs()) * u128::from(self.scale);
        self.affixed(value < 0, &self.body(&digits.to_string()))
    }

    fn affixed(&self, negative: bool, body: &str) -> String {
        let (sign, affixes) = match (negative, self.negative) {
            (true, Some(affixes)) => ("", affixes),
            (true, None) => ("-", self.positive),
            (false, _) => ("", self.positive),
        };
        format!("{sign}{}{body}{}", affixes.prefix, affixes.suffix)
    }

    /// A finite magnitude as plain decimal text, rounded to the pattern's places.
    fn digits(&self, magnitude: f64, rounding: Rounding) -> String {
        match rounding {
            // A whole number keeps its shortest digits (`1e22` has no stray ones).
            Rounding::Binary if magnitude.fract() != 0.0 => {
                format!("{magnitude:.*}", self.max_fraction)
            }
            Rounding::Binary => magnitude.to_string(),
            Rounding::Written => round_half_up(&magnitude.to_string(), self.max_fraction),
        }
    }

    /// Rounded decimal text, padded and grouped.
    fn body(&self, digits: &str) -> String {
        let (integer, fraction) = digits.split_once('.').unwrap_or((digits, ""));
        let mut fraction = fraction.trim_end_matches('0').to_owned();
        while fraction.len() < self.min_fraction {
            fraction.push('0');
        }
        // With no integer digit asked for, `0.5` is `.5`; a lone zero stays.
        let integer = if integer == "0" && self.min_integer == 0 && !fraction.is_empty() {
            String::new()
        } else {
            format!("{integer:0>width$}", width = self.min_integer)
        };
        let mut text = match self.group {
            Some(size) => grouped(&integer, size),
            None => integer,
        };
        if !fraction.is_empty() || self.bare_point {
            text.push('.');
            text.push_str(&fraction);
        }
        text
    }
}

fn grouped(digits: &str, size: usize) -> String {
    let mut text = String::with_capacity(digits.len() + digits.len() / size);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(size) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// Rounds plain decimal text (`"1.005"`) to `places` fraction digits, a following 5 or more
/// going up.
fn round_half_up(text: &str, places: usize) -> String {
    let (integer, fraction) = text.split_once('.').unwrap_or((text, ""));
    if fraction.len() <= places {
        return text.to_owned();
    }
    let mut digits: Vec<u8> = integer
        .bytes()
        .chain(fraction.bytes().take(places))
        .collect();
    if fraction.as_bytes()[places] >= b'5' {
        let mut carry = true;
        for digit in digits.iter_mut().rev() {
            if *digit == b'9' {
                *digit = b'0';
            } else {
                *digit += 1;
                carry = false;
                break;
            }
        }
        if carry {
            digits.insert(0, b'1');
        }
    }
    let point = digits.len() - places;
    let mut out: String = digits.iter().map(|&digit| char::from(digit)).collect();
    if places > 0 {
        out.insert(point, '.');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(rounding: Rounding, cases: &[(f64, &str, &str)]) {
        for (value, pattern, text) in cases {
            assert_eq!(
                DecimalPattern::parse(pattern).format(*value, rounding),
                *text,
                "{value} with {pattern}"
            );
        }
    }

    /// Read off TradingView's `str.tostring(x, pattern)` on 2026-12-02.
    #[test]
    fn written_digits_round_half_up() {
        check(
            Rounding::Written,
            &[
                (2.5, "#", "3"),
                (-2.5, "#", "-3"),
                (1.005, "#.##", "1.01"),
                (0.125, "#.##", "0.13"),
                (-0.125, "#.##", "-0.13"),
                (2.675, "#.##", "2.68"),
                (1.004_999_999_99, "#.##", "1"),
                (0.5, "#", "1"),
                (-0.4, "#", "0"),
                (-0.001, "#.##", "0"),
                (1.005, "0.00", "1.01"),
                (2.0625, "#.###", "2.063"),
                (1e21, "#.##", "1000000000000000000000"),
                (1_234_567.891, "#,###.##", "1,234,567.89"),
                (1_234_567.891, "#,##0.00", "1,234,567.89"),
                (-1_234_567.5, "#,##0", "-1,234,568"),
                (5.5, "$#.##", "$5.5"),
                (-5.5, "#.## USD", "-5.5 USD"),
                (5.0, "000.00", "005.00"),
                (0.1256, "#.#%", "12.6%"),
                (123_456_789_012.345_67, "#.##", "123456789012.35"),
                (0.5, ".##", ".5"),
                (5.0, ".##", "5.0"),
                (0.0, ".##", ".0"),
                (0.5, "#.0#", ".5"),
                (0.5, "##.00", ".50"),
                (5.0, "#.", "5."),
                (5.0, "#.0#", "5.0"),
                (0.0, "#", "0"),
                (0.0, "#.##", "0"),
                (0.0, "0", "0"),
                (0.5, "%", "%50"),
                (2.5, "abc", "abc3"),
                (1.5, "#.##;neg", "1.5"),
                (1234.5678, "#;(#)", "1235"),
                (-1234.5678, "#.#;(#.#)", "(1234.6)"),
                (
                    1.0 / 3.0,
                    "0.00000000000000000000",
                    "0.33333333333333330000",
                ),
                (9.999, "#.##", "10"),
            ],
        );
    }

    /// Read off TradingView's `str.format("{0,number,pattern}", x)` on 2026-12-02.
    #[test]
    fn ints_keep_every_digit() {
        let format = |value: i64, pattern: &str| DecimalPattern::parse(pattern).format_int(value);
        assert_eq!(
            format(9_007_199_254_740_993, "#,##0.###"),
            "9,007,199,254,740,993"
        );
        assert_eq!(format(i64::MIN, "#,##0%"), "-922,337,203,685,477,580,800%");
        assert_eq!(format(0, "#"), "0");
        assert_eq!(format(-5, "$0.00"), "-$5.00");
    }

    #[test]
    fn binary_values_round_half_even() {
        check(
            Rounding::Binary,
            &[
                (1.005, "#.##", "1"),
                (2.675, "#.##", "2.67"),
                (0.125, "#.##", "0.12"),
                (0.5, "#", "0"),
                (0.0, "#", "0"),
                (0.5, "#.##", "0.5"),
                (0.5, ".##", ".5"),
                (0.5, "#.0#", ".5"),
                (1_234_567.5, "#", "1234568"),
                (-0.001, "#.##", "-0"),
                (-0.2, "#,###", "-0"),
                (0.125, "#,##0%", "12%"),
                (0.135, "#,##0%", "14%"),
                (1_234_567.891, "#,###.##", "1,234,567.89"),
                (1_234_567.891, "#,##.##", "1,23,45,67.89"),
                (0.5, "#,##0.00", "0.50"),
                (-5.5, "$#.##", "-$5.5"),
                (-1234.5678, "#;(#)", "(1235)"),
                (5.0, "#.", "5."),
                (1234.5678, "format.mintick", "format1235.mintick"),
                (1234.5678, " #.##", " 1234.57"),
                (f64::INFINITY, "#.##", "\u{221e}"),
                (f64::NEG_INFINITY, "#.##", "-\u{221e}"),
                (1e22, "#,##0.###", "10,000,000,000,000,000,000,000"),
                (
                    123_456_789_012_345_678.0,
                    "#,##0.###",
                    "123,456,789,012,345,680",
                ),
            ],
        );
    }
}
