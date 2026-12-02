//! `str.tostring` formatting, ported from `Builtins/PineFormat.swift`. Patterns support `#`/`0`
//! fraction digits (`"#.##"`, `"0.00"`) and `format.mintick` / `format.percent`.

use crate::pine::runtime::value::RuntimeValue;

/// Fraction digits used for `format.mintick` when the mintick is unusable.
const FALLBACK_DECIMALS: usize = 2;
/// TradingView prints at most ten fraction digits (`1/3` is `0.3333333333`).
const DEFAULT_MAX_DIGITS: usize = 10;
/// From here on TradingView switches to an exponent, as JavaScript does (`1E21`).
const EXPONENT_FROM: f64 = 1e21;

struct DigitStyle {
    min_digits: usize,
    max_digits: usize,
    suffix: &'static str,
}

pub fn format(value: &RuntimeValue, pattern: Option<&str>, mintick: f64) -> String {
    match value {
        RuntimeValue::String(text) => return text.clone(),
        RuntimeValue::Bool(flag) => return flag.to_string(),
        RuntimeValue::Int(integer) if pattern.is_none() => return integer.to_string(),
        RuntimeValue::Int(_) | RuntimeValue::Float(_) => {}
        _ => return "NaN".to_owned(),
    }
    let Some(x) = value.number().filter(|x| x.is_finite()) else {
        return "NaN".to_owned();
    };
    match pattern {
        None | Some("format.inherit") => plain(x),
        Some("format.volume") => volume(x),
        Some(pattern) => {
            let style = digit_style(pattern, mintick);
            let text = format!("{x:.*}", style.max_digits);
            trimmed(text, style.max_digits - style.min_digits) + style.suffix
        }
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
pub fn format_items(items: &[RuntimeValue], pattern: Option<&str>, mintick: f64) -> String {
    let parts: Vec<String> = items
        .iter()
        .map(|item| format(item, pattern, mintick))
        .collect();
    format!("[{}]", parts.join(", "))
}

/// An array as `str.format()` and `log.*()` write it, which is not how `str.tostring` does.
pub fn message_items(items: &[RuntimeValue]) -> String {
    let parts: Vec<String> = items.iter().map(message_item).collect();
    format!("[{}]", parts.join(", "))
}

/// One array item as `str.format()`, `log.*()` and `array.join()` write it (TradingView, measured
/// 2026-12-02): a float keeps all its digits, as Java prints a double.
pub fn message_item(item: &RuntimeValue) -> String {
    match item {
        RuntimeValue::Float(x) if x.is_finite() => java_double(*x),
        other => format(other, None, 0.0),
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
        let whole = x.round();
        return if whole == 0.0 {
            "0".to_owned()
        } else {
            format!("{whole:.0}")
        };
    };
    let scaled = (x / scale * 1000.0).round() / 1000.0;
    let mut text = format!("{scaled:.3}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text + suffix
}

fn digit_style(pattern: &str, mintick: f64) -> DigitStyle {
    let fixed = |digits: usize| DigitStyle {
        min_digits: digits,
        max_digits: digits,
        suffix: "",
    };
    match pattern {
        "format.mintick" => {
            if mintick > 0.0 && mintick.is_finite() {
                fixed((-mintick.log10()).ceil().max(0.0) as usize)
            } else {
                fixed(FALLBACK_DECIMALS)
            }
        }
        "format.percent" => DigitStyle {
            min_digits: 2,
            max_digits: 2,
            suffix: "%",
        },
        pattern => {
            let Some(dot) = pattern.find('.') else {
                return fixed(0);
            };
            let fraction = &pattern[dot + 1..];
            DigitStyle {
                min_digits: fraction.chars().filter(|c| *c == '0').count(),
                max_digits: fraction.chars().filter(|c| matches!(c, '0' | '#')).count(),
                suffix: "",
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use RuntimeValue::{Bool, Float, Int, Na};

    fn fmt(value: RuntimeValue, pattern: Option<&str>) -> String {
        format(&value, pattern, 0.01)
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

    #[test]
    fn named_formats() {
        assert_eq!(
            format(&Float(1.23456), Some("format.mintick"), 0.01),
            "1.23"
        );
        assert_eq!(
            format(&Float(1.0), Some("format.mintick"), 0.0001),
            "1.0000"
        );
        assert_eq!(
            format(&Float(1.2345), Some("format.mintick"), 0.0),
            "1.23",
            "fallback to two"
        );
        assert_eq!(
            format(&Float(1234.5), Some("format.mintick"), 1.0),
            "1234",
            "an exact tie rounds to even, as printf does"
        );
        assert_eq!(fmt(Float(12.3456), Some("format.percent")), "12.35%");
        assert_eq!(fmt(Float(12.3), Some("format.volume")), "12");
        assert_eq!(fmt(Float(12.3), Some("format.inherit")), "12.3");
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
            assert_eq!(fmt(Float(value), Some("format.volume")), text, "{value}");
        }
        assert_eq!(fmt(Int(1_234_567), Some("format.volume")), "1.235M");
        assert_eq!(fmt(Int(42), Some("format.volume")), "42");
        assert_eq!(fmt(Na, Some("format.volume")), "NaN");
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
        let items = |values: &[RuntimeValue]| format_items(values, None, 0.01);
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
            format_items(&[Float(1.234_567_89), Float(2.0)], Some("#.##"), 0.01),
            "[1.23, 2]"
        );
        assert_eq!(
            format_items(&[Float(1.0), Float(2.0)], Some("0.00"), 0.01),
            "[1.00, 2.00]"
        );
        assert_eq!(
            format_items(
                &[Float(1_234_567.0), Float(0.5), Float(999.5)],
                Some("format.volume"),
                0.01
            ),
            "[1.235M, 1, 1000]"
        );
        assert_eq!(
            format_items(&[Float(1.0), Float(2.0)], Some("format.percent"), 0.01),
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
            message_items(&floats),
            "[2.0, 1.5, 1.0E10, 1.0E-7, 1.0E21, 1.0E7, 9999999.0, 0.001, 9.999E-4, \
             -1.23456789E7, 0.30000000000000004, 123456.789012345, -0.5, 0.0]"
        );
        assert_eq!(
            message_items(&[Int(1_234_567), Na, Bool(true)]),
            "[1234567, NaN, true]"
        );
        assert_eq!(message_items(&[]), "[]");
    }
}
