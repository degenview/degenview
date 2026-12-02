//! Number patterns (`#,##0.00`, `$#.##;($#.##)`, `#.#%`) as TradingView reads them. `str.tostring`
//! and `str.format()` share the syntax, which is Java's `DecimalFormat`, and differ in how they
//! round (measured on TradingView, 2026-12-02). A pattern TradingView refuses (an unclosed quote
//! in `str.tostring`) is not refused here.

/// Which digits a value is rounded from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rounding {
    /// `str.format()` and `log.*()`: the exact binary value, ties to even, so `1.005` with `#.##`
    /// is `1`. A negative value keeps its sign even when it rounds to zero (`-0`).
    Binary,
    /// `str.tostring()`: the shortest digits that read back as the value, halves away from zero,
    /// so `1.005` with `#.##` is `1.01`. A pattern with decimals rounds the value to them first
    /// (before a `‰` multiplies it), so what rounds away is a zero with no sign. Otherwise the
    /// sign stays (`-0%`, `-$0`, `(0)`) unless the text would be a bare `-0`.
    Written,
}

/// The text before and after the digits, without its quotes.
#[derive(Clone, Debug, Default)]
struct Affixes {
    prefix: String,
    suffix: String,
}

/// One side of a `;`.
#[derive(Default)]
struct Subpattern {
    affixes: Affixes,
    /// The digit places: `#`, `0`, `,` and `.`.
    places: String,
    /// The fewest exponent digits of an `E0` pattern.
    exponent: Option<usize>,
    /// 100 for a `%` outside quotes, 1000 for `‰`.
    scale: u32,
}

#[derive(Clone, Debug)]
pub struct DecimalPattern {
    positive: Affixes,
    /// The affixes after a `;`; without them a negative number is `-` and the positive ones.
    negative: Option<Affixes>,
    min_integer: usize,
    /// Integer places, which decide the exponent's step in an `E0` pattern.
    max_integer: usize,
    min_fraction: usize,
    max_fraction: usize,
    /// Digits between two commas of the integer part.
    group: Option<usize>,
    /// A point with no digit places after it (`#.`) is always written.
    bare_point: bool,
    exponent: Option<usize>,
    scale: u32,
}

const PERMILLE: char = '\u{2030}';
/// Significant digits of an `E0` pattern that names no places: all an `f64` has.
const ALL_DIGITS: usize = 17;

/// A zero with nothing around it: `0`, `000`, `.00`, `0.`.
fn is_bare_zero(text: &str) -> bool {
    text.bytes().all(|b| b == b'0' || b == b'.')
}

fn is_number_character(c: char) -> bool {
    matches!(c, '#' | '0' | ',' | '.')
}

/// Reads a pattern up to a `;` outside quotes, and returns what follows it.
fn subpattern(pattern: &str) -> (Subpattern, Option<&str>) {
    let mut part = Subpattern {
        scale: 1,
        ..Subpattern::default()
    };
    let mut quoted = false;
    let mut after_digits = false;
    let mut characters = pattern.char_indices().peekable();
    while let Some((at, c)) = characters.next() {
        let literal = if c == '\'' {
            if characters.next_if(|(_, next)| *next == '\'').is_none() {
                quoted = !quoted;
                continue;
            }
            true
        } else {
            quoted
        };
        if !literal {
            if c == ';' {
                return (part, Some(&pattern[at + 1..]));
            }
            if is_number_character(c) && !after_digits {
                part.places.push(c);
                continue;
            }
            if c == 'E' && !after_digits && !part.places.is_empty() {
                let mut zeros = 0;
                while characters.next_if(|(_, next)| *next == '0').is_some() {
                    zeros += 1;
                }
                after_digits = true;
                if zeros > 0 {
                    part.exponent = Some(zeros);
                    continue;
                }
            }
            match c {
                '%' => part.scale = 100,
                PERMILLE => part.scale = 1000,
                _ => {}
            }
        }
        if part.places.is_empty() {
            part.affixes.prefix.push(c);
        } else {
            after_digits = true;
            part.affixes.suffix.push(c);
        }
    }
    (part, None)
}

