//! The text of numbers and lists. `str.tostring` and the messages of `str.format()` and `log.*()`
//! are two formatters on TradingView, which share only the pattern syntax ([`DecimalPattern`]).
//! Patterns support `format.mintick` / `format.percent` / `format.volume`.

use super::decimal_pattern::{DecimalPattern, Rounding};
use super::strings::format_error;
use crate::runtime::string_limit::{Text, TooLong};
use crate::runtime::value::RuntimeValue;
use crate::syntax::token::{Diagnostic, SourceRange};

/// Fraction digits used for `format.mintick` when the mintick is unusable.
const FALLBACK_DECIMALS: usize = 2;
/// The most fraction digits a mintick can ask for.
const MAX_MINTICK_DECIMALS: usize = 16;
/// TradingView prints at most ten fraction digits (`1/3` is `0.3333333333`).
const DEFAULT_MAX_DIGITS: usize = 10;
/// From here on TradingView switches to an exponent, as JavaScript does (`1E21`).
const EXPONENT_FROM: f64 = 1e21;
/// A number in a message with no style: grouped, at most three fraction digits.
const MESSAGE_PATTERN: &str = "#,##0.###";

/// Why `str.tostring` or `str.format()` writes no text.
#[derive(Debug, PartialEq)]
pub enum Refused {
    /// A pattern or template TradingView stops the script on, with its words.
    Pattern(String),
    TooLong(TooLong),
}

impl Refused {
    /// The error that stops the script.
    pub fn at(self, range: SourceRange) -> Diagnostic {
        match self {
            Self::Pattern(message) => format_error(message, range),
            Self::TooLong(too_long) => too_long.at(range),
        }
    }
}

impl From<String> for Refused {
    fn from(message: String) -> Self {
        Self::Pattern(message)
    }
}

impl From<TooLong> for Refused {
    fn from(too_long: TooLong) -> Self {
        Self::TooLong(too_long)
    }
}

/// `str.tostring(value)`, with no format: what every text made of a value starts from.
pub fn text(value: &RuntimeValue, mintick: f64) -> String {
    format(value, None, mintick).expect("only a pattern is refused")
}

/// `str.tostring(value, pattern)`. `Err` is why TradingView stops the script: a pattern is only
/// read to write a finite number, so a wrong one passes with `na`.
pub fn format(value: &RuntimeValue, pattern: Option<&str>, mintick: f64) -> Result<String, String> {
    let x = match value {
        RuntimeValue::String(text) => return Ok(text.clone()),
        RuntimeValue::Bool(flag) => return Ok(flag.to_string()),
        RuntimeValue::Int(integer) if pattern.is_none() => return Ok(integer.to_string()),
        RuntimeValue::Int(_) | RuntimeValue::Float(_) => value.raw_number().unwrap_or(f64::NAN),
        RuntimeValue::Na => f64::NAN,
        _ => return Ok("NaN".to_owned()),
    };
    let finite = x.is_finite();
    // The constants' values are the bare words, so a literal word means the same. Only those words
    // are named formats: `inherit`, `price` and a spelled-out `format.percent` are patterns like
    // any other (`inherit5`, `format1235.percent`).
    Ok(match pattern {
        None if finite => plain(x),
        Some("volume") if finite => volume(x),
        Some("volume") if x.is_infinite() => "NaNT".to_owned(),
        Some("percent") if finite => patterned(value, x, "0.00")? + "%",
        Some("percent") => "NaN%".to_owned(),
        Some("mintick") if finite => on_tick(x, mintick),
        Some("mintick") if x.is_infinite() => {
            let sign = if x < 0.0 { "-" } else { "" };
            format!("{sign}Infinity")
        }
        Some("volume" | "mintick") => "NaN".to_owned(),
        Some(pattern) if finite => patterned(value, x, pattern)?,
        _ => "NaN".to_owned(),
    })
}

/// `str.tostring` of the number `x`, which `value` holds, with a number pattern.
fn patterned(value: &RuntimeValue, x: f64, pattern: &str) -> Result<String, String> {
    let parsed = DecimalPattern::parse(pattern, Rounding::Written)
        .map_err(|_| format!("Incorrect `format` used in `str.tostring()`: \"{pattern}\"."))?;
    Ok(match value {
        RuntimeValue::Int(integer) => parsed.format_int(*integer),
        _ => parsed.format(x),
    })
}

