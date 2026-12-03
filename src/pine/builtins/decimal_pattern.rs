//! Number patterns (`#,##0.00`, `$#.##;($#.##)`, `#.#%`) as TradingView reads them. `str.tostring`
//! and `str.format()` share the syntax, which is Java's `DecimalFormat`, and differ in how they
//! round and in what `¤` stands for (measured on TradingView, 2026-12-02 and 2026-12-03). What Java
//! refuses is refused here, in its words.

use std::borrow::Cow;

/// Characters picked out of a pattern or template, in order. It stays a slice of the source while
/// they are next to each other, so reading one allocates only where quotes cut it.
pub(super) struct Gathered<'a> {
    source: &'a str,
    start: usize,
    end: usize,
    owned: Option<String>,
}

impl<'a> Gathered<'a> {
    pub(super) fn new(source: &'a str) -> Self {
        Self {
            source,
            start: 0,
            end: 0,
            owned: None,
        }
    }

    /// Adds `text`, which stands in for something in the source.
    fn insert(&mut self, text: &str) {
        let so_far = &self.source[self.start..self.end];
        self.owned
            .get_or_insert_with(|| so_far.to_owned())
            .push_str(text);
    }

    /// Adds `c`, found at byte `at` of the source.
    pub(super) fn push(&mut self, at: usize, c: char) {
        if let Some(owned) = &mut self.owned {
            owned.push(c);
        } else if self.start == self.end {
            (self.start, self.end) = (at, at + c.len_utf8());
        } else if self.end == at {
            self.end += c.len_utf8();
        } else {
            let mut owned = self.source[self.start..self.end].to_owned();
            owned.push(c);
            self.owned = Some(owned);
        }
    }

    /// What was gathered so far, leaving nothing.
    pub(super) fn take(&mut self) -> Cow<'a, str> {
        let text = match self.owned.take() {
            Some(owned) => Cow::Owned(owned),
            None => Cow::Borrowed(&self.source[self.start..self.end]),
        };
        (self.start, self.end) = (0, 0);
        text
    }
}

/// Which digits a value is rounded from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rounding {
    /// `str.format()` and `log.*()`: the exact binary value, ties to even, so `1.005` with `#.##`
    /// is `1`. A negative value keeps its sign even when it rounds to zero (`-0`).
    Binary,
    /// `str.tostring()`, halves away from zero. A pattern with decimals and no `%` first rounds
    /// the shortest digits that read back as the value (`1.005` with `#.##` is `1.01`), before a
    /// `‰` multiplies or an exponent splits it; what rounds away is then a zero with no sign.
    /// Otherwise the exact binary value is rounded and the sign stays (`-0%`, `-$0`, `(0)`) unless
    /// the text would be a bare `-0`.
    Written,
}

/// The text before and after the digits, without its quotes.
#[derive(Clone, Debug, Default, PartialEq)]
struct Affixes<'a> {
    prefix: Cow<'a, str>,
    suffix: Cow<'a, str>,
}

/// The digit places of one side of a `;`, counted as they are read.
#[derive(Default)]
struct Places {
    any: bool,
    point: bool,
    integer_zeros: usize,
    integer_hashes: usize,
    fraction_zeros: usize,
    fraction_hashes: usize,
    /// Places since the last `,` of the integer part.
    since_comma: Option<usize>,
    /// `#`s that follow a `0`.
    trailing_hashes: usize,
}

impl Places {
    /// Takes a digit place, point or comma; `Err` is what Java says of one that cannot be there.
    fn read(&mut self, c: char) -> Result<(), &'static str> {
        self.any = true;
        match c {
            '.' if self.point => return Err("Multiple decimal separators"),
            '0' if self.trailing_hashes > 0 => return Err("Unexpected '0'"),
            '#' if self.integer_zeros + self.fraction_zeros > 0 => self.trailing_hashes += 1,
            _ => {}
        }
        match (c, self.point) {
            ('.', _) => self.point = true,
            // A `,` among the decimals leaves no group, which Java refuses.
            (',', _) => self.since_comma = Some(0),
            ('0' | '#', false) => {
                if c == '0' {
                    self.integer_zeros += 1;
                } else {
                    self.integer_hashes += 1;
                }
                if let Some(places) = &mut self.since_comma {
                    *places += 1;
                }
            }
            ('0', true) => self.fraction_zeros += 1,
            ('#', true) => self.fraction_hashes += 1,
            _ => {}
        }
        Ok(())
    }

    /// Whether Java takes the places as a whole: `0#`, `#.#0` and `#,` it does not.
    fn well_formed(&self) -> bool {
        let integer = self.integer_zeros + self.integer_hashes;
        let mut zeros = self.integer_zeros + self.fraction_zeros;
        let mut trailing = self.trailing_hashes;
        let mut leading = self.integer_hashes + self.fraction_hashes - trailing;
        // `#.##` and `###.` are read as asking for one digit.
        if zeros == 0 && leading > 0 && self.point {
            let first = integer.max(1);
            trailing = leading - first;
            leading = first - 1;
            zeros = 1;
        }
        let misplaced = if self.point {
            integer < leading || integer > leading + zeros
        } else {
            trailing > 0
        };
        !misplaced && self.since_comma != Some(0)
    }
}

