//! The most elements an array, a matrix and a map may hold (`runtime::size_limits`): at the limit a
//! script runs, one past it stops. The numbers and the words are TradingView's documentation's;
//! what it does at the limit was not measured.

use std::collections::HashMap;

use crate::builtins::array::{self, Bound};
use crate::fixtures::{MINUTE_MS, WalkData, bars, compile, limits, symbol};
use crate::runtime::session::{RunError, Session};
use crate::runtime::state::RuntimeState;
use crate::runtime::value::{RefKind, RuntimeValue};
use crate::syntax::token::{Diagnostic, SourceRange};

const ARRAY: &str = "Array is too large. Maximum size is 100000.";
const MATRIX: &str = "Matrix is too large. Maximum size of the matrix is 100,000 elements.";
const MAP: &str = "Map is too large. Maximum size is 50,000 key-value pairs.";

/// The int `body` leaves in `out` on the second of two bars of `bar_ms`, or what stopped it.
fn run(body: &str, bar_ms: i64) -> Result<i64, Diagnostic> {
    run_declared("indicator(\"T\")", body, bar_ms)
}

fn run_declared(declaration: &str, body: &str, bar_ms: i64) -> Result<i64, Diagnostic> {
    let bars = bars(2, bar_ms);
    let provider = WalkData {
        start_ms: bars[0].open_time,
        end_ms: bars[1].close_time,
    };
    let mut session = Session::new(
        compile(&format!("//@version=6\n{declaration}\n{body}\n")),
        HashMap::new(),
        limits(),
        Some(0.01),
        symbol(),
        Some(Box::new(provider)),
        None,
    );
    match session.evaluate(&bars) {
        Ok(_) => {}
        Err(RunError::Script(diagnostic)) => return Err(diagnostic),
        Err(other) => panic!("{body}: {other:?}"),
    }
    match session.working.variables.get("out") {
        Some(RuntimeValue::Int(value)) => Ok(*value),
        other => panic!("{body}: out is {other:?}"),
    }
}

fn out(body: &str) -> i64 {
    run(body, MINUTE_MS).unwrap_or_else(|error| panic!("{body}: {error:?}"))
}

fn stop(body: &str) -> (String, String) {
    match run(body, MINUTE_MS) {
        Ok(size) => panic!("{body}: ran, out is {size}"),
        Err(error) => (error.code, error.message),
    }
}

fn too_large(message: &str) -> (String, String) {
    ("PINE4048".to_owned(), message.to_owned())
}

/// A string a script makes is too short to split into that many pieces (`runtime::string_limit`);
/// only one written out in its source is long enough.
#[test]
fn splitting_a_long_literal_is_bounded() {
    let split = |pieces: usize| {
        let literal = "a,".repeat(pieces - 1);
        format!("out = str.split(\"{literal}\", \",\").size()")
    };
    assert_eq!(run(&split(100_000), MINUTE_MS).ok(), Some(100_000));
    let error = run(&split(100_001), MINUTE_MS).expect_err("one piece too many");
    assert_eq!(
        (error.code.as_str(), error.message.as_str()),
        ("PINE4048", ARRAY)
    );
}

