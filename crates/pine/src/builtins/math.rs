//! `math.*`, ported from `Builtins/PineMath.swift`. Pure: the only session input is `mintick`,
//! for `math.round_to_mintick`.

use crate::runtime::value::RuntimeValue;

fn unary(name: &str) -> Option<fn(f64) -> f64> {
    Some(match name {
        "math.sqrt" => f64::sqrt,
        "math.log" => f64::ln,
        "math.exp" => f64::exp,
        "math.log10" => f64::log10,
        "math.sin" => f64::sin,
        "math.cos" => f64::cos,
        "math.tan" => f64::tan,
        "math.asin" => f64::asin,
        "math.acos" => f64::acos,
        "math.atan" => f64::atan,
        "math.todegrees" => |x| x * 180.0 / std::f64::consts::PI,
        "math.toradians" => |x| x * std::f64::consts::PI / 180.0,
        _ => return None,
    })
}

/// Every `math.*` function this module computes (`math.sum` is a windowed `ta` function).
pub const SUPPORTED: [&str; 24] = [
    "math.sqrt",
    "math.log",
    "math.exp",
    "math.log10",
    "math.sin",
    "math.cos",
    "math.tan",
    "math.asin",
    "math.acos",
    "math.atan",
    "math.todegrees",
    "math.toradians",
    "math.max",
    "math.min",
    "math.abs",
    "math.round",
    "math.floor",
    "math.ceil",
    "math.sign",
    "math.avg",
    "math.round_to_mintick",
    "math.pow",
    "math.random",
    "math.sum",
];

pub fn call(name: &str, values: &[RuntimeValue], mintick: f64) -> RuntimeValue {
    let na = RuntimeValue::Na;
    let first = values.first().unwrap_or(&na);
    if let Some(function) = unary(name) {
        return first
            .raw_number()
            .map_or(RuntimeValue::Na, |x| RuntimeValue::ieee(function(x)));
    }
    match name {
        "math.max" | "math.min" => extremum(name == "math.max", values),
        "math.abs" => {
            if let RuntimeValue::Int(x) = first {
                return RuntimeValue::Int(if *x == i64::MIN { i64::MAX } else { x.abs() });
            }
            first
                .raw_number()
                .map_or(RuntimeValue::Na, |x| RuntimeValue::Float(x.abs()))
        }
        "math.round" => round(values),
        // An infinity stays one (TradingView, probe V7 U5a/U5b); `math.round` of one is na.
        "math.floor" | "math.ceil" => match first.raw_number() {
            Some(x) if x.is_finite() => RuntimeValue::integral(if name == "math.floor" {
                x.floor()
            } else {
                x.ceil()
            }),
            Some(x) => RuntimeValue::Float(x),
            None => RuntimeValue::Na,
        },
        "math.sign" => first.raw_number().map_or(RuntimeValue::Na, |x| {
            RuntimeValue::Float(if x > 0.0 {
                1.0
            } else if x < 0.0 {
                -1.0
            } else {
                0.0
            })
        }),
        "math.avg" => all_numbers(values).map_or(RuntimeValue::Na, |numbers| {
            RuntimeValue::ieee(numbers.iter().sum::<f64>() / numbers.len() as f64)
        }),
        "math.round_to_mintick" => match first.number() {
            Some(x) if x.is_finite() && mintick > 0.0 => {
                RuntimeValue::Float(round_to_tick(x, mintick))
            }
            _ => RuntimeValue::Na,
        },
        "math.pow" => match (
            first.raw_number(),
            values.get(1).and_then(RuntimeValue::raw_number),
        ) {
            (Some(x), Some(y)) => RuntimeValue::ieee(x.powf(y)),
            _ => RuntimeValue::Na,
        },
        _ => RuntimeValue::Na,
    }
}

/// How far short of half a tick a value may be and still round up, in ticks: the tolerance of
/// Pine's float comparisons.
const TICK_TIE: f64 = 1e-10;

/// `math.round_to_mintick` of a finite value on a positive tick, halves away from zero, as
/// TradingView finds it (2400 random values on six ticks from 1e-8 to 5, 2026-12-03, to the last
/// bit). Below a tick of 1 the whole part is kept and only the fraction is counted in ticks, going
/// up from a half that is short by less than [`TICK_TIE`]: with a 0.01 tick `1.005` is `1.01`,
/// though the float is below it, and `59000.005`, further below, is `59000`. The count is then
/// divided by `1 / mintick`, so `4.685` is `4 + 69 / 100`, which is `4.6899999999999995`.
fn round_to_tick(x: f64, mintick: f64) -> f64 {
    let magnitude = x.abs();
    let rounded = if mintick < 1.0 {
        let whole = magnitude.floor();
        let ticks = (magnitude - whole) / mintick;
        let below = ticks.floor();
        let count = if 0.5 - (ticks - below) < TICK_TIE {
            below + 1.0
        } else {
            below
        };
        whole + count / mintick.recip()
    } else {
        (magnitude / mintick).round() * mintick
    };
    // Zero has no sign.
    if rounded == 0.0 {
        0.0
    } else {
        rounded.copysign(x)
    }
}