/// `x` with one of the patterns this module writes itself.
fn written(x: f64, pattern: &str) -> String {
    DecimalPattern::parse(pattern, Rounding::Written)
        .expect("a pattern of ours")
        .format(x)
}

/// `format.mintick`: the nearest tick, with the mintick's decimals. `x / mintick` decides a tie,
/// so with a 0.01 tick `1.005` is `1.00` and `2.675` is `2.68`, as on TradingView. With a tick of
/// 1 or more a whole number is written as it is (on a tick of 5, `3` is `3` and `3.2` is `5`).
/// (`math.round_to_mintick` is another rule there: `1.005` is `1.01`.)
fn on_tick(x: f64, mintick: f64) -> String {
    let (value, decimals) = if mintick > 0.0 && mintick.is_finite() {
        let decimals = decimals_of(mintick);
        // The quotient of a huge value overflows, where floats are spaced far wider than a
        // tick: the value stays as it is.
        let rounded = (x / mintick).round() * mintick;
        let whole_stays = mintick >= 1.0 && x.fract() == 0.0;
        let value = if rounded.is_finite() && !whole_stays {
            rounded
        } else {
            x
        };
        (value, decimals)
    } else {
        (x, FALLBACK_DECIMALS)
    };
    let text = format!("{value:.decimals$}");
    match text.strip_prefix('-') {
        Some(rest) if rest.bytes().all(|b| b == b'0' || b == b'.') => rest.to_owned(),
        _ => text,
    }
}

/// The fraction digits of a mintick (2 for `0.01` and `0.25`), found by arithmetic, which costs
/// far less per call than printing it.
fn decimals_of(mintick: f64) -> usize {
    let mut scaled = mintick;
    let mut decimals = 0;
    while decimals < MAX_MINTICK_DECIMALS && (scaled - scaled.round()).abs() > scaled * 1e-9 {
        scaled *= 10.0;
        decimals += 1;
    }
    decimals
}

/// A value as `str.format()` and `log.*()` write it with a plain `{0}`.
pub fn message(value: &RuntimeValue) -> String {
    match value {
        RuntimeValue::Int(_) | RuntimeValue::Float(_) => {
            message_number(value, &message_pattern("").expect("a pattern of ours"))
        }
        other => text(other, 0.0),
    }
}

/// The pattern of `{0,number,style}`; `Err` is why TradingView stops the script.
pub fn message_pattern(style: &str) -> Result<DecimalPattern<'_>, String> {
    let named = [
        ("", MESSAGE_PATTERN),
        ("integer", "#,##0"),
        ("percent", "#,##0%"),
        ("currency", "$#,##0.00"),
    ];
    let pattern = named
        .into_iter()
        .find(|(name, _)| style.trim().eq_ignore_ascii_case(name))
        .map_or(style, |(_, pattern)| pattern);
    DecimalPattern::parse(pattern, Rounding::Binary)
}

/// A number or `na` as `{0,number,pattern}` writes it.
pub fn message_number(value: &RuntimeValue, pattern: &DecimalPattern) -> String {
    if let RuntimeValue::Int(integer) = value {
        return pattern.format_int(*integer);
    }
    match value.raw_number().filter(|x| !x.is_nan()) {
        Some(x) => pattern.format(x),
        None => "NaN".to_owned(),
    }
}