/// Every builtin that makes a collection of a size of its own or makes one grow. `{n}` is a number
/// of elements, rows, columns or pairs that ends exactly at the limit, and one more passes it.
#[test]
fn a_collection_may_reach_its_limit_and_not_pass_it() {
    let cases = [
        (ARRAY, 100_000, "out = array.new_float({n}, 1.0).size()"),
        (ARRAY, 100_000, "out = array.new<string>({n}).size()"),
        (
            ARRAY,
            100_000,
            "a = array.new<int>({n} - 1)\na.push(1)\nout = a.size()",
        ),
        (
            ARRAY,
            100_000,
            "a = array.new<int>({n} - 1)\na.unshift(1)\nout = a.size()",
        ),
        (
            ARRAY,
            100_000,
            "a = array.new<int>({n} - 1)\na.insert(7, 1)\nout = a.size()",
        ),
        (
            ARRAY,
            100_000,
            "a = array.new<int>({n} - 2)\na.concat(array.from(1, 2))\nout = a.size()",
        ),
        // The slice stays small: it is the array under it that grows.
        (
            ARRAY,
            100_000,
            "a = array.new<int>({n} - 1)\na.slice(0, 2).push(1)\nout = a.size()",
        ),
        (
            MATRIX,
            100_000,
            "out = matrix.new<int>({n}, 1).elements_count()",
        ),
        (
            MATRIX,
            100_000,
            "out = matrix.new<int>(1, {n}).elements_count()",
        ),
        (
            MATRIX,
            1_000,
            "m = matrix.new<int>({n} - 1, 100)\nm.add_row(0, array.new<int>(100, 1))\nout = m.rows()",
        ),
        (
            MATRIX,
            1_000,
            "m = matrix.new<int>(100, {n} - 1)\nm.add_col(0, array.new<int>(100, 1))\nout = m.columns()",
        ),
        (
            MATRIX,
            1_000,
            "m = matrix.new<int>({n} - 1, 100)\nm.concat(matrix.new<int>(1, 100))\nout = m.rows()",
        ),
        (
            MATRIX,
            1_000,
            "out = matrix.new<int>(100, 1, 2).kron(matrix.new<int>(1, {n}, 3)).columns()",
        ),
        (
            MATRIX,
            1_000,
            "out = matrix.new<int>(100, 1, 2).mult(matrix.new<int>(1, {n}, 3)).columns()",
        ),
        // Without a cell, but no longer than a matrix with one could be.
        (MATRIX, 100_000, "out = matrix.new<int>({n}, 0).rows()"),
        (
            MATRIX,
            100_000,
            "m = matrix.new<int>(0, 0)\nm.reshape(0, {n})\nout = m.columns()",
        ),
        (
            MAP,
            50_000,
            "m = map.new<int, int>()\nfor i = 1 to {n}\n    m.put(i, i)\nout = m.size()",
        ),
        (
            MAP,
            50_000,
            "m = map.new<int, int>()\nother = map.new<int, int>()\nfor i = 1 to {n} - 1\n    m.put(i, i)\nother.put(0, 1)\nother.put(1, 1)\nm.put_all(other)\nout = m.size()",
        ),
    ];
    for (message, limit, body) in cases {
        let with = |n: i64| body.replace("{n}", &n.to_string());
        assert_eq!(out(&with(limit)), limit, "{body}");
        assert_eq!(stop(&with(limit + 1)), too_large(message), "{body}");
    }
}

/// `array.from` with as many arguments as no script text holds.
#[test]
fn array_from_is_bounded_too() {
    let from = |count: usize| {
        let mut state = RuntimeState::default();
        let given = vec![RuntimeValue::Int(1); count];
        let bound = Bound::default();
        array::call(
            "array.from",
            &bound,
            &given,
            &mut state,
            0.01,
            SourceRange::ZERO,
        )
    };
    assert!(matches!(
        from(100_000),
        Ok(RuntimeValue::Ref(RefKind::Array, _))
    ));
    assert_eq!(from(100_001).unwrap_err().message, ARRAY);
}

/// Two days hold more seconds than an array elements, one day fewer.
#[test]
fn the_intrabars_of_one_bar_are_bounded_too() {
    const DAY_MS: i64 = 86_400_000;
    let body = "out = request.security_lower_tf(syminfo.tickerid, \"1S\", 1).size()";
    assert_eq!(run(body, DAY_MS).expect("a day"), 86_400);
    let error = run(body, 2 * DAY_MS).unwrap_err();
    assert_eq!((error.code, error.message), too_large(ARRAY));
}