impl DecimalPattern {
    pub fn parse(pattern: &str) -> Self {
        let (positive, rest) = subpattern(pattern);
        let places = positive.places.as_str();
        let (integer, fraction) = match places.split_once('.') {
            Some((integer, fraction)) => (integer, Some(fraction)),
            None => (places, None),
        };
        let count = |text: &str, wanted: char| text.chars().filter(|c| *c == wanted).count();
        let integer_hashes = count(integer, '#');
        let fraction_text = fraction.unwrap_or_default();
        let fraction_hashes = count(fraction_text, '#');
        let mut min_integer = count(integer, '0');
        let max_integer = min_integer + integer_hashes;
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
        let group = integer
            .rfind(',')
            .map(|comma| integer.len() - comma - 1)
            .filter(|size| *size > 0);
        let bare_point = fraction.is_some() && max_fraction == 0;
        Self {
            negative: rest.map(|rest| subpattern(rest).0.affixes),
            min_integer,
            max_integer,
            min_fraction,
            max_fraction,
            group,
            bare_point,
            exponent: positive.exponent,
            scale: positive.scale,
            positive: positive.affixes,
        }
    }

    /// `x` written with this pattern; `x` is not NaN. An infinity is `∞`.
    pub fn format(&self, x: f64, rounding: Rounding) -> String {
        let mut magnitude = x.abs();
        let mut negative = x < 0.0;
        // Not for `%`, nor for an exponent, which counts digits from the first one.
        let rounds_first = rounding == Rounding::Written
            && self.max_fraction > 0
            && self.scale != 100
            && self.exponent.is_none()
            && magnitude.is_finite();
        if rounds_first {
            let rounded = round_half_up(&magnitude.to_string(), self.max_fraction);
            magnitude = rounded.parse().unwrap_or(magnitude);
            negative &= magnitude != 0.0;
        }
        let scaled = magnitude * f64::from(self.scale);
        let body = if !scaled.is_finite() {
            "\u{221e}".to_owned()
        } else if let Some(width) = self.exponent {
            self.scientific(scaled, rounding, width)
        } else {
            self.body(&self.digits(scaled, rounding))
        };
        let text = self.affixed(negative, &body);
        match text.strip_prefix('-') {
            Some(rest) if rounding == Rounding::Written && is_bare_zero(rest) => rest.to_owned(),
            _ => text,
        }
    }

    /// An int with every one of its digits, which an `f64` would lose past 2^53. An `E0` pattern
    /// shows few of them, and takes the `f64`.
    pub fn format_int(&self, value: i64, rounding: Rounding) -> String {
        if self.exponent.is_some() {
            return self.format(value as f64, rounding);
        }
        let digits = u128::from(value.unsigned_abs()) * u128::from(self.scale);
        self.affixed(value < 0, &self.body(&digits.to_string()))
    }

    fn affixed(&self, negative: bool, body: &str) -> String {
        let (sign, affixes) = match (negative, &self.negative) {
            (true, Some(affixes)) => ("", affixes),
            (true, None) => ("-", &self.positive),
            (false, _) => ("", &self.positive),
        };
        format!("{sign}{}{body}{}", affixes.prefix, affixes.suffix)
    }

    /// A finite magnitude as `digits E exponent`, as Java writes it: with more integer places than
    /// `0`s the exponent is a multiple of their count (`##0.##E0` is engineering notation).
    fn scientific(&self, magnitude: f64, rounding: Rounding, width: usize) -> String {
        let places = match self.max_integer + self.max_fraction {
            0 => ALL_DIGITS,
            places => places,
        };
        let (digits, point) = significant(magnitude, places, rounding);
        let step = self.max_integer as i64;
        let mut min_integer = self.min_integer as i64;
        let exponent = if digits.is_empty() {
            0
        } else if step > 1 && step > min_integer {
            min_integer = 1;
            let below = if point >= 1 { point - 1 } else { point - step };
            below / step * step
        } else {
            point - min_integer
        };
        let integer = if digits.is_empty() {
            min_integer
        } else {
            (point - exponent).max(min_integer)
        }
        .max(0) as usize;
        let total = digits
            .len()
            .max(min_integer as usize + self.min_fraction)
            .max(integer);
        let mut text = String::new();
        for index in 0..total {
            if index == integer {
                text.push('.');
            }
            text.push(digits.as_bytes().get(index).map_or('0', |&d| char::from(d)));
        }
        if total == integer && self.bare_point {
            text.push('.');
        }
        let sign = if exponent < 0 { "-" } else { "" };
        format!("{text}E{sign}{:0width$}", exponent.unsigned_abs())
    }