/// One side of a `;`.
struct Subpattern<'a> {
    affixes: Affixes<'a>,
    places: Places,
    /// The fewest exponent digits of an `E0` pattern.
    exponent: Option<usize>,
    /// 100 for a `%` outside quotes, 1000 for `‰`.
    scale: u32,
}

#[derive(Clone, Debug)]
pub struct DecimalPattern<'a> {
    rounding: Rounding,
    positive: Affixes<'a>,
    /// The affixes after a `;`; without them a negative number is `-` and the positive ones.
    negative: Option<Affixes<'a>>,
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
    /// A `%` anywhere in the pattern, quoted ones included.
    names_percent: bool,
}

const PERMILLE: char = '\u{2030}';
const CURRENCY: char = '\u{a4}';
/// The fraction places of the empty pattern, as many as an `f64` can have.
const EVERY_DIGIT: usize = 340;
/// Up to this many places, below [`PLAIN_BELOW`], rounding the binary value and dropping the
/// trailing zeros is all there is to do.
const PLAIN_PLACES: usize = 4;
const PLAIN_BELOW: f64 = 1e9;
/// Significant digits of an `E0` pattern that names no places: all an `f64` has.
const ALL_DIGITS: usize = 17;

/// A zero with nothing around it: `0`, `000`, `.00`, `0.`.
fn is_bare_zero(text: &str) -> bool {
    text.bytes().all(|b| b == b'0' || b == b'.')
}

fn is_number_character(c: char) -> bool {
    matches!(c, '#' | '0' | ',' | '.')
}

/// What Java says of `pattern`, which it refuses for `problem`.
fn refusal(problem: &str, pattern: &str) -> String {
    let place = if problem.starts_with("Malformed") {
        ""
    } else {
        "in pattern "
    };
    format!("{problem} {place}\"{pattern}\"")
}

/// Reads one side of `pattern` from `side`, up to a `;` outside quotes, and returns what follows it.
/// Every `0`, `#`, `,` and `.` outside quotes is a digit place, also one after other text.
fn subpattern<'a>(
    side: &'a str,
    pattern: &str,
    negative: bool,
    rounding: Rounding,
) -> Result<(Subpattern<'a>, Option<&'a str>), String> {
    let mut places = Places::default();
    let mut prefix = Gathered::new(side);
    let mut suffix = Gathered::new(side);
    let mut exponent = None;
    let mut scale = 1;
    let mut rest = None;
    let mut quoted = false;
    let mut after_digits = false;
    let mut characters = side.char_indices().peekable();
    while let Some((mut at, c)) = characters.next() {
        let literal = if c == '\'' {
            let Some((second, _)) = characters.next_if(|(_, next)| *next == '\'') else {
                quoted = !quoted;
                continue;
            };
            at = second;
            true
        } else {
            quoted
        };
        let mut stands_for = None;
        if !literal {
            if c == ';' {
                if negative || !places.any {
                    return Err(refusal("Unquoted special character ';'", pattern));
                }
                rest = Some(&side[at + 1..]);
                break;
            }
            if is_number_character(c) {
                places
                    .read(c)
                    .map_err(|problem| refusal(problem, pattern))?;
                continue;
            }
            if c == 'E' && !after_digits && places.any {
                let mut zeros = 0;
                while characters.next_if(|(_, next)| *next == '0').is_some() {
                    zeros += 1;
                }
                if zeros == 0 {
                    return Err(refusal("Malformed exponential pattern", pattern));
                }
                after_digits = true;
                exponent = Some(zeros);
                continue;
            }
            match c {
                '%' | PERMILLE => {
                    if scale != 1 {
                        return Err(refusal("Too many percent/per mille characters", pattern));
                    }
                    scale = if c == '%' { 100 } else { 1000 };
                }
                CURRENCY => {
                    let international = characters.next_if(|(_, next)| *next == CURRENCY);
                    stands_for = Some(match (rounding, international.is_some()) {
                        (Rounding::Binary, false) => "$",
                        (Rounding::Binary, true) => "USD",
                        (Rounding::Written, false) => "\u{a4}",
                        (Rounding::Written, true) => "XXX",
                    });
                }
                _ => {}
            }
        }
        let affix = if places.any {
            after_digits = true;
            &mut suffix
        } else {
            &mut prefix
        };
        match stands_for {
            Some(text) => affix.insert(text),
            None => affix.push(at, c),
        }
    }
    if quoted || !places.well_formed() {
        return Err(refusal("Malformed pattern", pattern));
    }
    let affixes = Affixes {
        prefix: prefix.take(),
        suffix: suffix.take(),
    };
    let part = Subpattern {
        affixes,
        places,
        exponent,
        scale,
    };
    Ok((part, rest))
}