/// Every value as a number (an infinity included), or None when there are none or any is not
/// numeric.
fn all_numbers(values: &[RuntimeValue]) -> Option<Vec<f64>> {
    let numbers: Vec<f64> = values.iter().filter_map(RuntimeValue::raw_number).collect();
    (!numbers.is_empty() && numbers.len() == values.len()).then_some(numbers)
}

/// `math.max` / `math.min`. They read the IEEE value: `1 / math.max(close / 0, 5)` is 0 on
/// TradingView, so the maximum stays +infinity (probe P11 S3). So do the other `math.*` functions
/// but `math.round` and `math.round_to_mintick`, which give na for an infinity.
fn extremum(is_max: bool, values: &[RuntimeValue]) -> RuntimeValue {
    let numbers: Vec<f64> = values.iter().filter_map(RuntimeValue::raw_number).collect();
    if numbers.is_empty() || numbers.len() != values.len() || numbers.iter().any(|n| n.is_nan()) {
        return RuntimeValue::Na;
    }
    if values.iter().all(RuntimeValue::is_int) {
        let ints = values.iter().filter_map(|value| match value {
            RuntimeValue::Int(x) => Some(*x),
            _ => None,
        });
        let picked = if is_max { ints.max() } else { ints.min() };
        return picked.map_or(RuntimeValue::Na, RuntimeValue::Int);
    }
    let picked = numbers
        .into_iter()
        .reduce(|a, b| if is_max { a.max(b) } else { a.min(b) });
    picked.map_or(RuntimeValue::Na, RuntimeValue::Float)
}

fn round(values: &[RuntimeValue]) -> RuntimeValue {
    let Some(x) = values
        .first()
        .and_then(RuntimeValue::number)
        .filter(|x| x.is_finite())
    else {
        return RuntimeValue::Na;
    };
    if let Some(precision) = values.get(1).and_then(RuntimeValue::number) {
        let scale = 10_f64.powf(precision.round());
        return RuntimeValue::Float((x * scale).round() / scale);
    }
    RuntimeValue::integral(x.round())
}

#[cfg(test)]
mod tests {
    use super::*;
    use RuntimeValue::{Float, Int, Na};

    fn call(name: &str, values: &[RuntimeValue]) -> RuntimeValue {
        super::call(name, values, 0.01)
    }

    #[test]
    fn unary_functions_pass_na_through() {
        assert_eq!(call("math.sqrt", &[Float(9.0)]), Float(3.0));
        assert_eq!(
            call("math.sqrt", &[Int(16)]),
            Float(4.0),
            "ints become floats"
        );
        assert_eq!(call("math.sqrt", &[Na]), Na);
        assert_eq!(call("math.sqrt", &[]), Na);
        assert_eq!(call("math.log10", &[Float(1000.0)]), Float(3.0));
        assert_eq!(call("math.exp", &[Float(0.0)]), Float(1.0));
        assert_eq!(call("math.log", &[Float(1.0)]), Float(0.0));
        assert_eq!(
            call("math.todegrees", &[Float(std::f64::consts::PI)]),
            Float(180.0)
        );
        assert_eq!(
            call("math.toradians", &[Float(180.0)]),
            Float(std::f64::consts::PI)
        );
        assert_eq!(call("math.sin", &[Float(0.0)]), Float(0.0));
    }

    #[test]
    fn a_function_with_no_value_is_na() {
        // NaN is na (TradingView, P02: `na(math.sqrt(-1))` is true).
        assert_eq!(call("math.sqrt", &[Float(-1.0)]), Na);
        assert_eq!(call("math.log", &[Float(-1.0)]), Na);
        assert_eq!(call("math.asin", &[Float(2.0)]), Na);
        assert_eq!(call("math.acos", &[Float(-2.0)]), Na);
        assert_eq!(call("math.pow", &[Float(-8.0), Float(0.5)]), Na);
        // `math.log(0)` stays minus infinity.
        assert_eq!(call("math.log", &[Float(0.0)]), Float(f64::NEG_INFINITY));
        assert_eq!(call("math.exp", &[Float(1000.0)]), Float(f64::INFINITY));
        assert_eq!(
            call("math.pow", &[Float(0.0), Float(-1.0)]),
            Float(f64::INFINITY)
        );
    }