    /// A finite magnitude as plain decimal text, rounded to the pattern's places.
    fn digits(&self, magnitude: f64, rounding: Rounding) -> String {
        let shortest = magnitude.to_string();
        match rounding {
            Rounding::Written => round_half_up(&shortest, self.max_fraction),
            // Java rounds the binary value, but writes no digit the shortest form lacks: `0.1`
            // with twenty places is `0.1`, and `1e22` has no stray ones.
            Rounding::Binary => {
                let places = shortest
                    .split_once('.')
                    .map_or(0, |(_, fraction)| fraction.len());
                if places <= self.max_fraction {
                    shortest
                } else {
                    format!("{magnitude:.*}", self.max_fraction)
                }
            }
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

/// The first `places` significant digits of a magnitude, without trailing zeros, and where the
/// point stands among them (`1234.5` is `("12345", 4)`, `0.05` is `("5", -1)`). Zero has none.
fn significant(magnitude: f64, places: usize, rounding: Rounding) -> (String, i64) {
    if magnitude == 0.0 {
        return (String::new(), 0);
    }
    let (digits, point) = match rounding {
        Rounding::Binary => {
            let text = format!("{magnitude:.*e}", places - 1);
            let (mantissa, exponent) = text.split_once('e').unwrap_or((text.as_str(), "0"));
            let point = exponent.parse::<i64>().unwrap_or(0) + 1;
            (mantissa.replace('.', ""), point)
        }
        Rounding::Written => {
            let text = magnitude.to_string();
            let (integer, fraction) = text.split_once('.').unwrap_or((text.as_str(), ""));
            let all = format!("{integer}{fraction}");
            let digits = all.trim_start_matches('0');
            let point = integer.len() as i64 - (all.len() - digits.len()) as i64;
            let kept = digits.len().min(places);
            // Rounded as a fraction of one, so a carry shows as a new integer digit.
            let rounded = round_half_up(&format!("0.{digits}"), kept);
            match rounded.split_once('.') {
                Some(("0", fraction)) => (fraction.to_owned(), point),
                _ => ("1".to_owned(), point + 1),
            }
        }
    };
    (digits.trim_end_matches('0').to_owned(), point)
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
    /// Read off TradingView on 2026-12-02: quoted text and exponents in `str.tostring` patterns.
    #[test]
    fn quotes_and_exponents_read_as_on_tradingview() {
        check(
            Rounding::Written,
            &[
                (1234.5, "'#'#", "#1235"),
                (-0.5, "'#'#", "-#1"),
                (1234.5, "#'%'", "1235%"),
                (-0.5, "#'%'", "-1%"),
                (1234.5, "''#", "'1235"),
                (-0.5, "''#", "-'1"),
                (1234.5, "#' items'", "1235 items"),
                (-0.5, "'$'#.##", "-$0.5"),
                (1234.5, "0.##E0", "1.23E3"),
                (-0.5, "0.##E0", "-5E-1"),
                (1234.5, "##0.##E0", "1.2345E3"),
                (-0.5, "##0.##E0", "-500E-3"),
                (1234.5, "#E0", ".1E4"),
                (-0.5, "#E0", "-.5E0"),
                (9.999, "0.#E00", "1E01"),
                (0.0, "0.##E0", "0E0"),
                (5.0, "# EUR", "5 EUR"),
            ],
        );
    }

    /// Read off TradingView on 2026-12-02: the sign of what rounds to zero, and `‰`.
    #[test]
    fn the_sign_of_a_zero_follows_tradingview() {
        check(
            Rounding::Written,
            &[
                (-0.0001, "$#", "-$0"),
                (-0.0001, "#K", "-0K"),
                (-0.0001, "0", "0"),
                (-0.005, "000", "000"),
                (-0.0001, "0%", "-0%"),
                (-0.0001, "#;(#)", "(0)"),
                (-0.0001, "$0.0", "$0.0"),
                (-0.0001, "0.0%", "-0.0%"),
                (-0.0001, "#.#%", "-0%"),
                (-0.0001, "x.", "-x0."),
                (-0.0001, "x", "-x0"),
                (-0.0001, "#.##;-#.##", "0"),
                (-0.0, "#;(#)", "0"),
                (-0.0, "0%", "0%"),
                (0.005, "#.##\u{2030}", "10\u{2030}"),
                (1.005, "#.##\u{2030}", "1010\u{2030}"),
                (-0.0001, "#.##\u{2030}", "0\u{2030}"),
                (1.005, "#%", "100%"),
            ],
        );
    }

    #[test]
    fn ints_keep_every_digit() {
        let format = |value: i64, pattern: &str| {
            DecimalPattern::parse(pattern).format_int(value, Rounding::Binary)
        };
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
                (0.1, "#.####################", "0.1"),
                (59_000.015, "#.##################", "59000.015"),
                (0.1 + 0.2, "#.####################", "0.30000000000000004"),
                (0.1, "0.000000000000000000", "0.100000000000000000"),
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
