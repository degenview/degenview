//! `a[n]` of an array, a map or a matrix is what it held as that bar ended. The rules were measured
//! on TradingView (BINANCE:BTCUSDT 1W, 2026-12-02); `runtime::collection_history` states them.

use std::collections::HashMap;

use degenview_market_core::Kline;

use crate::compiler::program::{BarEvent, BarPhase, SymbolInfo};
use crate::compiler::{self, NoLibraries};
use crate::fixtures::{MINUTE_MS, bars, run_script};
use crate::runtime::collection_history::LONGEST;
use crate::runtime::session::{RunError, Session};
use crate::runtime::value::RuntimeValue;
use crate::syntax::token::Limits;

/// `va` holds the last three of 0, 1, 2 and so on, one more on each bar.
const ROLLING: &str = "s(array<int> a) => \"[\" + array.join(a, \" \") + \"]\"
var va = array.new_int()
va.push(bar_index)
if va.size() > 3
    va.shift()
var out = \"\"
";

fn source(body: &str) -> String {
    format!("//@version=6\nindicator(\"T\")\n{ROLLING}{body}\n")
}

fn run(body: &str, history: &[Kline]) -> Result<Session, String> {
    let program = compiler::compile(&source(body), Limits::default(), &NoLibraries);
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

fn text(session: &Session) -> String {
    match session.working.variables.get("out") {
        Some(RuntimeValue::String(text)) => text.clone(),
        other => panic!("out is {other:?}"),
    }
}

/// What `body` leaves in `out` after six bars: `va` ends the last at `[3 4 5]`.
fn out(body: &str) -> Result<String, String> {
    run(body, &bars(6, MINUTE_MS)).map(|session| text(&session))
}

fn check(cases: &[(&str, &str)]) {
    let wrong: Vec<String> = cases
        .iter()
        .filter_map(|(body, expected)| {
            let got = out(body);
            (got.as_deref() != Ok(*expected))
                .then(|| format!("{body}\n  gives {got:?}, not {expected:?}"))
        })
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_past_value_is_what_the_collection_held_as_that_bar_ended() {
    check(&[
        (
            "if barstate.islast\n    out := \"prev=\" + s(va[1]) + \" now=\" + s(va)",
            "prev=[2 3 4] now=[3 4 5]",
        ),
        (
            "if barstate.islast\n    out := s(va[2]) + s(va[3]) + s(va[4]) + s(va[5])",
            "[1 2 3][0 1 2][0 1][0]",
        ),
        // Before the first bar there is nothing.
        (
            "if barstate.islast\n    out := str.tostring(na(va[6]))",
            "true",
        ),
        // `[0]` is the collection itself.
        (
            "if barstate.islast\n    va[0].push(9)\n    out := s(va)",
            "[3 4 5 9]",
        ),
        // Written after the read, on the same bar.
        (
            "if barstate.islast\n    p = va[1]\n    va.push(9)\n    va.set(0, 7)\n    out := s(p) + s(va)",
            "[2 3 4][7 4 5 9]",
        ),
        (
            "var m = map.new<string, int>()\nm.put(\"n\", bar_index)\nif bar_index == 5\n    m.put(\"new\", 1)\n\
             if barstate.islast\n    out := str.tostring(m[1].get(\"n\")) + \" \" + str.tostring(m[1].size()) + \" \" + str.tostring(m.size())",
            "4 1 2",
        ),
        (
            "var g = matrix.new<int>(1, 1, 0)\ng.set(0, 0, bar_index)\nif bar_index == 5\n    g.add_col(1)\n\
             if barstate.islast\n    out := str.tostring(g[1].get(0, 0)) + \" \" + str.tostring(g[1].columns()) + \" \" + str.tostring(g.columns())",
            "4 1 2",
        ),
    ]);
}

/// A parameter, a second name, a function's own `var`, a condition's result, a slice.
#[test]
fn it_holds_whatever_names_the_collection() {
    check(&[
        (
            "f(array<int> a) => a[1]\np = f(va)\nif barstate.islast\n    out := s(p)",
            "[2 3 4]",
        ),
        (
            "same = va\nif barstate.islast\n    out := s(same[1])",
            "[2 3 4]",
        ),
        (
            "g() =>\n    var own = array.new_int()\n    own.push(bar_index)\n    own[1]\n\
             p = g()\nif barstate.islast\n    out := s(p)",
            "[0 1 2 3 4]",
        ),
        (
            "back(array<int> a, int n) => a[n]\np = back(va, 1 + bar_index % 2)\nif barstate.islast\n    out := s(p)",
            "[1 2 3]",
        ),
        (
            "p = (bar_index > 100 ? array.new_int() : va)[2]\nif barstate.islast\n    out := s(p)",
            "[1 2 3]",
        ),
        (
            "part = va.slice(0, 1)\nif barstate.islast\n    out := s(part[1]) + s(part)",
            "[2][3]",
        ),
    ]);
}

#[test]
fn a_function_changes_its_array_after_the_call_and_the_history_has_it() {
    // What a call leaves in the history is only settled as the bar ends.
    check(&[(
        "keep(array<int> a) =>\n    b = a\n    b[1]\np = keep(va)\nva.push(100 + bar_index)\nif va.size() > 3\n    va.shift()\n\
         if barstate.islast\n    out := s(p)",
        "[103 4 104]",
    )]);
}

#[test]
fn a_past_value_is_read_like_any_other() {
    check(&[
        (
            "if barstate.islast\n    out := str.tostring(va[1].sum()) + \" \" + s(va[1].slice(1, 3)) + \" \" + s(va[1].sort_indices(order.descending))",
            "9 [3 4] [2 1 0]",
        ),
        (
            "if barstate.islast\n    past = va[1]\n    int sum = 0\n    for v in past\n        sum += v\n    out := str.tostring(sum)",
            "9",
        ),
        (
            "if barstate.islast\n    out := s(array.from(7).concat(va[1]))",
            "[7 2 3 4]",
        ),
        // A copy is written to like any array, and nothing else changes.
        (
            "if barstate.islast\n    c = va[1].copy()\n    c.push(9)\n    out := s(c) + s(va[1]) + s(va)",
            "[2 3 4 9][2 3 4][3 4 5]",
        ),
    ]);
}

/// Measured on TradingView (BINANCE:BTCUSDT 1h, 2026-12-24): `for … in` ignores a `[n]` written
/// there, except inside a function on a parameter or a global.
#[test]
fn a_loop_walks_the_current_collection_behind_its_brackets() {
    const JOIN: &str = "if barstate.islast\n    for v in";
    let each = "\n        out += str.tostring(v)";
    for (collection, expected) in [
        ("va[1]", "345"),
        ("(va[2])", "345"),
        ("va[1 + 1]", "345"),
        // Where there is no past value either.
        ("va[9]", "345"),
        ("array.copy(va)[1]", "345"),
        // Reaching the loop another way, the past value is walked.
        ("array.copy(va[1])", "234"),
        ("(barstate.islast ? va[1] : va)", "234"),
    ] {
        let body = format!("{JOIN} {collection}{each}");
        assert_eq!(out(&body).as_deref(), Ok(expected), "{collection}");
    }
    check(&[
        (
            "if barstate.islast\n    past = va[1]\n    for v in past\n        out += str.tostring(v)",
            "234",
        ),
        (
            "if barstate.islast\n    for [i, v] in va[1]\n        out += str.tostring(v)",
            "345",
        ),
        (
            "var m = map.new<int, int>()\nm.put(1, bar_index)\nif barstate.islast\n    for [k, v] in m[2]\n        out += str.tostring(v)",
            "5",
        ),
        (
            "var g = matrix.new<int>(1, 1, 0)\ng.set(0, 0, bar_index)\nif barstate.islast\n    for row in g[2]\n        out += str.tostring(row.get(0))",
            "5",
        ),
        // A local of a function, and a block's.
        (
            "f() =>\n    own = array.from(bar_index)\n    string r = \"\"\n    for v in own[2]\n        r += str.tostring(v)\n    r\np = f()\nif barstate.islast\n    own = array.from(bar_index)\n    for v in own[2]\n        out += str.tostring(v)\n    out += p",
            "55",
        ),
        // A global read inside a function keeps its brackets.
        (
            "f() =>\n    string r = \"\"\n    if bar_index > 2\n        for v in va[2]\n            r += str.tostring(v)\n    r\np = f()\nif barstate.islast\n    out := p",
            "123",
        ),
        // A built-in does not, in a function either.
        (
            "if bar_index > 1\n    line.new(bar_index, 0, bar_index, 1)\nf() =>\n    int n = 0\n    if bar_index > 3\n        for l in line.all[2]\n            n += 1\n    n\np = f()\nif barstate.islast\n    out := str.tostring(p)",
            "4",
        ),
        // So does a parameter, a method's receiver included.
        (
            "method f(array<int> this) =>\n    string r = \"\"\n    if bar_index > 2\n        for v in this[2]\n            r += str.tostring(v)\n    r\np = va.f()\nif barstate.islast\n    out := p",
            "123",
        ),
        (
            "f(array<int> a) =>\n    string r = \"\"\n    if bar_index > 2\n        for v in a[2]\n            r += str.tostring(v)\n    r\np = f(va)\nif barstate.islast\n    out := p",
            "123",
        ),
    ]);
}

#[test]
fn a_loop_over_brackets_still_refuses_a_negative_offset() {
    let error = out("n = -1\nfor v in va[n]\n    out += str.tostring(v)").expect_err("negative");
    assert!(
        error.contains("History offset cannot be negative"),
        "{error}"
    );
}

#[test]
fn a_past_value_cannot_be_written_to_on_the_bar_that_read_it() {
    const ARRAY: &str =
        "Cannot modify the elements of a historical array or any slices of that array.";
    const MAP: &str = "Historical values of the map cannot be changed.";
    let setup = "var m = map.new<int, int>()\nm.put(bar_index, 1)\nvar g = matrix.new<int>(2, 2, 0)\nvar kept = array.new_int()\n";
    for (write, expected) in [
        ("va[1].push(9)", ARRAY),
        ("va[1].unshift(9)", ARRAY),
        ("va[1].set(0, 9)", ARRAY),
        ("va[1].insert(0, 9)", ARRAY),
        ("va[1].remove(0)", ARRAY),
        ("va[1].shift()", ARRAY),
        ("va[1].pop()", ARRAY),
        ("va[1].clear()", ARRAY),
        ("va[1].fill(9)", ARRAY),
        ("va[1].reverse()", ARRAY),
        ("va[1].sort(order.descending)", ARRAY),
        ("va[1].concat(va)", ARRAY),
        ("va[1].slice(0, 2).set(0, 9)", ARRAY),
        ("va[1].slice(0, 2).slice(0, 1).push(9)", ARRAY),
        ("kept := va[1]\n    kept.push(9)", ARRAY),
        ("m[1].put(1, 9)", MAP),
        ("m[1].remove(1)", MAP),
        ("m[1].clear()", MAP),
        ("m[1].put_all(m)", MAP),
        ("g[1].set(0, 0, 9)", ARRAY),
        ("g[1].add_row()", ARRAY),
        ("g[1].fill(9)", ARRAY),
        ("g[1].swap_rows(0, 0)", ARRAY),
    ] {
        let body = format!("{setup}if barstate.islast\n    {write}");
        assert_eq!(out(&body).err().as_deref(), Some(expected), "{write}");
    }
}

/// What TradingView lets through (measured 2026-12-24): a reshape, which the history then shows, a
/// sort that moves no row, and putting all of an empty map.
#[test]
fn a_past_value_takes_what_writes_no_element() {
    let matrix = "var g = matrix.new<int>(2, 3, 0)\ng.set(0, 0, bar_index)\n";
    let shape = "d(matrix<int> x) => str.tostring(x.rows()) + \"x\" + str.tostring(x.columns())\n";
    check(&[
        (
            &format!(
                "{matrix}{shape}pg = g[1]\nif bar_index == 3\n    pg.reshape(3, 2)\n\
                 if barstate.islast\n    out := d(g[3]) + d(g[2]) + d(g)"
            ),
            "3x22x32x3",
        ),
        (
            &format!(
                "{matrix}if barstate.islast\n    p = g[1]\n    p.sort(1, order.ascending)\n    out := str.tostring(p.get(0, 0))"
            ),
            "4",
        ),
        (
            "m = map.new<int, int>()\nm.put(1, bar_index)\nif barstate.islast\n    p = m[1]\n    p.put_all(map.new<int, int>())\n    out := str.tostring(p.get(1))",
            "4",
        ),
    ]);
}

/// From the next bar on it is the variable's own, and the history stays as it was.
#[test]
fn a_past_value_a_variable_kept_is_written_to_on_a_later_bar() {
    check(&[
        (
            "var array<int> kept = na\nif bar_index == 3\n    kept := va[1]\nif bar_index == 4\n    kept.push(9)\n\
             if barstate.islast\n    kept.push(10)\n    out := s(kept) + s(kept[1]) + s(va[3]) + s(va)",
            "[0 1 2 9 10][0 1 2 9][0 1 2][3 4 5]",
        ),
        (
            "type Bag\n    array<int> items\nvar bag = Bag.new()\nif bar_index == 3\n    bag.items := va[1]\n\
             if bar_index == 4\n    bag.items.push(9)\nif barstate.islast\n    out := s(bag.items) + s(va[3])",
            "[0 1 2 9][0 1 2]",
        ),
        // Reading the same bar's entry again does not make the kept one a past value.
        (
            "var array<int> kept = na\nif bar_index == 4\n    kept := va[1]\nif bar_index == 5\n    q = va[2]\n    kept.push(9)\n    out := s(q) + s(kept)",
            "[1 2 3][1 2 3 9]",
        ),
        (
            "var array<int> part = na\nif bar_index == 3\n    part := va[1].slice(0, 2)\nif bar_index == 4\n    part.push(9)\n\
             if barstate.islast\n    out := s(part) + s(va[3])",
            "[0 1 9][0 1 2]",
        ),
    ]);
}

/// A list that does not change is stored once for all its bars. To the script each bar's is an array
/// of its own.
#[test]
fn the_same_list_of_two_bars_is_two_arrays() {
    check(&[(
        "var fixed = array.from(1, 2)\nvar array<int> x = na\nvar array<int> y = na\n\
         if bar_index == 4\n    x := fixed[1]\n    y := fixed[2]\nif bar_index == 5\n    x.push(9)\n\
         if barstate.islast\n    out := s(x) + s(y) + s(fixed) + s(fixed[1])",
        "[1 2 9][1 2][1 2][1 2]",
    )]);
}

/// Every run of a call on one bar reads the bar before, not what the run before it left.
#[test]
fn a_function_called_again_on_a_bar_reads_the_same_past() {
    check(&[
        (
            "back(array<int> a) => a[1]\nfor i = 0 to 2\n    p = back(va)\n    if barstate.islast\n        out += s(p)",
            "[2 3 4][2 3 4][2 3 4]",
        ),
        (
            "back(array<int> a) => a[2]\nfor i = 0 to 1\n    p = back(va)\n    if barstate.islast\n        out += s(p)",
            "[1 2 3][1 2 3]",
        ),
        // The first run does not reach `b`, the second does.
        (
            "f(bool on) =>\n    string told = \"\"\n    if on\n        b = va\n        p = b[1]\n        told := na(p) ? \"-\" : s(p)\n    told\n\
             for i = 0 to 1\n    told = f(i == 1)\n    if barstate.islast\n        out += told\n\
             if barstate.islast\n    out += s(va[1])",
            "[2 3 4][2 3 4]",
        ),
        // On the first bar there is no bar before.
        (
            "back(array<int> a) => a[1]\nfor i = 0 to 1\n    p = back(va)\n    if bar_index == 0\n        out += str.tostring(na(p))",
            "truetrue",
        ),
    ]);
    let write = "f(bool on) =>\n    if on\n        b = va\n        p = b[1]\n        if not na(p)\n            p.push(-1)\n    0\n\
                 for i = 0 to 1\n    f(i == 1)";
    assert_eq!(
        out(write).err().as_deref(),
        Some("Cannot modify the elements of a historical array or any slices of that array.")
    );
}

#[test]
fn an_object_is_not_kept_as_it_was() {
    check(&[(
        "type P\n    int n = 0\nvar o = P.new()\no.n := bar_index\nvar list = array.new<P>()\n\
         if bar_index == 0\n    list.push(o)\nif bar_index == 5\n    list.push(P.new(50))\n\
         if barstate.islast\n    was = o[1]\n    first = list[1].get(0)\n    first.n += 100\n\
         \x20   out := str.tostring(was.n) + \" \" + str.tostring(list[1].size()) + \" \" + str.tostring(o.n)",
        "105 1 105",
    )]);
}

fn execute(session: &mut Session, candle: &Kline, phase: BarPhase) {
    session
        .execute(
            BarEvent {
                candle: candle.clone(),
                phase,
            },
            true,
            None,
        )
        .unwrap_or_else(|error| panic!("{error:?}"));
}

/// The past of a forming bar is that of the closed ones, on every tick of it.
#[test]
fn a_live_tick_reads_the_closed_bars() {
    let body = "p = bar_index > 1 ? va[1] : na\nvar array<int> kept = na\nif bar_index == 5\n    kept := va[1]\n\
                if bar_index == 6\n    kept.push(9)\n\
                if bar_index > 4\n    out := s(p) + s(va[2]) + s(va) + (na(kept) ? \"\" : s(kept))";
    let all = bars(8, MINUTE_MS);
    let (history, live) = all.split_at(5);
    let mut session = run_script(&source(body), history, false, |_| {});
    let expected = [
        "[2 3 4][1 2 3][3 4 5][2 3 4]",
        "[3 4 5][2 3 4][4 5 6][2 3 4 9]",
        "[4 5 6][3 4 5][5 6 7][2 3 4 9]",
    ];
    for (bar, expected) in live.iter().zip(expected) {
        for is_new in [true, false, false] {
            execute(&mut session, bar, BarPhase::RealtimeTick { is_new });
            assert_eq!(text(&session), expected);
        }
        execute(&mut session, bar, BarPhase::RealtimeClose { is_new: false });
        assert_eq!(text(&session), expected);
    }
}

#[test]
fn a_request_reads_its_own_past() {
    let body = "last3() =>\n    var own = array.new_int()\n    own.push(bar_index)\n    if own.size() > 3\n        own.shift()\n\
                \x20   bar_index > 0 ? own[1].sum() : 0\n\
                plot(last3())\nplot(request.security(syminfo.tickerid, \"1\", last3()))";
    let session = run_script(&source(body), &bars(40, MINUTE_MS), true, |_| {});
    let plots = session.output().plots;
    assert_eq!(plots[0].values, plots[1].values);
    assert_eq!(plots[0].values.last(), Some(&Some(111.0)), "36 + 37 + 38");
}

/// What a script only reads the last bar of does not pile up, and a list that never changes is
/// stored once however far back it is read.
#[test]
fn snapshots_are_freed_and_shared() {
    let count = |body: &str| {
        let session = run(body, &bars(2_000, MINUTE_MS)).expect("runs");
        session.working.arrays.len()
    };
    let one_back = count("p = va[1]\nplot(na(p) ? 0 : p.size())");
    assert!(one_back < 10, "{one_back} arrays for one bar back");
    let fixed = count(
        "var fixed = array.from(1, 2, 3)\nn = input.int(500)\np = fixed[n]\nplot(na(p) ? 0 : p.size())",
    );
    assert!(fixed < 10, "{fixed} arrays for a list that never changes");
}

/// A history of large lists keeps the newest ones, as many as fit.
#[test]
fn the_oldest_snapshots_of_a_large_history_are_forgotten() {
    let body = "p = va[1 + bar_index % 2]\nif bar_index > 1000\n    out := s(p)";
    let mut session = run(body, &bars(100, MINUTE_MS)).expect("runs");
    let state = &mut session.working;
    let sizes = |state: &crate::runtime::state::RuntimeState| -> Vec<Option<usize>> {
        state.histories["va"]
            .iter()
            .map(|value| match value {
                RuntimeValue::Ref(_, id) => state.arrays.get(id).map(|array| array.own().len()),
                _ => None,
            })
            .collect()
    };
    let before = sizes(state);
    // Three elements a bar: they fit.
    state.forget_oldest_snapshots("va", usize::MAX, 3 * LONGEST);
    assert_eq!(sizes(state), before);
    // Only what the program can read counts.
    state.forget_oldest_snapshots("va", 10, 30);
    assert_eq!(sizes(state), before);
    state.forget_oldest_snapshots("va", usize::MAX, 30);
    let after = sizes(state);
    assert_eq!(after[90..], before[90..]);
    assert!(after[..90].iter().all(Option::is_none), "{after:?}");
    // The newest stays however large it is.
    state.forget_oldest_snapshots("va", usize::MAX, 1);
    assert_eq!(sizes(state)[99], Some(3));
    assert!(sizes(state)[..99].iter().all(Option::is_none));
}

/// Every bar forgets what no longer fits, and a script that asks for it is told.
#[test]
fn a_script_cannot_take_a_forgotten_list_for_none() {
    let read = |list: &str, back: usize| {
        let program = compiler::compile(
            &source(&format!(
                "var ma = map.new<int, int>()\nma.put(bar_index, 1)\n\
                 if ma.size() > 3\n    ma.remove(bar_index - 3)\n\
                 p = {list}[bar_index < 50 ? 1 : {back}]"
            )),
            Limits::default(),
            &NoLibraries,
        );
        let mut error = None;
        let mut session = Session::new(
            program,
            HashMap::new(),
            Limits::default(),
            None,
            SymbolInfo::default(),
            None,
            None,
        );
        // Ten lists of three elements.
        session.reclaim.most_elements = 30;
        if let Err(RunError::Script(stopped)) = session.evaluate(&bars(100, MINUTE_MS)) {
            error = Some(stopped.message);
        }
        error
    };
    // An entry of a map takes the room of four elements.
    for (list, kept) in [("va", 10), ("ma", 2)] {
        assert_eq!(read(list, kept), None, "{list}");
        let told = read(list, kept + 1).expect("stops");
        let start = format!("What the collection held {} bars ago", kept + 1);
        assert!(told.starts_with(&start), "{told}");
    }
    // Two lists that are both read back share it.
    let program = compiler::compile(
        &source("vb = va.copy()\nback = bar_index < 50 ? 1 : 6\np = va[back]\nq = vb[back]"),
        Limits::default(),
        &NoLibraries,
    );
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    session.reclaim.most_elements = 30;
    let Err(RunError::Script(stopped)) = session.evaluate(&bars(100, MINUTE_MS)) else {
        panic!("two lists take twice the room of one");
    };
    assert!(
        stopped.message.contains("held 6 bars ago"),
        "{}",
        stopped.message
    );
    // An element is as large as the limit takes it to be.
    assert!(std::mem::size_of::<RuntimeValue>() <= 32);
}

/// TradingView's longest history buffer. A computed offset would otherwise keep every bar's list.
#[test]
fn a_collection_is_kept_for_the_longest_history_buffer() {
    let count = 2 * LONGEST;
    let read = |back: usize| {
        let body = format!(
            "p = va[bar_index == {} ? {back} : 1]\nif barstate.islast\n    out := s(p)",
            count - 1
        );
        run(&body, &bars(count, MINUTE_MS))
    };
    let session = read(LONGEST).expect("runs");
    assert_eq!(text(&session), "[4997 4998 4999]");
    // The list, a snapshot for each bar kept, the last bar's own and the copy that was read.
    assert_eq!(session.working.arrays.len(), LONGEST + 3);
    let told = read(LONGEST + 1).err().expect("stops");
    assert!(
        told.starts_with("The requested historical offset (5001)"),
        "{told}"
    );
    // Before there are so many bars it is `na`, as any history is.
    let early = "p = va[5001]\nout := str.tostring(na(p))";
    assert_eq!(out(early).as_deref(), Ok("true"));
}

/// A built-in drawing list's past is a collection too. Without the limit it was there or not by
/// whether a sweep had freed it yet.
#[test]
fn a_drawing_list_is_kept_no_longer_than_any_collection() {
    let body = format!(
        "if bar_index == 0\n    line.new(0, 0, 1, 1)\n\
         n = array.size(line.all[bar_index > {LONGEST} ? {LONGEST} + 1 : 0])"
    );
    let told = run(&body, &bars(LONGEST + 2, MINUTE_MS))
        .err()
        .expect("stops");
    assert!(
        told.starts_with("The requested historical offset (5001)"),
        "{told}"
    );
}

/// Against a record the script keeps itself: the text of every collection as each bar ended. Run
/// over a history and live ticks, each with another price, with a sweep after every bar.
#[test]
fn every_past_value_matches_what_the_script_recorded_as_the_bar_ended() {
    const SCRIPT: &str = "//@version=6
indicator(\"T\")
s(array<int> a) => str.tostring(array.size(a)) + \":\" + array.join(a, \" \")
sm(map<int, int> m) => s(m.keys()) + \"/\" + s(m.values())
sg(matrix<int> g) => str.tostring(g.rows()) + \"x\" + str.tostring(g.columns()) + \" \" + str.tostring(g.get(0, 0))
type Bag
    array<int> items
var rolled = array.new_int()
rolled.push(bar_index)
if rolled.size() > 3
    rolled.shift()
varip ticked = array.new_int()
ticked.push(int(close * 100) % 97)
if ticked.size() > 6
    ticked.shift()
fresh = array.from(bar_index, int(close * 100) % 89)
alias = bar_index % 3 == 0 ? rolled : ticked
part = rolled.slice(0, 1)
var fixed = array.from(7, 8)
var m = map.new<int, int>()
m.put(bar_index % 5, int(close * 10) % 11)
var g = matrix.new<int>(1, 1, 0)
g.set(0, 0, int(close * 100) % 13)
if bar_index % 7 == 6 and g.columns() < 4
    g.add_col()
var bag = Bag.new(array.new_int())
bag.items := rolled
var kept = array.new_int()
if bar_index % 6 == 2 and bar_index > 6
    kept := ticked[2]
if bar_index % 6 == 4
    kept.push(1000)
local(int back) =>
    var own = array.new_int()
    own.push(bar_index * 2)
    if own.size() > 4
        own.shift()
    mine = array.from(bar_index)
    o = back < bar_index + 1 ? own[back] : own
    n = back < bar_index + 1 ? mine[back] : mine
    s(own) + \"|\" + s(mine) + \"|\" + (back < bar_index + 1 ? s(o) + \"|\" + s(n) : \"\")
var names = array.from(\"rolled\", \"ticked\", \"fresh\", \"alias\", \"part\", \"fixed\", \"m\", \"g\", \"bag\", \"kept\", \"expr\", \"own\", \"mine\")
var log = array.new_string()
var bad = \"\"
n = bar_index % 4 + 1
k = input.int(2)
expr = (bar_index % 2 == 0 ? rolled : fresh)
now = array.from(s(rolled), s(ticked), s(fresh), s(alias), s(part), s(fixed), sm(m), sg(g), s(bag.items), s(kept), s(expr))
got = local(n)
had = str.split(got, \"|\")
now.push(had.get(0))
now.push(had.get(1))
rec(int back, int i) => log.get(log.size() - back * 13 + i)
check(int back, int i, string value) =>
    value == rec(back, i) ? \"\" : str.tostring(bar_index) + \" \" + names.get(i) + \"[\" + str.tostring(back) + \"] \" + value + \" not \" + rec(back, i) + \"; \"
if bar_index >= n
    bad += check(n, 0, s(rolled[n])) + check(n, 1, s(ticked[n])) + check(n, 2, s(fresh[n])) + check(n, 3, s(alias[n]))
    bad += check(n, 4, s(part[n])) + check(n, 5, s(fixed[n])) + check(n, 6, sm(m[n])) + check(n, 7, sg(g[n]))
    bad += check(n, 9, s(kept[n]))
    bad += check(n, 11, had.get(2)) + check(n, 12, had.get(3))
if bar_index >= k
    bad += check(k, 0, s(rolled[k])) + check(k, 1, s(ticked[k])) + check(k, 5, s(fixed[k]))
    held = expr[k]
    bad += check(k, 10, s(held))
for v in now
    log.push(v)
plot(str.length(bad))
";
    let program = compiler::compile(SCRIPT, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let all = bars(120, MINUTE_MS);
    let (history, live) = all.split_at(80);
    for eager in [false, true] {
        let mut session = run_script(SCRIPT, history, false, |session| {
            if eager {
                session.reclaim.collect_every_time();
            }
        });
        let bad = |session: &Session| match session.working.variables.get("bad") {
            Some(RuntimeValue::String(bad)) => bad.chars().take(600).collect::<String>(),
            other => panic!("{other:?}"),
        };
        assert_eq!(bad(&session), "", "history, eager={eager}");
        for bar in live {
            let mut tick = bar.clone();
            for step in 0..4 {
                tick.close = bar.close + f64::from(step) * 0.37;
                let phase = if step == 3 {
                    BarPhase::RealtimeClose { is_new: false }
                } else {
                    BarPhase::RealtimeTick { is_new: step == 0 }
                };
                execute(&mut session, &tick, phase);
                assert_eq!(bad(&session), "", "live, step {step}, eager={eager}");
            }
        }
    }
}

/// A `varip` keeps a past value across the ticks of its bar, where it stays read-only; from the next
/// bar on it can be written to (TradingView, 2026-12-24).
#[test]
fn a_past_value_a_varip_kept_is_read_only_until_its_bar_is_over() {
    const SCRIPT: &str = "//@version=6
indicator(\"T\")
var a = array.from(0)
a.set(0, bar_index)
varip array<int> kept = na
varip int at = na
if barstate.isrealtime
    if na(at)
        at := bar_index
        kept := a[1]
    else if close > 1000 or bar_index > at
        kept.push(9)
plot(na(kept) ? 0 : kept.size())
";
    let all = bars(8, MINUTE_MS);
    let (history, live) = all.split_at(5);
    let tick = |close: f64, is_new: bool| {
        let mut candle = live[0].clone();
        candle.close = close;
        (candle, BarPhase::RealtimeTick { is_new })
    };
    let mut session = run_script(SCRIPT, history, false, |_| {});
    let (candle, phase) = tick(1.0, true);
    execute(&mut session, &candle, phase);
    execute(
        &mut session,
        &candle,
        BarPhase::RealtimeClose { is_new: false },
    );
    execute(
        &mut session,
        &live[1],
        BarPhase::RealtimeTick { is_new: true },
    );
    assert_eq!(session.output().plots[0].values.last(), Some(&Some(2.0)));

    let mut session = run_script(SCRIPT, history, false, |_| {});
    execute(&mut session, &candle, phase);
    let (candle, phase) = tick(2000.0, false);
    let error = session
        .execute(BarEvent { candle, phase }, true, None)
        .expect_err("the same bar");
    assert!(format!("{error:?}").contains("PINE4047"), "{error:?}");
}