impl<'a> DecimalPattern<'a> {
    /// `pattern` as the formatter that rounds by `rounding` reads it. `Err` is why it stops the
    /// script.
    pub fn parse(pattern: &'a str, rounding: Rounding) -> Result<Self, String> {
        let (positive, rest) = subpattern(pattern, pattern, false, rounding)?;
        // A negative form that reads like the positive one is none: `-` is added (Java).
        let negative = match rest.filter(|rest| !rest.is_empty()) {
            Some(rest) => Some(subpattern(rest, pattern, true, rounding)?.0.affixes),
            None => None,
        }
        .filter(|affixes| *affixes != positive.affixes);
        let places = positive.places;
        let mut min_integer = places.integer_zeros;
        let mut min_fraction = places.fraction_zeros;
        let mut max_fraction = min_fraction + places.fraction_hashes;
        let mut group = places.since_comma.filter(|size| *size > 0);
        // A pattern with a point and no `0` still asks for one digit: `#.##` writes `0.5`, and
        // `.##` writes `5.0`.
        if min_integer + min_fraction == 0 && places.point {
            if places.integer_hashes > 0 {
                min_integer = 1;
            } else if places.fraction_hashes > 0 {
                min_fraction = 1;
            }
        }
        // `str.tostring(x, "")` is Java's default: groups of three and every digit.
        if pattern.is_empty() {
            max_fraction = EVERY_DIGIT;
            group = Some(3);
        }
        Ok(Self {
            rounding,
            negative,
            names_percent: pattern.contains('%'),
            min_integer,
            max_integer: places.integer_zeros + places.integer_hashes,
            min_fraction,
            max_fraction,
            group,
            bare_point: places.point && max_fraction == 0,
            exponent: positive.exponent,
            scale: positive.scale,
            positive: positive.affixes,
        })
    }

    /// `x` written with this pattern; `x` is not NaN. An infinity is `∞`.
    pub fn format(&self, x: f64) -> String {
        let rounding = self.rounding;
        let mut magnitude = x.abs();
        let mut negative = x < 0.0;
        // Not for a pattern with a `%`, even a quoted one.
        let rounds_first = rounding == Rounding::Written
            && self.max_fraction > 0
            && !self.names_percent
            && magnitude.is_finite();
        let mut rounded = None;
        if rounds_first {
            let digits = round_half_up(magnitude.to_string(), self.max_fraction);
            negative &= digits.bytes().any(|b| b.is_ascii_digit() && b != b'0');
            if self.scale == 1 && self.exponent.is_none() {
                rounded = Some(digits);
            } else {
                magnitude = digits.parse().unwrap_or(magnitude);
            }
        }
        let scaled = magnitude * f64::from(self.scale);
        let mut text = self.opening(negative);
        if !scaled.is_finite() {
            text.push('\u{221e}');
        } else if let Some(width) = self.exponent {
            text.push_str(&self.scientific(scaled, rounding, width));
        } else {
            let digits = rounded.unwrap_or_else(|| self.digits(scaled, rounding));
            self.push_number(&mut text, &digits);
        }
        self.close(&mut text, negative);
        // A bare `-0` is written as zero is: with the positive form.
        if rounding == Rounding::Written && text.strip_prefix('-').is_some_and(is_bare_zero) {
            return format!(
                "{}{}{}",
                self.positive.prefix,
                &text[1..],
                self.positive.suffix
            );
        }
        text
    }