/// `label.all` and its siblings hold every drawing the script has alive, as many as it declared.
#[test]
fn the_lists_of_drawings_are_bounded_too() {
    let declaration = "indicator(\"T\", max_labels_count = 200000)";
    let labels = |count: i64| {
        let body = format!(
            "if barstate.isfirst\n    for i = 1 to {count}\n        label.new(0, 0)\nout = label.all.size()"
        );
        run_declared(declaration, &body, MINUTE_MS)
    };
    assert_eq!(labels(100_000).expect("as many as fit"), 100_000);
    let error = labels(100_001).unwrap_err();
    assert_eq!((error.code, error.message), too_large(ARRAY));
}

/// What a full collection is still good for: everything that adds nothing.
#[test]
fn a_full_collection_can_be_read_copied_and_changed() {
    let full = "a = array.new<int>(100000, 1)\n";
    for (body, size) in [
        ("a.set(99999, 2)\nout = a.copy().size()", 100_000),
        ("a.concat(array.new<int>())\nout = a.size()", 100_000),
        ("a.pop()\na.push(3)\nout = a.size()", 100_000),
        ("out = a.sort_indices().size() + a.abs().size()", 200_000),
        ("out = a.slice(0, 100000).size()", 100_000),
        (
            "m = matrix.new<int>(0, 0)\nm.add_col(0, a)\nm.reshape(1, 100000)\nout = m.transpose().copy().submatrix().col(0).size() + m.row(0).size()",
            200_000,
        ),
    ] {
        assert_eq!(out(&format!("{full}{body}")), size, "{body}");
    }
    let full = "m = map.new<int, int>()\nfor i = 1 to 50000\n    m.put(i, i)\n";
    for (body, value) in [
        ("m.put(50000, 7)\nout = m.get(50000) + m.size()", 50_007),
        (
            "m.put_all(m.copy())\nout = m.keys().size() + m.values().size()",
            100_000,
        ),
        ("m.remove(1)\nm.put(0, 1)\nout = m.size()", 50_000),
    ] {
        assert_eq!(out(&format!("{full}{body}")), value, "{body}");
    }
}

/// Refused by the size asked for, before any of it is allocated or multiplied.
#[test]
fn an_absurd_size_is_refused_at_once() {
    for (message, body) in [
        (ARRAY, "out = array.new_float(10000000000).size()"),
        (ARRAY, "out = array.new<int>(9223372036854775807).size()"),
        (
            MATRIX,
            "out = matrix.new<int>(10000000000, 10000000000).rows()",
        ),
        // 2^62 × 4 is 0 in 64 bits.
        (
            MATRIX,
            "out = matrix.new<int>(4611686018427387904, 4).rows()",
        ),
        (
            MATRIX,
            "out = matrix.new<int>(9223372036854775807, 0).rows()",
        ),
    ] {
        assert_eq!(stop(body), too_large(message), "{body}");
    }
}

/// A shape whose cells multiply past 64 bits is not the empty matrix's.
#[test]
fn a_reshape_keeps_the_cells_whatever_the_numbers() {
    for shape in [
        "4, 4611686018427387904",
        "9223372036854775807, 9223372036854775807",
        "-1, 0",
        "1, 1",
    ] {
        let (code, message) = stop(&format!(
            "m = matrix.new<int>(0, 0)\nm.reshape({shape})\nout = m.rows()"
        ));
        assert_eq!(code, "PINE4037", "{shape}");
        assert!(
            message.contains("cannot reshape 0×0 (0 cells)"),
            "{message}"
        );
    }
}

/// `put_all` counts the keys it adds before it stores one.
#[test]
fn a_put_all_past_the_limit_stores_nothing() {
    use crate::runtime::containers::Map;
    let numbered = |keys: std::ops::Range<i64>| {
        let mut map = Map::default();
        for key in keys {
            map.insert(&RuntimeValue::Int(key), RuntimeValue::Int(key))
                .expect("room");
        }
        map
    };
    let mut map = numbered(0..30_000);
    assert!(map.put_all(&numbered(20_000..50_001)).is_err());
    assert_eq!(map.count(), 30_000);
    assert!(map.put_all(&numbered(20_000..50_000)).is_ok());
    assert_eq!(map.count(), 50_000);
}
