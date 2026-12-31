//! `array.slice()` is a window onto its array. Every expected text was read off TradingView's Pine
//! logs (BINANCE:BTCUSDT 1W, probed 2026-12-02); `docs/agent-guides/pine.md` states the rules.

use std::collections::HashMap;

use degenview_market_core::Kline;

use crate::compiler::program::SymbolInfo;

use crate::compiler::{self, NoLibraries};
use crate::fixtures::{MINUTE_MS, bars, run_script};
use crate::runtime::session::{RunError, Session};
use crate::runtime::value::RuntimeValue;
use crate::syntax::token::Limits;

/// `s(a)` prints an array as TradingView's `str.tostring(a)` does, with its size.
const HELPERS: &str = r#"s(array<int> a) => "[" + array.join(a, ", ") + "]#" + str.tostring(array.size(a))
both(array<int> w, array<int> z) => "w=" + s(w) + " z=" + s(z)
"#;

fn run(body: &str, history: &[Kline]) -> Result<Session, String> {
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
    match session.evaluate(history) {
        Ok(_) => Ok(session),
        Err(RunError::Script(error)) => Err(error.message),
        Err(other) => panic!("{body}: {other:?}"),
    }
}

/// The text `body` leaves in `out`.
fn out(body: &str) -> Result<String, String> {
    let session = run(body, &bars(1, MINUTE_MS))?;
    match session.working.variables.get("out") {
        Some(RuntimeValue::String(text)) => Ok(text.clone()),
        other => panic!("{body}: out is {other:?}"),
    }
}