    /// An int with every one of its digits, which an `f64` would lose past 2^53. An `E0` pattern
    /// shows few of them, and takes the `f64`.
    pub fn format_int(&self, value: i64) -> String {
        if self.exponent.is_some() {
            return self.format(value as f64);
        }
        let digits = u128::from(value.unsigned_abs()) * u128::from(self.scale);
        let mut text = self.opening(value < 0);
        self.push_number(&mut text, &digits.to_string());
        self.close(&mut text, value < 0);
        text
    }

    fn affixes(&self, negative: bool) -> &Affixes<'a> {
        self.negative
            .as_ref()
            .filter(|_| negative)
            .unwrap_or(&self.positive)
    }

    /// What goes before the digits.
    fn opening(&self, negative: bool) -> String {
        let mut text = String::with_capacity(32);
        if negative && self.negative.is_none() {
            text.push('-');
        }
        text.push_str(&self.affixes(negative).prefix);
        text
    }

    /// What goes after them.
    fn close(&self, text: &mut String, negative: bool) {
        text.push_str(&self.affixes(negative).suffix);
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
        match rounding {
            // What was not rounded first (a `%` pattern, or one with no decimals) rounds the
            // exact binary value, halves up.
            Rounding::Written => {
                let shortest = magnitude.to_string();
                let places = shortest
                    .split_once('.')
                    .map_or(0, |(_, fraction)| fraction.len());
                if places <= self.max_fraction {
                    shortest
                } else {
                    binary_half_up(magnitude, self.max_fraction)
                }
            }
            // Java rounds the binary value, but writes no digit the shortest form lacks: `0.1`
            // with twenty places is `0.1`, and `1e22` has no stray ones.
            Rounding::Binary => {
                // A whole number keeps its shortest digits (`1e22` has no stray ones).
                if magnitude.fract() == 0.0 {
                    return magnitude.to_string();
                }
                let rounded = format!("{magnitude:.*}", self.max_fraction);
                // Floats this small are spaced far finer than the last place, so the shortest
                // digits cannot disagree.
                if self.max_fraction <= PLAIN_PLACES && magnitude < PLAIN_BELOW {
                    return rounded;
                }
                let shortest = magnitude.to_string();
                let places = shortest
                    .split_once('.')
                    .map_or(0, |(_, fraction)| fraction.len());
                if places <= self.max_fraction {
                    shortest
                } else {
                    rounded
                }
            }
        }
    }

    /// Writes rounded decimal text, padded and grouped.
    fn push_number(&self, text: &mut String, digits: &str) {
        let (integer, fraction) = digits.split_once('.').unwrap_or((digits, ""));
        let fraction = fraction.trim_end_matches('0');
        let decimals = fraction.len().max(self.min_fraction);
        // With no integer digit asked for, `0.5` is `.5`; a lone zero stays.
        let integer = if integer == "0" && self.min_integer == 0 && decimals > 0 {
            ""
        } else {
            integer
        };
        let width = integer.len().max(self.min_integer);
        let padding = width - integer.len();
        for index in 0..width {
            if let Some(size) = self.group
                && index > 0
                && (width - index).is_multiple_of(size)
            {
                text.push(',');
            }
            let digit = index.checked_sub(padding);
            text.push(digit.map_or('0', |at| char::from(integer.as_bytes()[at])));
        }
        if decimals > 0 || self.bare_point {
            text.push('.');
            text.push_str(fraction);
            text.extend(std::iter::repeat_n('0', decimals - fraction.len()));
        }
    }
}