    #[test]
    fn an_infinity_stays_one_through_the_math_functions_but_round() {
        // TradingView, probe V7 U5a-U5c and U8 (BTCUSDT 4h, 2026-11-21): each of these is an infinity
        // (> 1e300), `math.sign` is 1 and -1, and `math.exp(-inf)` is 0.
        let infinity = Float(f64::INFINITY);
        let negative = Float(f64::NEG_INFINITY);
        for name in [
            "math.sqrt",
            "math.exp",
            "math.abs",
            "math.floor",
            "math.ceil",
            "math.log",
            "math.log10",
        ] {
            assert_eq!(
                call(name, std::slice::from_ref(&infinity)),
                infinity,
                "{name}"
            );
        }
        assert_eq!(
            call("math.sign", std::slice::from_ref(&infinity)),
            Float(1.0)
        );
        assert_eq!(
            call("math.sign", std::slice::from_ref(&negative)),
            Float(-1.0)
        );
        assert_eq!(call("math.abs", std::slice::from_ref(&negative)), infinity);
        assert_eq!(
            call("math.exp", std::slice::from_ref(&negative)),
            Float(0.0)
        );
        assert_eq!(call("math.avg", &[infinity.clone(), Float(1.0)]), infinity);
        assert_eq!(call("math.pow", &[infinity.clone(), Float(2.0)]), infinity);
        assert_eq!(call("math.pow", &[Float(2.0), infinity.clone()]), infinity);
        assert_eq!(
            call("math.pow", &[infinity.clone(), Float(0.0)]),
            Float(1.0)
        );
        // No value: NaN is na.
        assert_eq!(call("math.sin", std::slice::from_ref(&infinity)), Na);
        assert_eq!(call("math.avg", &[infinity.clone(), negative]), Na);
        // `math.round` of an infinity is not one (`math.round(x) > 1e300` is false on TradingView).
        assert_eq!(call("math.round", std::slice::from_ref(&infinity)), Na);
        assert_eq!(call("math.round_to_mintick", &[infinity]), Na);
    }

    #[test]
    fn max_and_min_keep_an_infinity() {
        // `1 / math.max(close / 0, 5)` is 0 on TradingView: the maximum stays +infinity (P11 S3).
        let infinity = Float(f64::INFINITY);
        assert_eq!(call("math.max", &[infinity.clone(), Float(5.0)]), infinity);
        assert_eq!(call("math.max", &[Float(5.0), infinity.clone()]), infinity);
        assert_eq!(call("math.max", &[infinity.clone(), Int(5)]), infinity);
        let negative = Float(f64::NEG_INFINITY);
        assert_eq!(call("math.min", &[negative.clone(), Float(5.0)]), negative);
        // The other end is the other operand, as with any pair of numbers (unmeasured).
        assert_eq!(
            call("math.min", &[infinity.clone(), Float(5.0)]),
            Float(5.0)
        );
        assert_eq!(call("math.max", &[negative, Float(5.0)]), Float(5.0));
        assert_eq!(call("math.max", &[infinity, Na]), Na, "any na makes na");
    }

    #[test]
    fn max_and_min_keep_ints_when_every_argument_is_an_int() {
        assert_eq!(call("math.max", &[Int(3), Int(9), Int(5)]), Int(9));
        assert_eq!(call("math.min", &[Int(3), Int(9)]), Int(3));
        assert_eq!(call("math.max", &[Int(3), Float(3.5)]), Float(3.5));
        assert_eq!(call("math.min", &[Float(2.5), Int(1)]), Float(1.0));
        assert_eq!(call("math.max", &[Int(3), Na]), Na, "any na makes na");
        assert_eq!(call("math.max", &[]), Na);
    }

    #[test]
    fn abs_sign_floor_and_ceil() {
        assert_eq!(call("math.abs", &[Int(-4)]), Int(4));
        assert_eq!(
            call("math.abs", &[Int(i64::MIN)]),
            Int(i64::MAX),
            "no overflow"
        );
        assert_eq!(call("math.abs", &[Float(-2.5)]), Float(2.5));
        assert_eq!(call("math.sign", &[Float(-3.0)]), Float(-1.0));
        assert_eq!(call("math.sign", &[Float(0.0)]), Float(0.0));
        assert_eq!(call("math.sign", &[Int(8)]), Float(1.0));
        assert_eq!(call("math.floor", &[Float(2.7)]), Int(2));
        assert_eq!(call("math.floor", &[Float(-2.1)]), Int(-3));
        assert_eq!(call("math.ceil", &[Float(2.1)]), Int(3));
        assert_eq!(
            call("math.ceil", &[Float(f64::INFINITY)]),
            Float(f64::INFINITY)
        );
        assert_eq!(call("math.floor", &[Na]), Na);
    }