fn check(cases: impl IntoIterator<Item = (&'static str, String, &'static str)>) {
    let wrong: Vec<String> = cases
        .into_iter()
        .filter_map(|(name, body, expected)| {
            let got = out(&body);
            (got.as_deref() != Ok(expected))
                .then(|| format!("{name}: {got:?}, expected {expected:?}"))
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// `w = array.from(1, 2, 3, 4, 5)`, `z = w.slice(from, to)`, `ops`, then both arrays.
fn sliced(from: usize, to: usize, ops: &str) -> String {
    format!("w = array.from(1, 2, 3, 4, 5)\nz = w.slice({from}, {to})\n{ops}\nout = both(w, z)")
}

#[test]
fn writes_reach_through_a_slice_in_both_directions() {
    let case = |name, ops: &str, expected| (name, sliced(1, 4, ops), expected);
    check([
        case("S01", "w.set(1, 70)", "w=[1, 70, 3, 4, 5]#5 z=[70, 3, 4]#3"),
        case("S02", "z.set(0, 90)", "w=[1, 90, 3, 4, 5]#5 z=[90, 3, 4]#3"),
        case(
            "S21",
            "w.set(1, 30)\nw.set(2, 10)\nw.set(3, 20)\nz.sort()",
            "w=[1, 10, 20, 30, 5]#5 z=[10, 20, 30]#3",
        ),
        case("S22", "z.reverse()", "w=[1, 4, 3, 2, 5]#5 z=[4, 3, 2]#3"),
        case("S23", "z.fill(0)", "w=[1, 0, 0, 0, 5]#5 z=[0, 0, 0]#3"),
        case("S24", "w.reverse()", "w=[5, 4, 3, 2, 1]#5 z=[4, 3, 2]#3"),
    ]);
}

/// The positions are fixed: what the array itself gains or loses slides under the slice.
#[test]
fn a_slice_keeps_its_positions_when_the_array_changes() {
    let case = |name, ops: &str, expected| (name, sliced(1, 4, ops), expected);
    check([
        case("S04", "w.push(60)", "w=[1, 2, 3, 4, 5, 60]#6 z=[2, 3, 4]#3"),
        case(
            "S05",
            "w.unshift(0)",
            "w=[0, 1, 2, 3, 4, 5]#6 z=[1, 2, 3]#3",
        ),
        case(
            "S06",
            "w.insert(2, 99)",
            "w=[1, 2, 99, 3, 4, 5]#6 z=[2, 99, 3]#3",
        ),
        case(
            "S07",
            "w.insert(1, 99)",
            "w=[1, 99, 2, 3, 4, 5]#6 z=[99, 2, 3]#3",
        ),
        case(
            "S08",
            "w.insert(4, 99)",
            "w=[1, 2, 3, 4, 99, 5]#6 z=[2, 3, 4]#3",
        ),
        case("S09", "w.remove(0)", "w=[2, 3, 4, 5]#4 z=[3, 4, 5]#3"),
        case("S10", "w.remove(2)", "w=[1, 2, 4, 5]#4 z=[2, 4, 5]#3"),
        case("S11", "w.remove(4)", "w=[1, 2, 3, 4]#4 z=[2, 3, 4]#3"),
        case(
            "S34",
            "w.concat(array.from(60))",
            "w=[1, 2, 3, 4, 5, 60]#6 z=[2, 3, 4]#3",
        ),
        case("S36", "w.shift()", "w=[2, 3, 4, 5]#4 z=[3, 4, 5]#3"),
        case(
            "S38",
            "w.remove(0)\nz.set(0, 90)",
            "w=[2, 90, 4, 5]#4 z=[90, 4, 5]#3",
        ),
        case(
            "T15",
            "w.concat(z)",
            "w=[1, 2, 3, 4, 5, 2, 3, 4]#8 z=[2, 3, 4]#3",
        ),
        (
            "S37",
            sliced(0, 5, "w.push(60)"),
            "w=[1, 2, 3, 4, 5, 60]#6 z=[1, 2, 3, 4, 5]#5",
        ),
    ]);
}

/// What goes in or out through the slice changes the array and moves the slice's end.
#[test]
fn a_slice_that_is_resized_resizes_its_array() {
    let case = |name, ops: &str, expected| (name, sliced(1, 4, ops), expected);
    check([
        case(
            "S03",
            "z.push(90)",
            "w=[1, 2, 3, 4, 90, 5]#6 z=[2, 3, 4, 90]#4",
        ),
        case("S12", "z.remove(1)", "w=[1, 2, 4, 5]#4 z=[2, 4]#2"),
        case("S13", "z.shift()\nz.pop()", "w=[1, 3, 5]#3 z=[3]#1"),
        case(
            "S14",
            "z.insert(1, 99)",
            "w=[1, 2, 99, 3, 4, 5]#6 z=[2, 99, 3, 4]#4",
        ),
        case(
            "S15",
            "z.insert(3, 99)",
            "w=[1, 2, 3, 4, 99, 5]#6 z=[2, 3, 4, 99]#4",
        ),
        case(
            "S16",
            "z.unshift(99)",
            "w=[1, 99, 2, 3, 4, 5]#6 z=[99, 2, 3, 4]#4",
        ),
        case("S17", "z.clear()", "w=[1, 5]#2 z=[]#0"),
        case("S18", "z.clear()\nz.push(50)", "w=[1, 50, 5]#3 z=[50]#1"),
        case(
            "S19",
            "z.concat(array.from(80, 90))",
            "w=[1, 2, 3, 4, 80, 90, 5]#7 z=[2, 3, 4, 80, 90]#5",
        ),
        case(
            "S35",
            "z.concat(z)",
            "w=[1, 2, 3, 4, 2, 3, 4, 5]#8 z=[2, 3, 4, 2, 3, 4]#6",
        ),
        (
            "S20",
            sliced(2, 2, "z.push(50)"),
            "w=[1, 2, 50, 3, 4, 5]#6 z=[50]#1",
        ),
        (
            "E24",
            sliced(2, 2, "z.push(7)\nw.insert(0, 0)"),
            "w=[0, 1, 2, 7, 3, 4, 5]#7 z=[2]#1",
        ),
    ]);
}

#[test]
fn a_slice_of_a_slice_looks_through_it_and_a_copy_does_not() {
    let nested = |name, from: usize, to: usize, ops: &str, expected| {
        let body = format!(
            "w = array.from(1, 2, 3, 4, 5)\nz = w.slice(1, 4)\nb = z.slice({from}, {to})\n{ops}\nout = both(w, z) + \" b=\" + s(b)"
        );
        (name, body, expected)
    };
    check([
        nested(
            "S26",
            1,
            3,
            "w.set(2, 50)\nb.set(1, 60)",
            "w=[1, 2, 50, 60, 5]#5 z=[2, 50, 60]#3 b=[50, 60]#2",
        ),
        nested(
            "S27",
            0,
            2,
            "b.push(70)",
            "w=[1, 2, 3, 70, 4, 5]#6 z=[2, 3, 70, 4]#4 b=[2, 3, 70]#3",
        ),
        nested(
            "S28",
            0,
            2,
            "z.push(70)",
            "w=[1, 2, 3, 4, 70, 5]#6 z=[2, 3, 4, 70]#4 b=[2, 3]#2",
        ),
        nested(
            "S29",
            0,
            2,
            "w.insert(1, 70)",
            "w=[1, 70, 2, 3, 4, 5]#6 z=[70, 2, 3]#3 b=[70, 2]#2",
        ),
        nested(
            "T09",
            0,
            3,
            "z.pop()",
            "w=[1, 2, 3, 5]#4 z=[2, 3]#2 b=[2, 3]#2",
        ),
        nested(
            "T10",
            0,
            3,
            "z.pop()\nz.push(70)",
            "w=[1, 2, 3, 70, 5]#5 z=[2, 3, 70]#3 b=[2, 3, 70]#3",
        ),
        nested(
            "T11",
            0,
            2,
            "b.pop()",
            "w=[1, 2, 4, 5]#4 z=[2, 4]#2 b=[2]#1",
        ),
        nested(
            "T12",
            0,
            2,
            "b.pop()\nb.clear()",
            "w=[1, 4, 5]#3 z=[4]#1 b=[]#0",
        ),
    ]);
    check([
        (
            "S30",
            "w = array.from(1, 2, 3, 4, 5)\nz = w.slice(1, 4)\nb = w.slice(2, 5)\nz.push(70)\nout = both(w, z) + \" b=\" + s(b)".to_owned(),
            "w=[1, 2, 3, 4, 70, 5]#6 z=[2, 3, 4, 70]#4 b=[3, 4, 70]#3",
        ),
        (
            "S25",
            "w = array.from(1, 2, 3, 4, 5)\nz = w.slice(1, 4)\nc = z.copy()\nw.set(1, 70)\nc.set(1, 80)\nout = both(w, z) + \" c=\" + s(c)".to_owned(),
            "w=[1, 70, 3, 4, 5]#5 z=[70, 3, 4]#3 c=[2, 80, 4]#3",
        ),
        (
            "S33",
            "w = array.from(1, 2, 3, 4, 5)\nz = w.slice(1, 4)\nout = str.tostring(z.sum()) + \" \" + str.tostring(z.max()) + \" \" + str.tostring(z.indexof(3)) + \" \" + str.tostring(z.includes(5)) + \" \" + array.join(z, \"/\") + \" \" + str.tostring(z.first()) + \" \" + str.tostring(z.last())".to_owned(),
            "9 4 1 false 2/3/4 2 4",
        ),
        (
            "for in",
            "w = array.from(1, 2, 3, 4)\nz = w.slice(0, 3)\nout = \"\"\nfor v in z\n    out += str.tostring(v) + \" \"\n    if v == 1\n        w.set(1, 7)".to_owned(),
            "1 7 3 ",
        ),
    ]);
}

/// The array shrinks below the slice's end: the slice shows what is left, grows back with the
/// array, and a resize through it moves its stored end in TradingView's own way.
#[test]
fn a_slice_of_a_shrunk_array() {
    // `pops` elements off the array, `ops` on the slice, both; then five more elements on the array.
    let shrunk = |name, from: usize, to: usize, pops: usize, ops: &str, expected| {
        let body = format!(
            "w = array.from(1, 2, 3, 4, 5)\nz = w.slice({from}, {to})\n{}{ops}\nbefore = both(w, z)\nw.push(11)\nw.push(12)\nw.push(13)\nw.push(14)\nw.push(15)\nout = before + \" | \" + s(z)",
            "w.pop()\n".repeat(pops),
        );
        (name, body, expected)
    };
    let case = |name, pops, ops, expected| shrunk(name, 1, 4, pops, ops, expected);
    check([
        case("T00", 3, "", "w=[1, 2]#2 z=[2]#1 | [2, 11, 12]#3"),
        case(
            "T01",
            3,
            "z.push(90)",
            "w=[1, 2, 90]#3 z=[2, 90]#2 | [2, 90, 11]#3",
        ),
        case(
            "T02",
            3,
            "z.push(90)\nz.push(91)",
            "w=[1, 2, 90, 91]#4 z=[2, 90, 91]#3 | [2, 90, 91, 11]#4",
        ),
        case(
            "T03",
            3,
            "z.insert(0, 90)",
            "w=[1, 90, 2]#3 z=[90, 2]#2 | [90, 2, 11]#3",
        ),
        case("T04", 3, "z.remove(0)", "w=[1]#1 z=[]#0 | [11]#1"),
        case(
            "T05",
            2,
            "z.push(90)",
            "w=[1, 2, 3, 90]#4 z=[2, 3, 90]#3 | [2, 3, 90, 11]#4",
        ),
        case("T06", 2, "z.pop()", "w=[1, 2]#2 z=[2]#1 | [2, 11]#2"),
        case(
            "T07",
            2,
            "z.insert(0, 90)",
            "w=[1, 90, 2, 3]#4 z=[90, 2, 3]#3 | [90, 2, 3, 11]#4",
        ),
        case("T08", 4, "z.push(90)", "w=[1, 90]#2 z=[90]#1 | [90, 11]#2"),
        case("T09", 4, "", "w=[1]#1 z=[]#0 | [11, 12, 13]#3"),
        // Writing brings the stored end back to the array's; reading does not.
        case(
            "T12",
            3,
            "z.set(0, 90)",
            "w=[1, 90]#2 z=[90]#1 | [90, 11]#2",
        ),
        case("fill", 3, "z.fill(7)", "w=[1, 7]#2 z=[7]#1 | [7, 11]#2"),
        case(
            "get",
            3,
            "v = z.get(0)",
            "w=[1, 2]#2 z=[2]#1 | [2, 11, 12]#3",
        ),
        case(
            "T13",
            3,
            "z.push(90)\nz.pop()",
            "w=[1, 2]#2 z=[2]#1 | [2, 11]#2",
        ),
        case(
            "T14",
            3,
            "b = z.slice(0, 1)\nb.push(90)",
            "w=[1, 2, 90]#3 z=[2, 90]#2 | [2, 90, 11]#3",
        ),
        case("U01", 3, "z.shift()", "w=[1]#1 z=[]#0 | [11, 12]#2"),
        case("T07c", 3, "z.clear()", "w=[1]#1 z=[]#0 | []#0"),
        shrunk(
            "T10",
            0,
            5,
            1,
            "z.push(90)",
            "w=[1, 2, 3, 4, 90]#5 z=[1, 2, 3, 4, 90]#5 | [1, 2, 3, 4, 90]#5",
        ),
    ]);
}

/// A slice that starts after its array ends holds nothing; it reads as empty but cannot be copied
/// or written to.
#[test]
fn a_slice_past_the_end_of_its_array() {
    let past =
        "w = array.from(1, 2, 3, 4, 5)\nz = w.slice(3, 5)\nw.pop()\nw.pop()\nw.pop()\nw.pop()\n";
    check([
        (
            "read",
            format!("{past}out = s(z) + \" \" + str.tostring(z.sum())"),
            "[]#0 0",
        ),
        (
            "loop",
            format!("{past}visits = 0\nfor v in z\n    visits += 1\nout = str.tostring(visits)"),
            "0",
        ),
        // Starting just at the end is still inside.
        (
            "copy at the end",
            "w = array.from(1, 2, 3, 4, 5)\nz = w.slice(3, 5)\nw.pop()\nw.pop()\nout = s(z.copy())"
                .to_owned(),
            "[]#0",
        ),
    ]);
    for (op, message) in [
        ("v = z.get(0)", "out of bounds"),
        ("z.push(1)", "out of bounds"),
        ("c = z.copy()", "Slice is out of bounds of the parent array"),
        ("b = z.slice(0, 0)", "out of bounds"),
    ] {
        let error = out(&format!("{past}{op}\nout = \"ran\"")).expect_err(op);
        assert!(error.contains(message), "{op}: {error}");
    }
}

/// TradingView refuses to copy a slice that looks through one starting past its parent, though it
/// starts within its own; reading and clearing it still work.
#[test]
fn a_slice_through_a_slice_past_the_end() {
    let past = "w = array.from(1, 2, 3, 4)\na = w.slice(1, 4)\nb = a.slice(0, 2)\nw.clear()\n";
    check([(
        "read and clear",
        format!("{past}x = b.sort_indices()\nb.clear()\nout = s(a) + s(b) + s(w)"),
        "[]#0[]#0[]#0",
    )]);
    let error = out(&format!("{past}c = b.copy()\nout = \"ran\"")).expect_err("copy");
    assert!(
        error.contains("Slice is out of bounds of the parent array"),
        "{error}"
    );
}

#[test]
fn a_slice_refuses_what_tradingview_refuses() {
    for (ops, message) in [
        ("z = w.slice(3, 1)", "'from' should be less than index 'to'"),
        ("z = w.slice(0, 9)", "index 9 is out of bounds (size 5)"),
        ("z = w.slice(5, 5)", "index 5 is out of bounds (size 5)"),
        ("z = w.slice(-2, 5)", "index -2 is out of bounds (size 5)"),
        (
            "e = array.new_int(0)\nz = e.slice(0, 0)",
            "index 0 is out of bounds (size 0)",
        ),
        (
            "z = w.slice(1, 4)\nv = z.get(3)",
            "index 3 is out of bounds (size 3)",
        ),
        (
            "z = w.slice(1, 4)\nz.insert(4, 9)",
            "index 4 is out of bounds (size 3)",
        ),
        (
            "z = w.slice(1, 4)\nb = z.slice(0, 4)",
            "index 4 is out of bounds (size 3)",
        ),
        // Each array a slice looks through checks its own position (TradingView: `array.insert()`,
        // index 3, size 2), though the elements underneath would still take it.
        (
            "z = w.slice(0, 4)\nb = z.slice(3, 4)\nz.pop()\nz.pop()\nb.push(99)",
            "index 3 is out of bounds (size 2)",
        ),
        (
            "z = w.slice(0, 4)\nb = z.slice(3, 4)\nz.pop()\nz.pop()\nb.insert(0, 99)",
            "index 3 is out of bounds (size 2)",
        ),
        (
            "z = w.slice(0, 4)\nb = z.slice(3, 4)\nz.pop()\nz.pop()\nb.concat(array.from(99))",
            "index 4 is out of bounds (size 2)",
        ),
        // `concat` appends at the slice's stored end, which a shrunk array no longer reaches.
        (
            "z = w.slice(1, 4)\nw.pop()\nw.pop()\nw.pop()\nz.concat(array.from(80, 90))",
            "index 4 is out of bounds (size 2)",
        ),
    ] {
        let body = format!("w = array.from(1, 2, 3, 4, 5)\n{ops}\nout = \"ran\"");
        let error = out(&body).expect_err(ops);
        assert!(error.contains(message), "{ops}: {error}");
    }
}

/// A `var` slice stays linked from bar to bar, through the sweeps that free what nothing reaches,
/// also when the slice is all that is left of its array.
#[test]
fn a_slice_outlives_the_bar_and_keeps_its_array() {
    let session = run(
        "var vw = array.from(1, 2, 3, 4)\n\
         var vz = vw.slice(1, 3)\n\
         if barstate.isfirst\n    vw.set(1, 22)\n\
         if bar_index == 5\n    vw.set(2, 33)\n\
         linked = both(vw, vz)\n\
         make() => array.from(7, 8, 9)\n\
         var only = make().slice(0, 2)\n\
         var seen = array.new_string()\n\
         only.push(bar_index)\n\
         if only.size() > 3\n    only.remove(0)\n\
         garbage = array.new_float(20000, close)\n\
         out = linked + \" only=\" + s(only)",
        &bars(60, MINUTE_MS),
    )
    .expect("runs");
    assert_eq!(
        session.working.variables.get("out"),
        Some(&RuntimeValue::String(
            "w=[1, 22, 33, 4]#4 z=[22, 33]#2 only=[57, 58, 59]#3".into()
        ))
    );
}

/// A live tick that is rolled back takes its writes through a slice with it, the array's and the
/// slice's end alike; a `varip` array and its slice keep theirs.
#[test]
fn a_slice_rolls_back_with_its_array() {
    let seen = super::varip::live_bar(
        "var kept = array.new_int(1, 0)\n\
         var view = kept.slice(0, 1)\n\
         view.set(0, view.get(0) + 1)\n\
         view.push(1)\n\
         varip ticks = array.new_int(1, 0)\n\
         varip counter = ticks.slice(0, 1)\n\
         counter.set(0, counter.get(0) + 1)\n\
         plot(kept.get(0))\n\
         plot(kept.size())\n\
         plot(view.size())\n\
         plot(ticks.get(0))",
    );
    assert_eq!(
        seen,
        [
            [3.0, 4.0, 4.0, 3.0],
            [4.0, 5.0, 5.0, 4.0],
            [4.0, 5.0, 5.0, 5.0],
            [4.0, 5.0, 5.0, 6.0],
        ]
    );
}

/// TradingView: `pop` on a slice of a slice of a shrunk array. The slice above sees a removed
/// element, so its stored end comes back to the array's size, then moves by one.
#[test]
fn popping_a_nested_slice_removes_from_the_one_above() {
    check([(
        "nested pop",
        "w = array.from(1, 2, 3, 4, 5, 6, 7, 8)\na = w.slice(1, 7)\nb = a.slice(0, 4)\n\
         for i = 1 to 4\n    w.pop()\nb.pop()\n\
         w.push(11)\nw.push(12)\nw.push(13)\nw.push(14)\nout = both(w, a) + \" b=\" + s(b)"
            .to_owned(),
        "w=[1, 2, 3, 11, 12, 13, 14]#7 z=[2, 3, 11]#3 b=[2, 3, 11]#3",
    )]);
}

/// TradingView: `sort` and `reverse` on a slice of a slice reorder the whole outermost slice;
/// `set` and `fill` stay within the slice they are called on.
#[test]
fn sorting_a_nested_slice_reorders_the_outermost_one() {
    let nested = |name, op: &str, expected| {
        let body = format!(
            "w = array.from(90, 80, 70, 60, 50, 40, 30, 20, 10, 5)\na = w.slice(1, 9)\nb = a.slice(1, 6)\nc = b.slice(1, 3)\n{op}\nout = s(w)"
        );
        (name, body, expected)
    };
    let ascending = "[90, 10, 20, 30, 40, 50, 60, 70, 80, 5]#10";
    let untouched = "[90, 80, 70, 60, 50, 40, 30, 20, 10, 5]#10";
    check([
        nested("a.sort", "a.sort()", ascending),
        nested("b.sort", "b.sort()", ascending),
        nested("c.sort", "c.sort()", ascending),
        nested("c.sort descending", "c.sort(order.descending)", untouched),
        nested("b.reverse", "b.reverse()", ascending),
        nested("c.reverse", "c.reverse()", ascending),
        nested(
            "c.fill",
            "c.fill(7)",
            "[90, 80, 70, 7, 7, 40, 30, 20, 10, 5]#10",
        ),
        nested(
            "c.set",
            "c.set(0, 7)",
            "[90, 80, 70, 7, 50, 40, 30, 20, 10, 5]#10",
        ),
    ]);
}

#[test]
fn a_slice_prints_as_the_elements_it_shows() {
    check([(
        "text",
        "w = array.from(1, 2, 3, 4)\nz = w.slice(1, 3)\nw.set(1, 7)\nout = str.tostring(z) + \" \" + str.format(\"{0}\", z)".to_owned(),
        "[7, 3] [7, 3]",
    )]);
}

/// TradingView: `Cannot perform a slice operation on an array more than 10 times.` Eleven slices
/// of a slice run, the twelfth does not, whether made in one loop or on bars of their own (there
/// the script stops on bar 11). Slices taken side by side and copies do not count.
#[test]
fn slices_nest_only_so_deep() {
    let looped = |count: usize| {
        format!("v = array.from(1, 2)\nfor i = 1 to {count}\n    v := v.slice(0, 1)\nout = s(v)")
    };
    assert_eq!(out(&looped(11)).as_deref(), Ok("[1]#1"));
    let error = out(&looped(12)).expect_err("the twelfth");
    assert!(error.contains("more than 10 times"), "{error}");
    check([
        (
            "side by side",
            "a = array.from(1, 2)\nfor i = 1 to 50\n    x = a.slice(0, 1)\nout = s(a)".to_owned(),
            "[1, 2]#2",
        ),
        (
            "copied",
            "v = array.from(1, 2)\nfor i = 1 to 50\n    v := v.slice(0, 1).copy()\nout = s(v)"
                .to_owned(),
            "[1]#1",
        ),
    ]);
    for body in [
        "var v = array.new_float(1, 0)\nv := v.slice(0, 1)\nout = \"\"",
        "var v = array.new_float(3, 0)\nv.push(bar_index)\nv := v.slice(1, v.size())\nout = \"\"",
    ] {
        assert!(run(body, &bars(11, MINUTE_MS)).is_ok(), "{body}");
        let error = run(body, &bars(12, MINUTE_MS)).err().expect("the twelfth");
        assert!(error.contains("more than 10 times"), "{body}: {error}");
    }
}

/// What the script can still reach keeps its place in the chain: slices behave the same whether or
/// not a sweep ran between the bars that make them and the bars that use them.
#[test]
fn sweeping_between_bars_changes_nothing_a_slice_shows() {
    let body = "var w = array.from(1, 2, 3, 4, 5, 6, 7, 8)\n\
         var kept = w.slice(0, 7)\n\
         var one = kept.slice(1, 6)\n\
         var two = one.slice(1, 4)\n\
         var fork = w.slice(0, 6).slice(1, 5)\n\
         var left = fork.slice(0, 2)\n\
         var right = fork.slice(1, 3)\n\
         var lone = w.slice(1, 8).slice(1, 6).slice(1, 4)\n\
         if bar_index == 1\n    one := na\n    fork := na\n\
         if bar_index == 3\n    two.push(20)\n\
         if bar_index == 4\n    lone.push(30)\n    lone.remove(0)\n\
         if bar_index == 5\n    left.push(40)\n\
         if bar_index == 6\n    w.insert(2, 50)\n    lone.set(0, 60)\n\
         if bar_index == 7\n    right.pop()\n    kept.unshift(70)\n\
         out = both(w, kept) + \" \" + s(two) + \" \" + s(left) + \" \" + s(right) + \" \" + s(lone)";
    let source = format!("//@version=6\nindicator(\"T\")\n{HELPERS}{body}\n");
    let mut outs = Vec::new();
    for sweeping in [false, true] {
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
        if sweeping {
            session.reclaim.collect_every_time();
        }
        session.evaluate(&bars(10, MINUTE_MS)).expect("runs");
        outs.push(session.working.variables.get("out").cloned());
    }
    assert_eq!(outs[0], outs[1]);
}

/// TradingView, live ticks (2026-12-02): the array that holds the elements decides whether a write
/// survives a tick, not the slice it went through.
#[test]
fn varip_follows_the_elements_not_the_slice() {
    let seen = super::varip::live_bar(
        "var plain = array.new_int(1, 0)\n\
         varip held = plain.slice(0, 1)\n\
         held.set(0, held.get(0) + 1)\n\
         varip alone = array.from(0).slice(0, 1)\n\
         alone.set(0, alone.get(0) + 1)\n\
         var p = array.new_int(1, 0)\n\
         varip v = p.slice(0, 1)\n\
         v.push(1)\n\
         varip q = array.new_int(1, 0)\n\
         var kw = q.slice(0, 1)\n\
         kw.push(1)\n\
         plot(plain.get(0))\n\
         plot(alone.get(0))\n\
         plot(p.size())\n\
         plot(v.size())\n\
         plot(q.size())\n\
         plot(kw.size())",
    );
    assert_eq!(
        seen,
        [
            [3.0, 3.0, 4.0, 4.0, 4.0, 4.0],
            [4.0, 4.0, 5.0, 5.0, 5.0, 5.0],
            [4.0, 5.0, 5.0, 5.0, 6.0, 5.0],
            [4.0, 6.0, 5.0, 5.0, 7.0, 5.0],
        ]
    );
}

/// TradingView, live ticks (2026-12-03, #982): a tick rolls back what a name holds, and a slice
/// does not hold its array. One that no `var` or `varip` name leads to keeps what is written
/// through a `var` slice of it, on the bars after as well; an ordinary name does not hold it.
#[test]
fn a_var_slice_of_an_array_no_name_holds_keeps_its_writes() {
    let seen = super::varip::live_bars(
        "type Holder\n    array<int> items\n\
         add(array<int> a) => a.set(0, a.get(0) + 1)\n\
         var temp = array.new_int(1, 0).slice(0, 1)\n\
         add(temp)\n\
         plain = array.new_int(1, 0)\n\
         var ofPlain = plain.slice(0, 1)\n\
         add(ofPlain)\n\
         var held = array.new_int(1, 0)\n\
         var ofHeld = held.slice(0, 1)\n\
         add(ofHeld)\n\
         var h = Holder.new(array.new_int(1, 0))\n\
         var ofField = h.items.slice(0, 1)\n\
         add(ofField)\n\
         plot(temp.get(0))\n\
         plot(ofPlain.get(0))\n\
         plot(ofHeld.get(0))\n\
         plot(ofField.get(0))",
        2,
        &crate::compiler::NoLibraries,
    );
    // The history, then two ticks and the close of each of two bars.
    assert_eq!(
        seen,
        [
            [3.0, 3.0, 3.0, 3.0],
            [4.0, 4.0, 4.0, 4.0],
            [5.0, 5.0, 4.0, 4.0],
            [6.0, 6.0, 4.0, 4.0],
            [7.0, 7.0, 5.0, 5.0],
            [8.0, 8.0, 5.0, 5.0],
            [9.0, 9.0, 5.0, 5.0],
        ]
    );
}

/// An array something else may hold rolls back, in a request as on the chart: the request does not
/// run the line that gives the array its second name, as it does not need it.
#[test]
fn a_request_sees_the_other_name_of_an_array() {
    let seen = super::varip::live_bar(
        "plain = array.new_int(1, 0)\n\
         var other = plain\n\
         var view = plain.slice(0, 1)\n\
         view.set(0, view.get(0) + 1)\n\
         plot(view.get(0))\n\
         plot(request.security(syminfo.tickerid, timeframe.period, view.get(0)))",
    );
    assert_eq!(seen, [[3.0, 3.0], [4.0, 4.0], [4.0, 4.0], [4.0, 4.0]]);
}

/// The end of the copied window under a slice of a slice stays where `varip` names the slice too.
#[test]
fn a_varip_slice_of_a_slice_grows_on_every_tick() {
    let seen = super::varip::live_bar(
        "varip s = array.new_int(3, 0).slice(0, 1).slice(0, 1)\n\
         s.push(1)\n\
         plot(s.size())",
    );
    assert_eq!(seen, [[4.0], [5.0], [6.0], [7.0]]);
}

/// A request on the chart's own timeframe reads what the chart reads there too.
#[test]
fn a_request_keeps_the_writes_to_an_array_no_name_holds() {
    let seen = super::varip::live_bar(
        "var temp = array.new_int(1, 0).slice(0, 1)\n\
         temp.set(0, temp.get(0) + 1)\n\
         plain = array.new_int(1, 0)\n\
         var ofPlain = plain.slice(0, 1)\n\
         ofPlain.set(0, ofPlain.get(0) + 1)\n\
         plot(temp.get(0))\n\
         plot(request.security(syminfo.tickerid, timeframe.period, temp.get(0)))\n\
         plot(request.security(syminfo.tickerid, timeframe.period, ofPlain.get(0)))",
    );
    assert_eq!(seen, [[3.0; 3], [4.0; 3], [5.0; 3], [6.0; 3]]);
}

/// TradingView: what a request returns is a copy, of a slice and of the array under it alike.
#[test]
fn a_request_hands_out_copies() {
    let source = format!(
        "//@version=6\nindicator(\"T\")\n{HELPERS}\
         pair() =>\n    base = array.from(1, 2, 3)\n    [base, base.slice(0, 2)]\n\
         chart = array.from(1, 2, 3)\n\
         cz = chart.slice(0, 2)\n\
         [whole, part] = request.security(syminfo.tickerid, \"1\", pair())\n\
         asked = request.security(syminfo.tickerid, \"1\", cz)\n\
         out = \"\"\n\
         if barstate.islast\n    \
             part.set(0, 9)\n    \
             asked.set(0, 7)\n    \
             out := s(whole) + s(part) + s(chart) + s(asked)\n"
    );
    let session = run_script(&source, &bars(5, MINUTE_MS), true, |_| {});
    assert_eq!(
        session.working.variables.get("out"),
        Some(&RuntimeValue::String(
            "[1, 2, 3]#3[9, 2]#2[1, 2, 3]#3[7, 2]#2".into()
        ))
    );
}

/// TradingView: a `varip` slice of an array an object's field holds rolls back with that array.
#[test]
fn a_varip_slice_of_an_array_in_an_object_rolls_back() {
    let seen = super::varip::live_bar(
        "type Holder\n    array<int> items\n\
         var held = Holder.new(array.new_int(1, 0))\n\
         varip view = held.items.slice(0, 1)\n\
         view.set(0, view.get(0) + 1)\n\
         plot(held.items.get(0))",
    );
    assert_eq!(seen, [[3.0], [4.0], [4.0], [4.0]]);
}

/// The array under a `varip` slice was made on the tick, in a local the next tick no longer makes:
/// it has to stay while the slice does.
#[test]
fn a_varip_slice_keeps_an_array_made_on_the_tick() {
    let seen = super::varip::live_bar(
        "varip array<int> view = na\n\
         if barstate.isnew\n    \
             local = array.new_int(1, 0)\n    \
             view := local.slice(0, 1)\n\
         view.set(0, view.get(0) + 1)\n\
         plot(view.get(0))",
    );
    assert_eq!(seen, [[1.0], [1.0], [2.0], [3.0]]);
}

/// `body` ends the script's last bar of four with `ops`, then prints into `out`.
fn on_a_later_bar(declarations: &str, ops: &str, expected: &str) {
    let source = format!(
        "{declarations}out = \"\"\nif barstate.islast\n    {}",
        ops.replace('\n', "\n    ")
    );
    let session = run(&source, &bars(4, MINUTE_MS)).expect("runs");
    assert_eq!(
        session.working.variables.get("out"),
        Some(&RuntimeValue::String(expected.into())),
        "{declarations}{ops}"
    );
}

/// TradingView (2026-12-03): once the bar that took it is confirmed, a resize through a slice of
/// a slice no longer moves the end of the one it was taken from, whatever holds the two.
#[test]
fn a_slice_of_a_slice_comes_apart_from_it_on_the_next_bar() {
    let three = "var x = array.from(1, 2, 3, 4, 5, 6, 7, 8)\nvar a = x.slice(1, 6)\n\
                 var b = a.slice(1, 4)\nvar c = b.slice(0, 2)\n";
    let print = "out := s(x) + s(a) + s(b) + s(c)";
    for (ops, expected) in [
        // What is done to the one above moves its own end alone.
        (
            "a.pop()\na.pop()",
            "[1, 2, 3, 4, 7, 8]#6[2, 3, 4]#3[3, 4, 7]#3[3, 4]#2",
        ),
        (
            "c.push(9)",
            "[1, 2, 3, 4, 9, 5, 6, 7, 8]#9[2, 3, 4, 9, 5]#5[3, 4, 9]#3[3, 4, 9]#3",
        ),
        (
            "c.pop()",
            "[1, 2, 3, 5, 6, 7, 8]#7[2, 3, 5, 6, 7]#5[3, 5, 6]#3[3]#1",
        ),
        (
            "b.push(9)\na.pop()",
            "[1, 2, 3, 4, 5, 6, 7, 8]#8[2, 3, 4, 5]#4[3, 4, 5, 6]#4[3, 4]#2",
        ),
        // The third looks through the second as it was, which the pops reach.
        (
            "b.pop()\nb.pop()\nb.pop()",
            "[1, 2, 6, 7, 8]#5[2, 6, 7, 8]#4[]#0[6]#1",
        ),
    ] {
        on_a_later_bar(three, &format!("{ops}\n{print}"), expected);
    }
    let pushed = "out := s(a) + s(b)";
    for declarations in [
        // A slice in an object's field, on either side.
        "type H\n    array<int> v\nvar x = array.from(1, 2, 3, 4, 5, 6, 7, 8)\n\
         var h = H.new(na)\nif barstate.isfirst\n    h.v := x.slice(1, 6)\n\
         var a = h.v\nvar b = h.v.slice(1, 4)\n",
        // Neither side lasts by name alone: `varip` comes apart as `var` does.
        "var x = array.from(1, 2, 3, 4, 5, 6, 7, 8)\nvarip a = x.slice(1, 6)\n\
         var b = a.slice(1, 4)\n",
        "var x = array.from(1, 2, 3, 4, 5, 6, 7, 8)\nvar a = x.slice(1, 6)\n\
         varip b = a.slice(1, 4)\n",
    ] {
        on_a_later_bar(
            declarations,
            &format!("b.push(9)\n{pushed}"),
            "[2, 3, 4, 5, 9]#5[3, 4, 5, 9]#4",
        );
    }
    // On the bar that takes it, the two are still linked.
    on_a_later_bar(
        "var x = array.from(1, 2, 3, 4, 5, 6, 7, 8)\nvar a = x.slice(1, 6)\n\
         var b = a.slice(1, 4)\nif barstate.isfirst\n    b.push(9)\n",
        pushed,
        "[2, 3, 4, 5, 9, 6]#6[3, 4, 5, 9]#4",
    );
}

/// TradingView, live ticks (2026-12-03): a slice keeps its end across ticks where a `varip`
/// variable or field names it, whatever holds the elements.
#[test]
fn a_slice_end_follows_how_the_slice_is_held() {
    let seen = super::varip::live_bar(
        "type Plain\n    array<int> v\ntype Marked\n    varip array<int> v\n\
         var x = array.from(1, 2, 3, 4, 5, 6, 7, 8, 9)\n\
         varip named = x.slice(0, 4)\n\
         var plain = Plain.new(na)\n\
         var marked = Marked.new(na)\n\
         varip whole = Plain.new(na)\n\
         var y = array.from(1, 2, 3, 4, 5, 6, 7, 8, 9)\n\
         if barstate.isfirst\n    plain.v := y.slice(0, 4)\n    marked.v := y.copy().slice(0, 4)\n    whole.v := y.copy().slice(0, 4)\n\
         if barstate.isrealtime and barstate.isnew\n    named.shift()\n    marked.v.shift()\n    whole.v.shift()\n\
         plot(named.size())\n\
         plot(marked.v.size())\n\
         plot(whole.v.size())",
    );
    // The history, the tick that shifts, then two more executions of the same bar.
    assert_eq!(
        seen,
        [
            [4.0, 4.0, 4.0],
            [3.0, 3.0, 3.0],
            [3.0, 3.0, 4.0],
            [3.0, 3.0, 4.0]
        ]
    );
}

/// TradingView, live ticks (2026-12-04): what a slice came apart onto is not rolled back with a
/// tick, though the name holding the slice is: the end of the copied window under a slice of a
/// slice, the copied elements under a second slice of an array.
#[test]
fn what_a_slice_came_apart_onto_survives_a_tick() {
    let seen = super::varip::live_bar(
        "var x = array.from(1, 2, 3, 4, 5, 6)\n\
         var s = x.slice(0, 2)\n\
         var t = s.slice(0, 2)\n\
         var y = array.from(1, 2, 3, 4, 5, 6)\n\
         var first = y.slice(0, 5)\n\
         var second = y.slice(0, 5)\n\
         var z = array.from(1, 2, 3)\n\
         var kept = z.slice(0, 3)\n\
         var copied = z.slice(0, 3)\n\
         if barstate.islastconfirmedhistory or barstate.isrealtime\n    \
             if t.size() > 0\n        t.pop()\n    \
             second.pop()\n    \
             copied.set(0, copied.get(0) + 1)\n\
         plot(x.size())\n\
         plot(t.size())\n\
         plot(second.size())\n\
         plot(y.size())\n\
         plot(copied.get(0))\n\
         plot(z.get(0))",
    );
    // The history, two ticks and the close of the same bar.
    assert_eq!(
        seen,
        [
            [5.0, 1.0, 4.0, 6.0, 2.0, 1.0],
            [4.0, 0.0, 3.0, 6.0, 3.0, 1.0],
            [5.0, 0.0, 3.0, 6.0, 4.0, 1.0],
            [5.0, 0.0, 2.0, 6.0, 5.0, 1.0],
        ]
    );
}

/// A request on the chart's own timeframe runs the same work on its own series, so on live ticks
/// too it reads what the chart reads: what a slice came apart onto is not rolled back there either.
#[test]
fn a_request_keeps_what_a_slice_came_apart_onto_between_ticks() {
    let seen = super::varip::live_bar(
        "var x = array.from(1, 2, 3, 4, 5, 6)\n\
         var s = x.slice(0, 2)\n\
         var t = s.slice(0, 2)\n\
         var y = array.from(1, 2, 3, 4, 5, 6)\n\
         var first = y.slice(0, 5)\n\
         var second = y.slice(0, 5)\n\
         var z = array.from(1, 2, 3)\n\
         var kept = z.slice(0, 3)\n\
         var copied = z.slice(0, 3)\n\
         if barstate.islastconfirmedhistory or barstate.isrealtime\n    \
             if t.size() > 0\n        t.pop()\n    \
             second.pop()\n    \
             copied.set(0, copied.get(0) + 1)\n\
         plot(t.size())\n\
         plot(second.size())\n\
         plot(copied.get(0))\n\
         plot(request.security(syminfo.tickerid, timeframe.period, t.size()))\n\
         plot(request.security(syminfo.tickerid, timeframe.period, second.size()))\n\
         plot(request.security(syminfo.tickerid, timeframe.period, copied.get(0)))",
    );
    // The history, two ticks and the close of the same bar: the chart's values, then the request's.
    assert_eq!(
        seen,
        [
            [1.0, 4.0, 2.0, 1.0, 4.0, 2.0],
            [0.0, 3.0, 3.0, 0.0, 3.0, 3.0],
            [0.0, 3.0, 4.0, 0.0, 3.0, 4.0],
            [0.0, 2.0, 5.0, 0.0, 2.0, 5.0],
        ]
    );
}

/// TradingView, live ticks (2026-12-04): an object a tick made and put into such a copy is still
/// there on the next one, but blank: it is not `na`, its fields are, a `bool` is `false`.
#[test]
fn an_object_a_tick_made_stays_in_the_copy_without_its_fields() {
    let seen = super::varip::live_bar(
        "type P\n    int v\n    bool b\n\
         var x = array.from(P.new(1, true), P.new(2, true))\n\
         var s = x.slice(0, 2)\n\
         var t = x.slice(0, 2)\n\
         held = t.get(0)\n\
         plot(na(held) ? 1 : 0)\n\
         plot(nz(held.v, -1))\n\
         plot(held.b ? 1 : 0)\n\
         plot(x.get(0).v)\n\
         if barstate.isrealtime\n    t.set(0, P.new(7, true))",
    );
    assert_eq!(
        seen,
        [
            [0.0, 1.0, 1.0, 1.0],
            [0.0, 1.0, 1.0, 1.0],
            [0.0, -1.0, 0.0, 1.0],
            [0.0, -1.0, 0.0, 1.0],
        ]
    );
}

/// TradingView, live ticks (2026-12-04): a claim counts for the slices of its own execution. One
/// taken on a later tick stays linked (`later`, `after`); of two taken together one comes apart
/// when the bar confirms, on whichever tick that was (`first`, `closing`).
#[test]
fn a_claim_counts_for_the_slices_of_its_execution() {
    let seen = super::varip::live_bars(
        "var A = array.from(1, 2, 3)\n\
         var B = array.from(1, 2, 3)\n\
         var C = array.from(1, 2, 3)\n\
         varip array<int> claim = na\n\
         varip array<int> later = na\n\
         varip array<int> taken = na\n\
         varip array<int> first = na\n\
         var array<int> kept = na\n\
         var array<int> closing = na\n\
         var array<int> after = na\n\
         varip int n = 0\n\
         if barstate.isrealtime\n    \
             n += 1\n    \
             if n == 1\n        claim := A.slice(0, 2)\n        taken := B.slice(0, 2)\n        first := B.slice(0, 2)\n    \
             if n == 2\n        later := A.slice(0, 2)\n    \
             if barstate.isconfirmed and na(closing)\n        kept := C.slice(0, 2)\n        closing := C.slice(0, 2)\n        after := A.slice(0, 2)\n    \
             if bar_index == 4\n        A.set(0, 9)\n        B.set(0, 9)\n        C.set(0, 9)\n\
         plot(na(later) ? -1 : later.get(0))\n\
         plot(na(first) ? -1 : first.get(0))\n\
         plot(na(closing) ? -1 : closing.get(0))\n\
         plot(na(after) ? -1 : after.get(0))",
        2,
        &crate::compiler::NoLibraries,
    );
    assert_eq!(seen.last().expect("a bar"), &[9.0, 1.0, 1.0, 9.0]);
}

/// TradingView, live ticks (2026-12-04): in a request too, such an object keeps its `varip`
/// fields, and what they hold that the tick made.
#[test]
fn a_request_keeps_what_a_varip_field_of_such_an_object_holds() {
    let seen = super::varip::live_bar(
        "type P\n    int v\n    varip array<int> w\n\
         var x = array.from(P.new(1, array.from(1)), P.new(2, array.from(2)))\n\
         var s = x.slice(0, 2)\n\
         var t = x.slice(0, 2)\n\
         f() =>\n    h = t.get(0)\n    na(h.w) ? -1 : h.w.size() * 1000 + h.w.get(0)\n\
         r = f()\n\
         if barstate.isrealtime and t.get(0).v == 1\n    t.set(0, P.new(5, array.from(7, 8, 9)))\n\
         plot(r)\n\
         plot(request.security(syminfo.tickerid, timeframe.period, r))",
    );
    assert_eq!(
        seen,
        [
            [1001.0, 1001.0],
            [1001.0, 1001.0],
            [3007.0, 3007.0],
            [3007.0, 3007.0],
        ]
    );
}

/// TradingView, live ticks (2026-12-04): a request first called on the live bar keeps its copies
/// from tick to tick as well.
#[test]
fn a_request_first_called_on_the_live_bar_keeps_its_copies() {
    let seen = super::varip::live_bar(
        "var z = array.from(1, 2, 3)\n\
         var kept = z.slice(0, 3)\n\
         var copied = z.slice(0, 3)\n\
         if barstate.islastconfirmedhistory or barstate.isrealtime\n    \
             copied.set(0, copied.get(0) + 1)\n\
         plot(copied.get(0))\n\
         plot(barstate.isrealtime ? request.security(syminfo.tickerid, timeframe.period, \
         copied.get(0)) : -1)",
    );
    assert_eq!(seen, [[2.0, -1.0], [3.0, 3.0], [4.0, 4.0], [5.0, 5.0]]);
}

/// TradingView, live ticks (2026-12-04): a request of a higher timeframe carries its copies from
/// tick to tick, and from one chart bar of its candle to the next.
#[test]
fn a_higher_timeframe_request_carries_its_copies_between_ticks() {
    let seen = super::varip::live_bars(
        "var z = array.from(1, 2, 3)\n\
         var kept = z.slice(0, 3)\n\
         var copied = z.slice(0, 3)\n\
         if barstate.islastconfirmedhistory or barstate.isrealtime\n    \
             copied.set(0, copied.get(0) + 1)\n\
         plot(request.security(syminfo.tickerid, \"3\", copied.get(0)))",
        7,
        &crate::compiler::NoLibraries,
    );
    let counted: Vec<f64> = (2..=23).map(f64::from).collect();
    assert_eq!(seen.concat(), counted);
}

/// A candle the chart skipped the last bar of is completed on the next bar's first tick, which is
/// rolled back like any other, so each tick completes it again, with the same copies.
#[test]
fn a_candle_completed_again_on_every_tick_is_completed_the_same() {
    let mut candles = crate::fixtures::bars(30, 60_000);
    // After the three bars of history, every candle of five minutes lacks its last one.
    let history_end = candles[2].open_time;
    candles.retain(|candle| candle.open_time <= history_end || candle.open_time / 60_000 % 5 != 4);
    candles.truncate(16);
    let seen = super::varip::live_candles(
        "var z = array.from(1, 2, 3)\n\
         var kept = z.slice(0, 3)\n\
         var copied = z.slice(0, 3)\n\
         f() =>\n    copied.set(0, copied.get(0) + 1)\n    var int at = 0\n    \
             if barstate.isconfirmed\n        at := copied.get(0)\n    at\n\
         plot(request.security(syminfo.tickerid, \"5\", f()))",
        candles,
        &crate::compiler::NoLibraries,
    );
    for ticks in seen[1..].chunks(3) {
        assert_eq!([&ticks[1], &ticks[2]], [&ticks[0]; 2], "{seen:?}");
    }
}

/// A request that is not called when its candle commits leaves nothing behind for good.
#[test]
fn a_request_not_called_as_its_bar_closes_keeps_no_pile_of_copies() {
    let (_, controller) = super::varip::live_run(
        "var z = array.from(1, 2, 3)\n\
         var kept = z.slice(0, 3)\n\
         var copied = z.slice(0, 3)\n\
         copied.set(0, copied.get(0) + 1)\n\
         x = 0.0\n\
         if not barstate.isconfirmed\n    \
             x := request.security(syminfo.tickerid, timeframe.period, copied.get(0))\n\
         plot(x)",
        crate::fixtures::bars(23, 60_000),
        &crate::compiler::NoLibraries,
    );
    assert!(
        controller.carried_candles() <= 1,
        "{}",
        controller.carried_candles()
    );
}

/// TradingView, live ticks (2026-12-04): such an object keeps its `varip` fields.
#[test]
fn an_object_a_tick_made_keeps_its_varip_fields_in_the_copy() {
    let seen = super::varip::live_bar(
        "type P\n    int v\n    varip int w\n\
         var x = array.from(P.new(1, 1), P.new(2, 2))\n\
         var s = x.slice(0, 2)\n\
         var t = x.slice(0, 2)\n\
         held = t.get(0)\n\
         plot(nz(held.v, -1))\n\
         plot(nz(held.w, -1))\n\
         if barstate.isrealtime\n    t.set(0, P.new(5, 7))",
    );
    assert_eq!(seen, [[1.0, 1.0], [1.0, 1.0], [-1.0, 7.0], [-1.0, 7.0]]);
}

/// TradingView (2026-12-04): once a `var` or `varip` name has taken a slice of an array, a slice
/// made later on the same bar comes apart from the array when the bar confirms. Each case writes
/// `a.set(0, 9)` on a later bar.
#[test]
fn a_slice_taken_after_a_var_claimed_its_array_comes_apart() {
    const A: &str = "cut(array<int> p) => p.slice(0, 3)\ntype B\n    array<int> v\n\
                     var a = array.from(1, 2, 3, 4, 5, 6)\n";
    const LINKED: &str = "[9, 2, 3]#3";
    const APART: &str = "[1, 2, 3]#3";
    for (declarations, first, second) in [
        // Two `var`s of one array: the first keeps it.
        (
            "var x = a.slice(0, 3)\nvar y = a.slice(0, 3)\n",
            LINKED,
            APART,
        ),
        (
            "varip x = a.slice(0, 3)\nvar y = a.slice(0, 3)\n",
            LINKED,
            APART,
        ),
        // Through a call, and a plain name's slice given to a `var`.
        ("var x = cut(a)\nvar y = cut(a)\n", LINKED, APART),
        (
            "p = a.slice(0, 3)\nvar x = p\nvar y = a.slice(0, 3)\n",
            LINKED,
            APART,
        ),
        // A field claims nothing, but comes apart after a `var` has.
        (
            "var f = B.new(a.slice(0, 3))\nx = f.v\nvar y = a.slice(0, 3)\n",
            LINKED,
            LINKED,
        ),
        (
            "var x = a.slice(0, 3)\nvar f = B.new(a.slice(0, 3))\ny = f.v\n",
            LINKED,
            APART,
        ),
        // Both made before either `var` had them.
        (
            "p = a.slice(0, 3)\nq = a.slice(0, 3)\nvar y = q\nvar x = p\n",
            LINKED,
            LINKED,
        ),
        // The claim stays when the name moves on.
        (
            "var x = a.slice(0, 3)\nvar y = a.slice(0, 3)\nif barstate.isfirst\n    x := a.slice(0, 3)\n",
            APART,
            APART,
        ),
    ] {
        on_a_later_bar(
            &format!("{A}{declarations}"),
            "a.set(0, 9)\nout := s(x) + s(y)",
            &format!("{first}{second}"),
        );
    }
    // Slices taken on different bars claim nothing from each other.
    on_a_later_bar(
        &format!(
            "{A}var x = a.slice(0, 3)\nvar array<int> y = na\nif bar_index == 1\n    y := a.slice(0, 3)\n"
        ),
        "a.set(0, 9)\nout := s(x) + s(y)",
        "[9, 2, 3]#3[9, 2, 3]#3",
    );
    // Those that come apart share one copy, and still look into it where they did into the array.
    on_a_later_bar(
        &format!("{A}var x = a.slice(0, 2)\nvar y = a.slice(0, 4)\nvar z = a.slice(2, 6)\n"),
        "y.set(2, 9)\nz.insert(0, 8)\nout := s(a) + s(x) + s(y) + s(z)",
        "[1, 2, 3, 4, 5, 6]#6[1, 2]#2[1, 2, 8, 9]#4[8, 9, 4, 5, 6]#5",
    );
    // On the bar that takes them they are all the array's.
    on_a_later_bar(
        &format!(
            "{A}var x = a.slice(0, 3)\nvar y = a.slice(0, 3)\nif barstate.isfirst\n    y.set(1, 7)\n"
        ),
        "out := s(a) + s(x)",
        "[1, 7, 3, 4, 5, 6]#6[1, 7, 3]#3",
    );
}

/// A request confirms the bars of its own series: a slice of a slice comes apart there too.
#[test]
fn a_request_takes_nested_slices_apart_as_the_chart_does() {
    let source = "//@version=6\nindicator(\"T\")\n\
         var x = array.from(1.0, 2.0, 3.0, 4.0)\n\
         var a = x.slice(0, 3)\n\
         var b = a.slice(0, 2)\n\
         b.push(close)\n\
         chart = a.size()\n\
         asked = request.security(syminfo.tickerid, \"1\", a.size())\n\
         plot(chart)\n\
         plot(asked)\n";
    let data = bars(6, MINUTE_MS);
    let session = run_script(source, &data, true, |_| {});
    let plots = session.output().plots;
    assert_eq!(plots[0].values, plots[1].values);
    // Linked on the bar that took `b`, which grows `a` once.
    assert_eq!(plots[0].values.last(), Some(&Some(4.0)));
}

/// A request claims on the bars of its own series, and leaves the chart's claims as they were.
#[test]
fn a_request_takes_sibling_slices_apart_as_the_chart_does() {
    let source = "//@version=6\nindicator(\"T\")\n\
         var x = array.from(1.0, 2.0, 3.0)\n\
         var a = x.slice(0, 2)\n\
         var b = x.slice(0, 2)\n\
         if bar_index == 2\n    x.set(0, 9.0)\n\
         both() => a.get(0) * 10 + b.get(0)\n\
         chart = both()\n\
         asked = request.security(syminfo.tickerid, \"1\", both())\n\
         plot(chart)\n\
         plot(asked)\n";
    let data = bars(4, MINUTE_MS);
    let session = run_script(source, &data, true, |_| {});
    let plots = session.output().plots;
    assert_eq!(plots[0].values, plots[1].values);
    assert_eq!(plots[0].values.last(), Some(&Some(91.0)));
}

/// What a request replays includes the `var` that claimed an array, though the expression never
/// reads that name.
#[test]
fn a_request_replays_the_claim_of_a_slice_it_does_not_read() {
    for claim in [
        "var a = x.slice(0, 2)\n",
        "var array<float> a = na\nif bar_index == 0\n    a := array.slice(x, 0, 2)\n",
    ] {
        let source = format!(
            "//@version=6\nindicator(\"T\")\nvar x = array.from(1.0, 2.0, 3.0)\n{claim}\
             var b = x.slice(0, 2)\nif bar_index == 2\n    x.set(0, 9.0)\n\
             chart = b.get(0)\nasked = request.security(syminfo.tickerid, \"1\", b.get(0))\n\
             plot(chart)\nplot(asked)\n"
        );
        let data = bars(4, MINUTE_MS);
        let session = run_script(&source, &data, true, |_| {});
        let plots = session.output().plots;
        assert_eq!(plots[0].values, plots[1].values, "{claim}");
    }
}