/// The first `places` significant digits of a magnitude, without trailing zeros, and where the
/// point stands among them (`1234.5` is `("12345", 4)`, `0.05` is `("5", -1)`). Zero has none.
fn significant(magnitude: f64, places: usize, rounding: Rounding) -> (String, i64) {
    if magnitude == 0.0 {
        return (String::new(), 0);
    }
    // Java sends a tie to the even digit of the binary value, except for a whole number, whose tie
    // goes up (`1005` with `0.##E0` is `1.01E3`, `2.5` with `#E0` is `.2E1`).
    let (digits, point) = match rounding {
        Rounding::Binary if magnitude.fract() != 0.0 => {
            let text = format!("{magnitude:.*e}", places - 1);
            let (mantissa, exponent) = text.split_once('e').unwrap_or((text.as_str(), "0"));
            let point = exponent.parse::<i64>().unwrap_or(0) + 1;
            (mantissa.replace('.', ""), point)
        }
        _ => {
            let text = magnitude.to_string();
            let (integer, fraction) = text.split_once('.').unwrap_or((text.as_str(), ""));
            let all = format!("{integer}{fraction}");
            let digits = all.trim_start_matches('0');
            let point = integer.len() as i64 - (all.len() - digits.len()) as i64;
            let kept = digits.len().min(places);
            // Rounded as a fraction of one, so a carry shows as a new integer digit.
            let rounded = round_half_up(format!("0.{digits}"), kept);
            match rounded.split_once('.') {
                Some(("0", fraction)) => (fraction.to_owned(), point),
                _ => ("1".to_owned(), point + 1),
            }
        }
    };
    (digits.trim_end_matches('0').to_owned(), point)
}

/// A magnitude rounded to `places` fraction digits by its exact binary value, halves up.
/// `format!` rounds that value too, but sends a tie to the even digit. A tie takes a value whose
/// product with 2^(places+1) is whole, and `places + 1` digits write such a value exactly.
fn binary_half_up(magnitude: f64, places: usize) -> String {
    if (magnitude * 2f64.powi(places as i32 + 1)).fract() == 0.0 {
        round_half_up(format!("{magnitude:.*}", places + 1), places)
    } else {
        format!("{magnitude:.places$}")
    }
}