/// Drops up to `trimmable` trailing zeros of the fraction, then a bare point and the sign of a
/// zero.
fn trimmed(mut text: String, trimmable: usize) -> String {
    if text.contains('.') {
        for _ in 0..trimmable {
            if !text.ends_with('0') {
                break;
            }
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    if text == "-0" {
        text = "0".to_owned();
    }
    text
}

/// A number with no format: the shortest digits that read back as the same value
/// (`123456789.12345679`), or the value rounded to ten fraction digits when there are more. The
/// rounding is of the exact binary value, as on TradingView (`1.5e-10` is `0.0000000001`,
/// `2.5e-10` is `0.0000000003`).
fn plain(x: f64) -> String {
    if x.abs() >= EXPONENT_FROM {
        return format!("{x:E}");
    }
    let shortest = x.to_string();
    let fraction = shortest
        .split_once('.')
        .map_or(0, |(_, digits)| digits.len());
    if fraction <= DEFAULT_MAX_DIGITS {
        return trimmed(shortest, 0);
    }
    trimmed(format!("{x:.DEFAULT_MAX_DIGITS$}"), DEFAULT_MAX_DIGITS)
}

/// An array as `[a, b, c]`, each item formatted as `str.tostring` would (`pattern` applies to
/// every item), the way TradingView prints one.
pub fn format_items(
    items: &[RuntimeValue],
    pattern: Option<&str>,
    mintick: f64,
) -> Result<String, Refused> {
    let mut text = Text::default();
    write_items(&mut text, items, pattern, mintick)?;
    Ok(text.finish())
}

fn write_items(
    text: &mut Text,
    items: &[RuntimeValue],
    pattern: Option<&str>,
    mintick: f64,
) -> Result<(), Refused> {
    text.push("[")?;
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            text.push(", ")?;
        }
        text.push(&format(item, pattern, mintick)?)?;
    }
    Ok(text.push("]")?)
}

/// A `matrix<T>` as `str.tostring` writes it: one [`format_items`] line per row.
pub fn format_rows<'a>(
    rows: impl Iterator<Item = &'a [RuntimeValue]>,
    pattern: Option<&str>,
    mintick: f64,
) -> Result<String, Refused> {
    let mut text = Text::default();
    for (index, row) in rows.enumerate() {
        if index > 0 {
            text.push("\n")?;
        }
        write_items(&mut text, row, pattern, mintick)?;
    }
    Ok(text.finish())
}

/// Gives `write` an array piece by piece as `str.format()` and `log.*()` write it, which is not how
/// `str.tostring` does, and stops where `write` refuses more: an array's text can be far longer than
/// a string may be.
pub fn write_message_items<E>(
    items: &[RuntimeValue],
    mut write: impl FnMut(&str) -> Result<(), E>,
) -> Result<(), E> {
    write("[")?;
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            write(", ")?;
        }
        write(&message_item(item))?;
    }
    write("]")
}

/// One array item as `str.format()`, `log.*()` and `array.join()` write it (TradingView, measured
/// 2026-12-02): a float keeps all its digits, as Java prints a double.
pub fn message_item(item: &RuntimeValue) -> String {
    match item {
        RuntimeValue::Float(x) if x.is_finite() => java_double(*x),
        RuntimeValue::Float(x) if x.is_infinite() => {
            let sign = if *x < 0.0 { "-" } else { "" };
            format!("{sign}Infinity")
        }
        other => text(other, 0.0),
    }
}

/// Java's `Double.toString`: at least one fraction digit from 1e-3 up to 1e7 (`2.0`), otherwise
/// an exponent (`1.0E7`, `9.999E-4`).
fn java_double(x: f64) -> String {
    if x == 0.0 {
        return "0.0".to_owned();
    }
    if (1e-3..1e7).contains(&x.abs()) {
        let text = x.to_string();
        return if text.contains('.') {
            text
        } else {
            text + ".0"
        };
    }
    let text = format!("{x:E}");
    match text.split_once('E') {
        Some((mantissa, exponent)) if !mantissa.contains('.') => {
            format!("{mantissa}.0E{exponent}")
        }
        _ => text,
    }
}

/// `format.volume`, measured on TradingView (2026-12-02): below 1000 a whole number (halves
/// round away from zero, `-0.49` is `0`); from there the value is divided by 1e3, 1e6, 1e9 or
/// 1e12 and written with up to three fraction digits and a `K`, `M`, `B` or `T`. The suffix is
/// chosen before rounding and never moves up, so `999999.9` is `1000K` and `1e15` is `1000T`.
fn volume(x: f64) -> String {
    let magnitude = x.abs();
    let (scale, suffix) = if magnitude >= 1e12 {
        (1e12, "T")
    } else if magnitude >= 1e9 {
        (1e9, "B")
    } else if magnitude >= 1e6 {
        (1e6, "M")
    } else if magnitude >= 1e3 {
        (1e3, "K")
    } else {
        return written(x, "#");
    };
    written(x / scale, "#.###") + suffix
}