    #[test]
    fn round_with_and_without_precision() {
        assert_eq!(
            call("math.round", &[Float(2.5)]),
            Int(3),
            "halves round away from zero"
        );
        assert_eq!(call("math.round", &[Float(-2.5)]), Int(-3));
        assert_eq!(call("math.round", &[Float(2.4)]), Int(2));
        assert_eq!(call("math.round", &[Float(7.45678), Int(2)]), Float(7.46));
        assert_eq!(call("math.round", &[Float(1234.5), Int(-2)]), Float(1200.0));
        assert_eq!(call("math.round", &[Float(f64::NAN)]), Na);
    }

    #[test]
    fn average_power_and_mintick_rounding() {
        assert_eq!(call("math.avg", &[Int(1), Int(2), Float(6.0)]), Float(3.0));
        assert_eq!(call("math.avg", &[Int(1), Na]), Na);
        assert_eq!(call("math.pow", &[Int(2), Int(10)]), Float(1024.0));
        assert_eq!(call("math.pow", &[Int(2)]), Na);
        assert_eq!(
            super::call("math.round_to_mintick", &[Float(1.2345)], 0.01),
            Float(1.23)
        );
        assert_eq!(
            super::call("math.round_to_mintick", &[Float(1.2345)], 0.0),
            Na,
            "unusable mintick"
        );
        assert_eq!(
            super::call("math.round_to_mintick", &[Float(10.0)], 0.25),
            Float(10.0)
        );
        assert_eq!(call("math.nope", &[Int(1)]), Na);
        // `math.random` draws on the run's state (`builtins::random`, through `Session::math_call`)
        // and `math.sum` keeps a window, so neither is this function's.
        for name in SUPPORTED
            .iter()
            .filter(|n| **n != "math.random" && **n != "math.sum")
        {
            assert_ne!(
                super::call(name, &[Float(0.5), Float(2.0)], 0.01),
                Na,
                "{name} computes"
            );
        }
    }

    /// Results that differ from a tick multiple or the nearest float in the last bit, and halves
    /// exactly 1e-10 of a tick short, from the random run on 2026-12-03.
    #[test]
    fn round_to_mintick_matches_tradingview_to_the_last_bit() {
        for (tick, value, expected) in [
            (0.01, 4.685, 4.689_999_999_999_999_5),
            (0.01, -28_994.675, -28_994.68),
            (0.00001, 0.903_135, 0.903_140_000_000_000_2),
            (0.00001, 0.110_215_000_000_000_01, 0.110_220_000_000_000_01),
            (0.00001, 0.018_604_999_999_999, 0.018_600_000_000_000_002),
            (1e-8, -1.140_500_000_001e-5, -1.141e-5),
            (1e-8, 1.860_499_999_999_9e-5, 1.86e-5),
        ] {
            assert_eq!(
                super::call("math.round_to_mintick", &[Float(value)], tick),
                Float(expected),
                "{value} on {tick}"
            );
        }
    }

    /// Each value was read off TradingView's `math.round_to_mintick` with series input.
    #[test]
    fn round_to_mintick_matches_tradingview() {
        for (tick, cases) in [
            (
                0.01,
                &[
                    (1.005, 1.01),
                    (-1.005, -1.01),
                    (1.015, 1.02),
                    (1.075, 1.08),
                    (-2.675, -2.68),
                    (1.004_999_999_999_1, 1.01),
                    (1.004_999_999_998_9, 1.0),
                    (100.005, 100.01),
                    (100_000.015, 100_000.02),
                    (59_000.005, 59_000.0),
                    (32_768.005, 32_768.0),
                    (-1_234_567.891, -1_234_567.89),
                    (-0.005, -0.01),
                    (0.004_999_999_998, 0.0),
                    (1e307, 1e307),
                ][..],
            ),
            (
                0.25,
                &[
                    (0.124_999_999_99, 0.25),
                    (7_408.124_999_999_9, 7408.0),
                    (-7408.125, -7408.25),
                    (1.874_999_999_999, 2.0),
                ][..],
            ),
            (
                5.0,
                &[
                    (2.5, 5.0),
                    (-2.5, -5.0),
                    (3.0, 5.0),
                    (7.499_999_999_99, 5.0),
                    (59_512.5, 59_515.0),
                    (0.499_999_999_999_9, 0.0),
                ][..],
            ),
            (
                0.00001,
                &[
                    (1.123_455, 1.123_460_000_000_000_1),
                    (1_000.000_005, 1000.0),
                    (0.000_004_999_999_999_9, 0.00001),
                ][..],
            ),
        ] {
            for &(value, expected) in cases {
                assert_eq!(
                    super::call("math.round_to_mintick", &[Float(value)], tick),
                    Float(expected),
                    "{value} on {tick}"
                );
            }
        }
    }
}