/// Rounds plain decimal text (`"1.005"`) to `places` fraction digits, a following 5 or more
/// going up. Works in the text it was given.
fn round_half_up(text: String, places: usize) -> String {
    let Some(point) = text.find('.') else {
        return text;
    };
    if text.len() - point - 1 <= places {
        return text;
    }
    let mut bytes = text.into_bytes();
    let up = bytes[point + 1 + places] >= b'5';
    bytes.truncate(if places == 0 {
        point
    } else {
        point + 1 + places
    });
    if up {
        let mut carry = true;
        for byte in bytes.iter_mut().rev().filter(|byte| **byte != b'.') {
            if *byte == b'9' {
                *byte = b'0';
            } else {
                *byte += 1;
                carry = false;
                break;
            }
        }
        if carry {
            bytes.insert(0, b'1');
        }
    }
    // Only ASCII digits and a point were changed, so this keeps the buffer.
    String::from_utf8(bytes).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(rounding: Rounding, cases: &[(f64, &str, &str)]) {
        for (value, pattern, text) in cases {
            let parsed = DecimalPattern::parse(pattern, rounding).expect(pattern);
            assert_eq!(parsed.format(*value), *text, "{value} with {pattern}");
        }
    }

    /// Against the value's whole binary expansion (no `f64` has more than 1074 decimals): ties,
    /// their neighbours on both sides, and decimals that only look like ties.
    #[test]
    fn binary_values_round_half_up_as_their_every_digit_says() {
        for places in [0, 1, 2, 3, 6] {
            for step in 0..2000_u32 {
                let step = f64::from(step);
                for tie in [
                    step / 2.0,
                    step / 64.0,
                    step / 1000.0 + 0.0005,
                    step * 1e13 + 0.5,
                ] {
                    for value in [tie.next_down().max(0.0), tie, tie.next_up()] {
                        let every_digit = format!("{value:.1100}");
                        assert_eq!(
                            binary_half_up(value, places),
                            round_half_up(every_digit, places),
                            "{value} to {places} places"
                        );
                    }
                }
            }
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

    /// Read off TradingView on 2026-12-03, from random patterns.
    #[test]
    fn signs_follow_tradingview_in_odd_patterns() {
        check(
            Rounding::Written,
            &[
                (-0.004, ".#' %'", "-.0 %"),
                (-0.000_007, "x.0000' %'", "-x.0000 %"),
                (-9999.999, "(000.########);(#)", "-(9999.999)"),
                (-0.000_000_3, "$000K;-#", "$000K"),
                (-1.5, "#;#", "-2"),
            ],
        );
        check(Rounding::Binary, &[(-0.000_000_3, "$000K;-#", "-000")]);
    }

    /// Read off TradingView on 2026-12-03: which digits `%` and exponent patterns round.
    #[test]
    fn percent_rounds_the_binary_value_and_exponents_round_first() {
        check(
            Rounding::Written,
            &[
                (94.1355, "EUR #,##.0%", "EUR 94,13.5%"),
                (-0.846_15, "0.0000' %'", "-0.8461 %"),
                (-919.935, "''#.0#' %';#-", "919.93-"),
                (0.001_25, "#.##%", "0.13%"),
                (0.846_15, "#.##%", "84.61%"),
                (1.005, "0.00' %'", "1.00 %"),
                (2.675, "0.00' %'", "2.67 %"),
                (1.005, "0.##E0", "1.01E0"),
                (0.001_25, "0.##E0", "0E0"),
                (0.846_15, "0.##E0", "8.5E-1"),
                (0.005_005, "0.00#E0", "5.00E-3"),
                (94.1355, "0.00#E0", "9.414E1"),
            ],
        );
    }

    #[test]
    fn ints_keep_every_digit() {
        let format = |value: i64, pattern: &str| {
            DecimalPattern::parse(pattern, Rounding::Binary)
                .expect(pattern)
                .format_int(value)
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

    /// Read off TradingView on 2026-12-03: digit places after other text still count.
    #[test]
    fn places_after_text_are_still_places() {
        check(
            Rounding::Written,
            &[
                (1234.5678, "#K0", "1235K"),
                (-0.5, "#K0", "-1K"),
                (1234.5678, "#x0.0", "1234.6x"),
                (1234.5678, "# a.b", "1235. ab"),
                (1234.5678, "#K,###", "1,235K"),
                (-0.5, "0 000", "-0001 "),
                (1234.5678, "#.# #", "1234.57 "),
                (1234.5678, "abc#def#", "abc1235def"),
                (1234.5678, "0E0E0", "12E2E"),
                (1234.5678, "#,#,#", "1,2,3,5"),
                (1234.5678, "#;", "1235"),
                (1234.5678, "", "1,234.5678"),
                (-0.5, "", "-.5"),
                (0.0, "", "0"),
                (1234.5678, "\u{a4}#", "\u{a4}1235"),
                (1234.5678, "\u{a4}\u{a4}#", "XXX1235"),
            ],
        );
        check(
            Rounding::Binary,
            &[
                (1234.5678, "\u{a4}#", "$1235"),
                (1234.5678, "\u{a4}\u{a4} #", "USD 1235"),
                (1005.0, "0.##E0", "1.01E3"),
                (125.0, "0.#E0", "1.3E2"),
                (25.0, "#E0", ".3E2"),
                (2.5, "#E0", ".2E1"),
                (100.5, "0.##E0", "1E2"),
            ],
        );
    }

    /// Read off TradingView on 2026-12-03: what Java refuses, and what it says of it.
    #[test]
    fn what_java_refuses_is_refused() {
        for (pattern, problem) in [
            ("#.#.#", "Multiple decimal separators in pattern"),
            ("0#", "Malformed pattern"),
            ("#0#", "Malformed pattern"),
            ("#.0#0", "Unexpected '0' in pattern"),
            ("#,", "Malformed pattern"),
            ("#.#,#", "Malformed pattern"),
            ("#,.#", "Malformed pattern"),
            (",", "Malformed pattern"),
            ("#%%", "Too many percent/per mille characters in pattern"),
            (
                "#%\u{2030}",
                "Too many percent/per mille characters in pattern",
            ),
            ("0.0;;", "Unquoted special character ';' in pattern"),
            (";#", "Unquoted special character ';' in pattern"),
            (";", "Unquoted special character ';' in pattern"),
            ("#;#;#", "Unquoted special character ';' in pattern"),
            ("0.0E", "Malformed exponential pattern"),
            ("#.##E+0", "Malformed exponential pattern"),
            ("#E#", "Malformed exponential pattern"),
            ("#'", "Malformed pattern"),
            ("'#", "Malformed pattern"),
            ("#,###.##,", "Malformed pattern"),
            ("#.# x.", "Multiple decimal separators in pattern"),
        ] {
            for rounding in [Rounding::Written, Rounding::Binary] {
                let said = DecimalPattern::parse(pattern, rounding).expect_err(pattern);
                assert_eq!(said, format!("{problem} \"{pattern}\""));
            }
        }
    }
}