#[cfg(test)]
mod tests {
    use super::*;
    use RuntimeValue::{Bool, Float, Int, Na};

    fn rows_text<'a>(
        rows: impl Iterator<Item = &'a [RuntimeValue]>,
        pattern: Option<&str>,
        mintick: f64,
    ) -> Result<String, Refused> {
        format_rows(rows, pattern, mintick)
    }

    fn message_items(items: &[RuntimeValue]) -> String {
        let mut text = Text::default();
        write_message_items(items, |part| text.push(part)).expect("a short array");
        text.finish()
    }

    fn items_text(items: &[RuntimeValue], pattern: Option<&str>, mintick: f64) -> String {
        format_items(items, pattern, mintick).expect("a pattern TradingView takes")
    }

    fn styled(value: &RuntimeValue, style: &str) -> String {
        message_number(
            value,
            &message_pattern(style).expect("a pattern TradingView takes"),
        )
    }

    fn on(value: &RuntimeValue, pattern: &str, mintick: f64) -> String {
        format(value, Some(pattern), mintick).expect("a pattern TradingView takes")
    }

    fn fmt(value: RuntimeValue, pattern: Option<&str>) -> String {
        format(&value, pattern, 0.01).expect("a pattern TradingView takes")
    }

    #[test]
    fn plain_values_print_naturally() {
        assert_eq!(fmt(RuntimeValue::String("hi".into()), None), "hi");
        assert_eq!(fmt(Bool(true), None), "true");
        assert_eq!(fmt(Bool(false), None), "false");
        assert_eq!(fmt(Int(42), None), "42");
        assert_eq!(fmt(Float(1.5), None), "1.5");
        assert_eq!(fmt(Float(2.0), None), "2", "trailing zeros are trimmed");
        assert_eq!(
            fmt(Float(0.123_456_789_12), None),
            "0.1234567891",
            "at most ten digits"
        );
        assert_eq!(fmt(Na, None), "NaN");
        assert_eq!(fmt(Float(f64::NAN), None), "NaN");
        assert_eq!(fmt(Float(f64::INFINITY), None), "NaN");
        assert_eq!(
            fmt(Float(-0.000_000_000_01), None),
            "0",
            "negative zero reads as 0"
        );
    }

    #[test]
    fn patterns_set_the_fraction_digits() {
        assert_eq!(fmt(Float(7.45678), Some("#.##")), "7.46");
        assert_eq!(fmt(Float(3.0), Some("#.##")), "3", "# digits are optional");
        assert_eq!(
            fmt(Float(3.0), Some("0.00")),
            "3.00",
            "0 digits are required"
        );
        assert_eq!(fmt(Float(3.5), Some("0.0#")), "3.5");
        assert_eq!(fmt(Float(7.45678), Some("0.0#")), "7.46");
        assert_eq!(fmt(Float(3.7), Some("#")), "4", "no fraction: rounded");
        assert_eq!(
            fmt(Int(5), Some("0.00")),
            "5.00",
            "a pattern formats ints too"
        );
    }

    /// Read off TradingView on 2026-12-03.
    #[test]
    fn what_is_not_a_number_has_a_text_per_format() {
        for (value, pattern, text) in [
            (Na, "percent", "NaN%"),
            (Float(f64::INFINITY), "percent", "NaN%"),
            (Na, "volume", "NaN"),
            (Float(f64::INFINITY), "volume", "NaNT"),
            (Float(f64::NEG_INFINITY), "volume", "NaNT"),
            (Na, "mintick", "NaN"),
            (Float(f64::INFINITY), "mintick", "Infinity"),
            (Float(f64::NEG_INFINITY), "mintick", "-Infinity"),
            (Float(f64::INFINITY), "#.#%", "NaN"),
            // A wrong pattern is only read for a number.
            (Na, "0#", "NaN"),
        ] {
            assert_eq!(
                fmt(value.clone(), Some(pattern)),
                text,
                "{value:?} {pattern}"
            );
        }
        assert_eq!(
            format(&Float(1.0), Some("0#"), 0.01),
            Err("Incorrect `format` used in `str.tostring()`: \"0#\".".to_owned())
        );
    }

    /// Read off TradingView on 2026-12-03: a spelled-out constant name is a pattern.
    #[test]
    fn a_spelled_out_constant_name_is_a_pattern() {
        for (pattern, text) in [
            ("format.percent", "format1235.percent"),
            ("format.volume", "format1235.volume"),
            ("format.mintick", "format1235.mintick"),
            ("format.price", "format1235.price"),
            ("format.inherit", "format1235.inherit"),
            ("price", "price1235"),
            ("inherit", "inherit1235"),
        ] {
            assert_eq!(fmt(Float(1234.5678), Some(pattern)), text, "{pattern}");
            assert_eq!(fmt(Na, Some(pattern)), "NaN", "{pattern}");
        }
    }

    #[test]
    fn named_formats() {
        assert_eq!(on(&Float(1.23456), "mintick", 0.01), "1.23");
        assert_eq!(on(&Float(1.0), "mintick", 0.0001), "1.0000");
        assert_eq!(
            on(&Float(1.2345), "mintick", 0.0),
            "1.23",
            "fallback to two"
        );
        assert_eq!(
            on(&Float(1234.5), "mintick", 1.0),
            "1235",
            "a tie rounds away from zero"
        );
        assert_eq!(fmt(Float(12.3456), Some("percent")), "12.35%");
        assert_eq!(fmt(Float(12.3), Some("volume")), "12");
        // Read off TradingView on 2026-12-03: `format.inherit` is a pattern there.
        assert_eq!(fmt(Float(12.3), Some("inherit")), "inherit12");
    }

    /// Every pair was read off TradingView's `str.tostring(x, format.volume)` on 2026-12-02.
    #[test]
    fn format_volume_scales_like_tradingview() {
        for (value, text) in [
            (0.0, "0"),
            (5.0, "5"),
            (0.5, "1"),
            (123.456_789, "123"),
            (999.0, "999"),
            (999.5, "1000"),
            (1000.0, "1K"),
            (1234.0, "1.234K"),
            (12_345.678, "12.346K"),
            (99_999.0, "99.999K"),
            (100_000.0, "100K"),
            (551_083.2, "551.083K"),
            (999_999.0, "999.999K"),
            (999_999.9, "1000K"),
            (1_000_000.0, "1M"),
            (1_234_567.0, "1.235M"),
            (98_765_432.1, "98.765M"),
            (999_999_999.9, "1000M"),
            (1.5e9, "1.5B"),
            (1.2e12, "1.2T"),
            (3.4e15, "3400T"),
            (1e18, "1000000T"),
            (-654_460.0, "-654.46K"),
            (-1234.0, "-1.234K"),
            (-0.5, "-1"),
            (-0.49, "0"),
            (-999.5, "-1000"),
            (12.5, "13"),
            (13.5, "14"),
            (1.0005e6, "1.001M"),
        ] {
            assert_eq!(fmt(Float(value), Some("volume")), text, "{value}");
        }
        assert_eq!(fmt(Int(1_234_567), Some("volume")), "1.235M");
        assert_eq!(fmt(Int(42), Some("volume")), "42");
        assert_eq!(fmt(Na, Some("volume")), "NaN");
    }

    /// Read off TradingView's `str.tostring(x, format.mintick)` on 2026-12-02, tick 0.01.
    #[test]
    fn mintick_ties_follow_the_quotient() {
        for (value, text) in [
            (1.005, "1.00"),
            (1.015, "1.01"),
            (1.065, "1.06"),
            (1.075, "1.08"),
            (2.675, "2.68"),
            (-1.005, "-1.00"),
            (0.125, "0.13"),
            (59_000.005, "59000.01"),
            (-0.001, "0.00"),
        ] {
            assert_eq!(fmt(Float(value), Some("mintick")), text, "{value}");
        }
        assert_eq!(on(&Float(1.13), "mintick", 0.25), "1.25");
        // Read off TradingView on 2026-12-02: ticks of 0.25 (ES1!) and 5 (BTC1!).
        for (value, tick, text) in [
            (0.1, 0.25, "0.00"),
            (0.4, 0.25, "0.50"),
            (3.0, 5.0, "3"),
            (3.2, 5.0, "5"),
            (2.4999, 5.0, "0"),
            (8.0, 5.0, "8"),
            (8.1, 5.0, "10"),
            (59_518.0, 5.0, "59518"),
            (59_518.3, 5.0, "59520"),
            (-3.2, 5.0, "-5"),
        ] {
            assert_eq!(
                on(&Float(value), "mintick", tick),
                text,
                "{value} on {tick}"
            );
        }
        let huge = fmt(Float(1e307), Some("mintick"));
        assert_eq!(huge.parse::<f64>(), Ok(1e307), "the quotient overflows");
        assert_eq!(fmt(Float(-2.675), Some("percent")), "-2.68%");
        assert_eq!(fmt(Float(1234.5678), Some("percent")), "1234.57%");
        assert_eq!(fmt(Float(12_000.5), Some("volume")), "12.001K");
        assert_eq!(fmt(Float(1234.5), Some("")), "1,234.5");
    }

    /// Read off TradingView's `str.format("{0}", x)` on 2026-12-02.
    #[test]
    fn message_numbers_are_grouped_with_three_digits() {
        for (value, text) in [
            (1234.5678, "1,234.568"),
            (123_456_789.123, "123,456,789.123"),
            (-1.0 / 3.0, "-0.333"),
            (1e-10, "0"),
            (1.0005, "1"),
            (0.0015, "0.002"),
            (2.0625, "2.062"),
            (999.9995, "1,000"),
            (1e16, "10,000,000,000,000,000"),
            (-0.0001, "-0"),
            (0.0, "0"),
            (f64::INFINITY, "\u{221e}"),
            (f64::NAN, "NaN"),
        ] {
            assert_eq!(message(&Float(value)), text, "{value}");
        }
        assert_eq!(message(&Int(-1000)), "-1,000");
        // The engine's ints are exact (TradingView's are doubles), so no digit is dropped.
        assert_eq!(
            message(&Int(9_007_199_254_740_993)),
            "9,007,199,254,740,993"
        );
        assert_eq!(
            fmt(Int(9_007_199_254_740_993), Some("#")),
            "9007199254740993"
        );
        assert_eq!(message(&Na), "NaN");
        assert_eq!(message(&Bool(true)), "true");
        assert_eq!(message(&RuntimeValue::String("x".into())), "x");
        assert_eq!(styled(&Float(5.5), "currency"), "$5.50");
        assert_eq!(styled(&Float(-5.5), "Currency "), "-$5.50");
        assert_eq!(styled(&Float(1235.5), "integer"), "1,236");
        assert_eq!(styled(&Float(1234.5678), "percent"), "123,457%");
    }

    #[test]
    fn a_mintick_has_the_decimals_it_prints_with() {
        for tick in [
            5.0, 1.0, 0.5, 0.25, 0.1, 0.01, 0.005, 0.00001, 1e-8, 0.03125, 1e-10,
        ] {
            let printed = tick.to_string();
            let places = printed
                .split_once('.')
                .map_or(0, |(_, digits)| digits.len());
            assert_eq!(decimals_of(tick), places, "{tick}");
        }
    }

    #[test]
    fn matrices_print_a_line_per_row() {
        let third = Float(1.0 / 3.0);
        let cells = [third.clone(), third.clone(), third.clone(), Na];
        assert_eq!(
            rows_text(cells.chunks(2), None, 0.01).as_deref(),
            Ok("[0.3333333333, 0.3333333333]\n[0.3333333333, NaN]")
        );
        let empty: [&[RuntimeValue]; 2] = [&[], &[]];
        let rows = |count| std::iter::repeat_n(&[] as &[RuntimeValue], count);
        assert_eq!(
            rows_text(empty.into_iter(), None, 0.01).as_deref(),
            Ok("[]\n[]")
        );
        assert_eq!(rows_text(rows(0), None, 0.01).as_deref(), Ok(""));
        // 13653 empty rows are 40958 characters, one more row is over the limit.
        assert!(rows_text(rows(13_653), None, 0.01).is_ok());
        let too_long = Err(Refused::TooLong(TooLong));
        assert_eq!(rows_text(rows(13_654), None, 0.01), too_long);
        assert_eq!(rows_text(rows(usize::MAX), None, 0.01), too_long);
    }

    #[test]
    fn huge_and_long_values_print_like_tradingview() {
        assert_eq!(fmt(Float(1.0 / 3.0), None), "0.3333333333");
        assert_eq!(fmt(Float(0.1 + 0.2), None), "0.3");
        assert_eq!(fmt(Float(1e-7), None), "0.0000001");
        assert_eq!(fmt(Float(1e21), None), "1E21");
        assert_eq!(fmt(Float(1.5e21), None), "1.5E21");
        assert_eq!(fmt(Float(1e8), None), "100000000");
    }

    #[test]
    fn arrays_print_in_brackets_item_by_item() {
        let items = |values: &[RuntimeValue]| items_text(values, None, 0.01);
        assert_eq!(
            items(&[Float(1.5), Float(2.0), Float(3.25)]),
            "[1.5, 2, 3.25]"
        );
        assert_eq!(items(&[Int(1), Int(2), Int(3)]), "[1, 2, 3]");
        assert_eq!(
            items(&[
                RuntimeValue::String("a".into()),
                RuntimeValue::String("b".into())
            ]),
            "[a, b]"
        );
        assert_eq!(items(&[Bool(true), Bool(false)]), "[true, false]");
        assert_eq!(items(&[]), "[]");
        assert_eq!(items(&[Float(1.5), Na, Float(3.0)]), "[1.5, NaN, 3]");
        assert_eq!(
            items_text(&[Float(1.234_567_89), Float(2.0)], Some("#.##"), 0.01),
            "[1.23, 2]"
        );
        assert_eq!(
            items_text(&[Float(1.0), Float(2.0)], Some("0.00"), 0.01),
            "[1.00, 2.00]"
        );
        assert_eq!(
            items_text(
                &[Float(1_234_567.0), Float(0.5), Float(999.5)],
                Some("volume"),
                0.01
            ),
            "[1.235M, 1, 1000]"
        );
        assert_eq!(
            items_text(&[Float(1.0), Float(2.0)], Some("percent"), 0.01),
            "[1.00%, 2.00%]"
        );
    }

    /// Read off TradingView on 2026-12-02: `str.tostring` of long numbers.
    #[test]
    fn long_numbers_keep_no_false_digits() {
        for (value, text) in [
            (1_234.567_891_234_567, "1234.5678912346"),
            (59_448.123_456_789, "59448.123456789"),
            (123_456_789.123_456_79, "123456789.12345679"),
            (12_345_678_901_234.568, "12345678901234.568"),
            (0.000_012_345_678_912_345, "0.0000123457"),
            (-1.0 / 3.0, "-0.3333333333"),
            (5e-11, "0.0000000001"),
            (-5e-11, "-0.0000000001"),
            (1.5e-10, "0.0000000001"),
            (2.5e-10, "0.0000000003"),
            (1e-11, "0"),
            (2.000_000_000_05, "2.0000000001"),
        ] {
            assert_eq!(fmt(Float(value), None), text, "{value}");
        }
    }

    /// Read off TradingView's `log.info("{0}", array.from(...))` on 2026-12-02.
    #[test]
    fn message_arrays_print_every_digit() {
        let floats = [
            2.0,
            1.5,
            1e10,
            1e-7,
            1e21,
            1e7,
            9_999_999.0,
            0.001,
            0.000_999_9,
            -12_345_678.9,
            0.1 + 0.2,
            123_456.789_012_345,
            -0.5,
            0.0,
        ]
        .map(Float);
        assert_eq!(
            message_items(&[Float(f64::INFINITY), Float(f64::NEG_INFINITY)]),
            "[Infinity, -Infinity]"
        );
        assert_eq!(
            message_items(&floats),
            "[2.0, 1.5, 1.0E10, 1.0E-7, 1.0E21, 1.0E7, 9999999.0, 0.001, 9.999E-4, \
             -1.23456789E7, 0.30000000000000004, 123456.789012345, -0.5, 0.0]"
        );
        assert_eq!(
            message_items(&[Int(1_234_567), Na, Bool(true)]),
            "[1234567, NaN, true]"
        );
        assert_eq!(message_items(&[]), "[]");
        // No item is written after a refusal.
        let mut pieces = 0;
        let refused = write_message_items(&vec![Int(1); 1_000], |_| {
            pieces += 1;
            if pieces == 4 { Err(TooLong) } else { Ok(()) }
        });
        assert_eq!((refused, pieces), (Err(TooLong), 4));
    }
}
