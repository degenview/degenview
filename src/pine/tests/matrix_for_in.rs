//! `for ... in` over a matrix. Every expected text was read off TradingView (BINANCE:BTCUSDT 1W,
//! probed 2026-12-02); `docs/agent-guides/pine.md` states the rules.

use std::collections::HashMap;

use crate::pine::compiler::program::SymbolInfo;
use crate::pine::compiler::{self, NoLibraries};
use crate::pine::runtime::session::Session;
use crate::pine::runtime::value::RuntimeValue;
use crate::pine::syntax::token::Limits;
use crate::pine::tests::bench::{MINUTE_MS, bars};

/// `make()` is a 4x2 matrix holding `row * 10 + column`; `square()` a 3x3 one.
const HELPERS: &str = r#"s(array<int> a) => "[" + array.join(a, " ") + "]"
filled(int rows, int columns) =>
    m = matrix.new<int>(rows, columns, 0)
    for i = 0 to rows - 1
        for j = 0 to columns - 1
            m.set(i, j, i * 10 + j)
    m
make() => filled(4, 2)
square() => filled(3, 3)
all(matrix<int> m) =>
    string out = ""
    for row in m
        out += s(row)
    out
"#;

/// The text `body` leaves in `out`.
fn out(body: &str) -> String {
    let source = format!("//@version=6\nindicator(\"T\")\n{HELPERS}{body}\n");
    let program = compiler::compile(&source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{body}: {:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    session
        .evaluate(&bars(1, MINUTE_MS))
        .unwrap_or_else(|error| panic!("{body}: {error:?}"));
    match session.working.variables.get("out") {
        Some(RuntimeValue::String(text)) => text.clone(),
        other => panic!("{body}: out is {other:?}"),
    }
}

#[test]
fn a_for_in_over_a_matrix_matches_tradingview() {
    let cases = [
        // A row is a copy.
        (
            "set row",
            "m = square()\nfor row in m\n    row.set(0, 90)\nout = all(m)",
            "[0 1 2][10 11 12][20 21 22]",
        ),
        (
            "rows read as their step starts",
            "m = square()\nout = \"\"\nfor row in m\n    m.set(1, 0, 91)\n    m.set(2, 0, 92)\n    out += s(row)",
            "[0 1 2][91 11 12][92 21 22]",
        ),
        (
            "rows added meanwhile are visited",
            "m = square()\nout = \"\"\nfor row in m\n    if m.rows() < 5\n        m.add_row(m.rows(), array.from(7, 8, 9))\n    out += s(row)",
            "[0 1 2][10 11 12][20 21 22][7 8 9][7 8 9]",
        ),
        (
            "a removed row's successor is skipped",
            "m = make()\nvisited = \"\"\nfor row in m\n    visited += s(row)\n    if row.get(0) == 0\n        m.remove_row(0)\nout = visited + \" rows=\" + str.tostring(m.rows())",
            "[0 1][20 21][30 31] rows=3",
        ),
        (
            "a removed column is gone from later rows",
            "m = make()\nvisited = \"\"\nfor [i, row] in m\n    visited += str.tostring(i) + s(row)\n    if i == 0\n        m.remove_col(0)\nout = visited + \" cols=\" + str.tostring(m.columns())",
            "0[0 1]1[11]2[21]3[31] cols=1",
        ),
        (
            "value, continue and break",
            "m = make()\nlast = for row in m\n    row.get(0) * 10\nn = 0\nfor row in m\n    n += 1\n    if n == 1\n        continue\n    if n == 3\n        break\nout = str.tostring(last) + \" \" + str.tostring(n)",
            "300 3",
        ),
        (
            "no rows, and rows of no columns",
            "e = matrix.new<int>(0, 0)\nn = 0\nfor row in e\n    n += 1\nz = matrix.new<int>(2, 0)\nseen = \"\"\nfor row in z\n    seen += s(row)\nout = str.tostring(n) + \" \" + seen",
            "0 [][]",
        ),
        (
            "reassigned",
            "m = make()\nout = \"\"\nfor row in m\n    out += s(row)\n    m := matrix.new<int>(1, 1, 7)",
            "[0 1][10 11][20 21][30 31]",
        ),
    ];
    let wrong: Vec<String> = cases
        .iter()
        .filter_map(|(name, body, expected)| {
            let got = out(body);
            (got != *expected).then(|| format!("{name}: {got:?}, expected {expected:?}"))
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The loop's row is typed by the matrix's element, so a call on it picks the overload for that
/// type, however the matrix's type was written.
#[test]
fn a_row_picks_the_overload_for_the_matrix_s_element() {
    let overloads = "kind(array<string> a) => \"string\"\nkind(array<int> a) => \"int\"\n";
    for declaration in [
        "m = matrix.new<int>(1, 1, 7)",
        "var m = matrix.new<int>(1, 1)",
        "matrix<int> m = matrix.new<int>(1, 1, 7)",
        "made() => matrix.new<int>(1, 1, 7)\nmatrix<int> m = made()",
    ] {
        let body =
            format!("{overloads}{declaration}\nout = \"\"\nfor row in m\n    out += kind(row)");
        assert_eq!(out(&body), "int", "{declaration}");
    }
    // The same goes for an array whose declared element the initializer does not show.
    let body = format!("{overloads}made() => array.from(7)\narray<int> a = made()\nout = kind(a)");
    assert_eq!(out(&body), "int", "a declared array");
}

/// TradingView: loops over one matrix nest, and a row holds the matrix's objects themselves.
#[test]
fn nested_loops_and_a_matrix_of_objects() {
    let nested = "m = matrix.new<int>(2, 2, 1)\nm.set(1, 0, 2)\nm.set(1, 1, 3)\nout = \"\"\nfor a in m\n    for [j, b] in m\n        out += s(a) + str.tostring(j) + s(b) + \" \"";
    assert_eq!(
        out(nested),
        "[1 1]0[1 1] [1 1]1[2 3] [2 3]0[1 1] [2 3]1[2 3] "
    );
    // Three cells share one object, so it is counted up three times.
    let objects = "type Box\n    int n\nom = matrix.new<Box>(2, 2, Box.new(5))\nom.set(1, 1, Box.new(6))\nfor row in om\n    for item in row\n        item.n += 100\nfirst = om.get(0, 0)\nlast = om.get(1, 1)\nout = str.tostring(first.n) + \" \" + str.tostring(last.n)";
    assert_eq!(out(objects), "305 106");
}

/// Each pass makes a row array; a long history of loops must not keep them all.
#[test]
fn the_rows_of_past_bars_are_freed() {
    let source = format!(
        "//@version=6\nindicator(\"T\")\n{HELPERS}var m = filled(50, 4)\ntotal = 0\nfor row in m\n    total += row.get(0)\nplot(total)\n"
    );
    let program = compiler::compile(&source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    session.evaluate(&bars(2_000, MINUTE_MS)).expect("runs");
    // 100 000 rows were made; what is left is what the last sweep had not reached yet.
    let left = session.working.arrays.len();
    assert!(left < 20_000, "{left} arrays left");
}
