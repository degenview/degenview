//! `for`, `for ... in` and `while` used for their value, and the value of a block. Every expected
//! value was read from TradingView v6 (Pine logs, 2026-12-01).

use std::collections::HashMap;

use crate::pine::compiler::program::SymbolInfo;
use crate::pine::compiler::{self, NoLibraries};
use crate::pine::runtime::session::Session;
use crate::pine::runtime::value::RuntimeValue;
use crate::pine::syntax::token::Limits;
use crate::pine::tests::bench::bars;

/// Runs `body` over `count` bars and returns what its globals hold, as `str.tostring` would not
/// change them.
fn run(body: &str, count: usize) -> Session {
    let source = format!("//@version=6\nindicator(\"T\")\n{body}\nplot(close)");
    let program = compiler::compile(&source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{source}\n{:?}", program.diagnostics);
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
        .evaluate(&bars(count, 60_000))
        .unwrap_or_else(|error| panic!("{source}\n{error:?}"));
    session
}

#[track_caller]
fn gives(body: &str, expected: &[(&str, RuntimeValue)]) {
    let session = run(body, 3);
    for (name, value) in expected {
        assert_eq!(
            session.working.variables.get(*name),
            Some(value),
            "{name} in\n{body}"
        );
    }
}

use RuntimeValue::{Int, Na};

#[test]
fn a_loop_gives_what_its_last_pass_ends_in() {
    gives(
        "a = for i = 0 to 3\n    i * 10\n\
         l = for i = 0 to 2\n    z = i * 2\n\
         var int acc = 0\nacc := 0\n\
         m = for i = 0 to 3\n    acc += i\n\
         o = for i = 0 to 2\n    for q = 0 to i\n        q + 100 * i",
        &[
            ("a", Int(30)),
            ("l", Int(4)),
            ("m", Int(6)),
            ("o", Int(202)),
        ],
    );
    gives(
        "h = for [k, v] in array.from(5, 6, 7)\n    k * 100 + v\n\
         p = map.new<string, int>()\np.put(\"x\", 1)\np.put(\"y\", 2)\n\
         g = for [key, val] in p\n    key + str.tostring(val)\n\
         d = if false\n    1\nelse\n    for i = 0 to 2\n        i + 40",
        &[
            ("h", Int(207)),
            ("g", RuntimeValue::String("y2".into())),
            ("d", Int(42)),
        ],
    );
}

#[test]
fn a_pass_cut_by_break_or_continue_gives_nothing() {
    gives(
        "b = for i = 0 to 5\n    if i == 3\n        break\n    i * 10\n\
         c = for i = 0 to 3\n    if i == 3\n        continue\n    i * 10\n\
         d = for i = 0 to 3\n    if true\n        continue\n    i * 10\n\
         e = for i = 0 to 3\n    if true\n        break\n    i * 10\n\
         o = for i = 0 to 3\n    v = i * 10\n    if i == 3\n        continue\n    v\n\
         m = for i = 0 to 3\n    for q = 0 to 3\n        if q == 2\n            break\n        q + 100 * i\n\
         var int w = 0\nw := 0\n\
         u = while w < 4\n    w += 1\n    if w == 4\n        continue\n    w * 10",
        &[
            ("b", Int(20)),
            ("c", Int(20)),
            ("d", Na),
            ("e", Na),
            ("o", Int(20)),
            ("m", Int(301)),
            ("u", Int(30)),
        ],
    );
    // A function ending in a loop returns the same.
    gives(
        "h(n) =>\n    for i = 0 to n\n        if i == 3\n            break\n        i * 10\nj = h(5)",
        &[("j", Int(20))],
    );
}

#[test]
fn a_loop_of_no_passes_gives_na() {
    // `false` where the loop is a bool, as on TradingView.
    gives(
        "f = while false\n    1\n\
         g = for v in array.new_int()\n    v\n\
         [q1, q2] = while false\n    [1, 2]\n\
         found = for i = 0 to 2\n    if i == 9\n        true\n\
         r = 0\nif not found\n    r := 1",
        &[
            ("f", Na),
            ("g", Na),
            ("q1", Na),
            ("q2", Na),
            ("found", RuntimeValue::Bool(false)),
            ("r", Int(1)),
        ],
    );
}

#[test]
fn a_finished_pass_that_ends_in_nothing_gives_na_whatever_came_before() {
    gives(
        "n = for i = 0 to 3\n    if i < 2\n        i * 10\n\
         k = for i = 0 to 3\n    switch\n        i < 2 => i * 10\n\
         p = for i = 0 to 3\n    if i == 3\n        i * 10\n        break\n    i\n\
         q = for i = 0 to 3\n    if i > 0\n        if i == 3\n            break\n    i * 10",
        &[("n", Na), ("k", Na), ("p", Int(2)), ("q", Int(20))],
    );
}

#[test]
fn a_block_whose_last_line_gives_nothing_gives_nothing() {
    gives(
        "a = for i = 0 to 2\n    v = i + 7\n    if false\n        v\n\
         b = if true\n    v = 5\n    if false\n        1\n\
         h() =>\n    v = 5\n    if false\n        1\n\
         c = h()\n\
         k() =>\n    v = 5\n    while false\n        1\n\
         d = k()",
        &[("a", Na), ("b", Na), ("c", Na), ("d", Na)],
    );
}

#[test]
fn a_field_reassignment_gives_what_it_stored() {
    gives(
        "type S\n    int x = 0\n\
         var S s = S.new()\n\
         f1() =>\n    s.x := 5\n\
         a = f1()\n\
         f2() =>\n    t = 1\n    s.x := 7\n\
         b = f2()\n\
         s.x := 10\n\
         f3() =>\n    s.x += 2\n\
         c = f3()\n\
         d = if true\n    s.x := 20\n\
         s.x := 0\n\
         e = for i = 0 to 3\n    s.x += i",
        &[
            ("a", Int(5)),
            ("b", Int(7)),
            ("c", Int(12)),
            ("d", Int(20)),
            ("e", Int(6)),
        ],
    );
}

#[test]
fn a_loop_value_may_be_reassigned_compounded_and_a_tuple() {
    gives(
        "var int g = 0\ng := for i = 0 to 2\n    i + 20\n\
         var int c = 100\nc := 100\nc += for i = 0 to 2\n    i + 1\n\
         [p1, p2] = for i = 0 to 2\n    [i, i * 2]\n\
         float n = for i = 0 to 2\n    i",
        &[
            ("g", Int(22)),
            ("c", Int(103)),
            ("p1", Int(2)),
            ("p2", Int(4)),
        ],
    );
}

#[test]
fn what_a_loop_value_changes_and_calls_is_seen_like_in_a_loop_statement() {
    // A name reassigned inside the value block varies from bar to bar.
    gives(
        "var int total = 0\nx = for i = 0 to 1\n    total += 1\n    total",
        &[("total", Int(6)), ("x", Int(6))],
    );
    // A lazy history of a call runs in a loop value as in a loop statement.
    let statement = run(
        "var float y = na\nc = bar_index % 2 == 1\nfor i = 0 to 0\n    y := c ? ta.sma(close, 2)[1] : -1.0",
        6,
    );
    let value = run(
        "c = bar_index % 2 == 1\ny = for i = 0 to 0\n    c ? ta.sma(close, 2)[1] : -1.0",
        6,
    );
    assert_eq!(
        statement.working.variables.get("y"),
        value.working.variables.get("y")
    );
    assert_ne!(value.working.variables.get("y"), Some(&Na));
}

#[test]
fn a_loop_value_header_calls_like_a_loop_statement_header() {
    let before = "h() => ta.highest(bar_index, 3)\nc = bar_index % 2 == 1\n";
    let last = |body: &str| {
        let session = run(&format!("{before}{body}"), 6);
        session
            .working
            .variables
            .get("y")
            .and_then(RuntimeValue::number)
    };
    // A builtin and a script function, in each part of a header.
    for (call, own) in [("ta.highest(bar_index, 3)", false), ("h()", true)] {
        let lazy = format!("(c ? {call}[1] : 0)");
        for header in [
            format!("i = 0 to {lazy}"),
            format!("i = {lazy} to 9"),
            format!("i = 0 to 9 by 1 + nz({lazy})"),
            format!("i in array.from({lazy})"),
        ] {
            let statement = last(&format!("var y = 0.0\nfor {header}\n    y := i"));
            assert!(statement.is_some(), "{header}");
            let value = last(&format!("y = for {header}\n    i"));
            assert_eq!(value, statement, "{header}");
            // As a line of a block that is itself a value, a script function stays where it is,
            // as one in an `if` condition there does.
            if !own {
                let nested = last(&format!("y = if true\n    for {header}\n        i"));
                assert_eq!(nested, statement, "{header}");
            }
        }
    }
}

#[test]
fn the_body_of_a_loop_used_as_a_value_is_checked_like_any_block() {
    let source = |body: &str| format!("//@version=6\nindicator(\"T\")\n{body}\nplot(close)");
    let codes = |body: &str| -> Vec<String> {
        compiler::compile(&source(body), Limits::default(), &NoLibraries)
            .diagnostics
            .into_iter()
            .map(|diagnostic| diagnostic.code)
            .collect()
    };
    assert_eq!(codes("x = for range = 0 to 1\n    range"), ["CE10150"]);
    assert_eq!(
        codes("x = while false\n    text = 1\n    text"),
        ["CE10150"]
    );
    // `break` belongs to the loop, whether or not the loop is a value.
    assert!(codes("x = for i = 0 to 3\n    if i > 2\n        break\n    i").is_empty());
}

#[test]
fn a_value_alone_on_a_line_is_refused_at_global_scope_only() {
    // TradingView, 2026-12-01.
    let codes = |body: &str| -> Vec<String> {
        let source = format!("//@version=6\nindicator(\"T\")\n{body}\nplot(close)");
        compiler::compile(&source, Limits::default(), &NoLibraries)
            .diagnostics
            .into_iter()
            .map(|diagnostic| diagnostic.code)
            .collect()
    };
    assert_eq!(codes("close"), ["PINE3048"]);
    for body in [
        "x = 0\nif true\n    close\n    x := 1",
        "f() =>\n    1\n    2\nplot(f())",
        "for i = 0 to 3\n    if i == 3\n        i * 10\n        break",
        "x = for i = 0 to 3\n    i * 10\n    i",
        "x = if true\n    close\n    1",
    ] {
        assert!(codes(body).is_empty(), "{body}: {:?}", codes(body));
    }
}

#[test]
fn the_collection_calls_that_give_a_value_give_it_as_a_last_line_too() {
    // TradingView, 2026-12-01: of the calls that change a collection, a drawing, a table or a
    // strategy only these (and `concat`, `map.remove`) give one; the rest cannot be assigned.
    gives(
        "m = map.new<string, int>()\na = m.put(\"a\", 1)\nb = m.put(\"a\", 2)\nc = map.put(m, \"a\", 3)\n\
         x = matrix.new<int>(2, 2, 0)\nx.set(0, 0, 1)\nx.set(0, 1, 2)\nx.set(1, 0, 3)\nx.set(1, 1, 4)\n\
         r = matrix.remove_row(x, 0)\nk = x.remove_col(0)\n\
         r0 = r.get(0)\nr1 = r.get(1)\nk0 = k.get(0)\nks = k.size()\n\
         y = matrix.new<int>(1, 1, 7)\nz = matrix.new<int>(1, 1, 8)\nj = matrix.concat(y, z)\nj.set(0, 0, 9)\n\
         jr = j.rows()\ny00 = y.get(0, 0)\n\
         f() =>\n    m.put(\"b\", 5)\n    m.put(\"b\", 6)\n\
         d = f()",
        &[
            ("a", Na),
            ("b", Int(1)),
            ("c", Int(2)),
            ("r0", Int(1)),
            ("r1", Int(2)),
            ("k0", Int(3)),
            ("ks", Int(1)),
            ("jr", Int(2)),
            ("y00", Int(9)),
            ("d", Int(5)),
        ],
    );
}

#[test]
fn break_and_continue_leave_a_value_structure_for_its_loop() {
    // Every number was read from TradingView v6. The statement they cut short does not happen: `c`
    // keeps what the pass before stored.
    gives(
        "a = 0\nfor i = 0 to 5\n    v = if true\n        if i == 3\n            break\n        i\n    a += v\n\
         b = 0\nfor i = 0 to 5\n    v = if true\n        if i == 3\n            continue\n        i\n    b += v\n\
         c = 100\nfor i = 0 to 5\n    c := if true\n        if i == 3\n            break\n        i\n\
         d = 0\nfor i = 0 to 5\n    v = if true\n        if i == 3\n            d += 1000\n            break\n        d += 100\n        i\n    d += v\n\
         e = for i = 0 to 5\n    v = if true\n        if i == 3\n            break\n        i\n    v * 10\n\
         f = for i = 0 to 5\n    v = if true\n        if i == 3\n            continue\n        i\n    v * 10\n\
         g = 0\nfor i = 0 to 5\n    v = switch\n        i >= 0 =>\n            if i == 3\n                break\n            i\n    g += v\n\
         j = 0\nfor i = 0 to 5\n    v = if i == 3\n        break\n        i\n    j += 1\n\
         k = 0\nfor i = 0 to 5\n    [p, q] = if true\n        if i == 3\n            break\n        [i, i]\n    k += p",
        &[
            ("a", Int(3)),
            ("b", Int(12)),
            ("c", Int(2)),
            ("d", Int(1303)),
            ("e", Int(20)),
            ("f", Int(50)),
            ("g", Int(3)),
            ("j", Int(3)),
            ("k", Int(3)),
        ],
    );
}

#[test]
fn a_loop_of_any_kind_takes_the_flow_out_of_a_value_inside_it() {
    gives(
        "var int n = 0\nn := 0\nw = 0\nwhile w < 5\n    w += 1\n    v = if true\n        if w == 3\n            continue\n        w\n    n += v\n\
         m = 0\nfor x in array.from(1, 2, 3, 4)\n    v = if true\n        if x == 3\n            break\n        x\n    m += v\n\
         h(top) =>\n    sum = 0\n    for i = 0 to top\n        sum += 1 + if true\n            if i == 3\n                break\n            i\n    sum\n\
         s = h(5)\n\
         o = 0\nfor i = 0 to 2\n    for q = 0 to 5\n        v = if true\n            u = if true\n                if q == 2\n                    break\n                q\n            u\n        o += v\n    o += 100",
        &[
            ("n", Int(12)),
            ("m", Int(3)),
            ("s", Int(6)),
            ("o", Int(303)),
        ],
    );
}

#[test]
fn a_function_declared_in_a_value_block_is_misplaced() {
    for body in [
        "x = for i = 0 to 1\n    g() => 1\n    i",
        "x = if true\n    g() => 1\n    1",
        "for i = 0 to 1\n    x = switch\n        true =>\n            g() => 1\n            1",
    ] {
        let source = format!("//@version=6\nindicator(\"T\")\n{body}\nplot(close)");
        let codes: Vec<String> = compiler::compile(&source, Limits::default(), &NoLibraries)
            .diagnostics
            .into_iter()
            .map(|diagnostic| diagnostic.code)
            .collect();
        assert!(
            codes.iter().any(|code| code == "PINE3061"),
            "{body}: {codes:?}"
        );
    }
}

#[test]
fn a_request_computes_and_survives_a_break_in_a_value() {
    // TradingView, 2026-12-01: through a function, through a global computed on the requested
    // series, and a request in a loop the `break` leaves. The higher timeframe makes the request
    // run on its own series.
    gives(
        "f() =>\n    s = 0\n    for i = 0 to 5\n        v = if true\n            if i == 3\n                break\n            i\n        s += v\n    s\n\
         total = 0\nfor i = 0 to 5\n    v = if true\n        if i == 3\n            continue\n        i\n    total += v\n\
         a = request.security(syminfo.tickerid, \"3\", f())\n\
         b = request.security(syminfo.tickerid, \"3\", total)\n\
         c = 0\nfor i = 0 to 5\n    v = if true\n        if i == 3\n            break\n        request.security(syminfo.tickerid, \"3\", 10)\n    c += v",
        &[("a", Int(3)), ("b", Int(12)), ("c", Int(30))],
    );
    // A block cannot be written inside a call's parentheses, here as on TradingView, so a `break`
    // never sits in a request's own argument.
    let source = "//@version=6\nindicator(\"T\")\nfor i = 0 to 1\n    x = request.security(syminfo.tickerid, \"3\", if true\n        if i == 1\n            break\n        close)\nplot(close)";
    let program = compiler::compile(source, Limits::default(), &NoLibraries);
    assert!(!program.is_valid(), "{:?}", program.diagnostics);
}

#[test]
fn a_var_initialized_by_a_loop_takes_its_first_pass_only() {
    // TradingView, 2026-12-01: the counters are how many passes it ran over all its bars.
    gives(
        "var int ta = 0\nvar a = for i = 0 to 2\n    ta += 1\n    i + 7\n\
         var int tc = 0\nvar int w = 0\nvar c = while w < 3\n    w += 1\n    tc += 1\n    w * 10\n\
         var int td = 0\nvar d = for x in array.from(5, 6, 7)\n    td += 1\n    x\n\
         var int te = 0\nvar e = if true\n    for i = 0 to 2\n        te += 1\n        i + 7\n\
         var int th = 0\nvar h = for i = 0 to 2\n    for j = 0 to 2\n        th += 1\n    i * 10 + th\n\
         var array<int> tj = array.from(0)\nf() =>\n    var v = for i = 0 to 2\n        tj.set(0, tj.get(0) + 1)\n        i + 7\n    v\njv = f()\njn = tj.get(0)\n\
         var int tl = 0\nvar l = for i = 0 to 2\n    tl += 1\n    if i == 0\n        continue\n    i + 7\n\
         varip int tp = 0\nvarip p = for i = 0 to 2\n    tp += 1\n    i + 7\n\
         var int tq = 0\nvar int q = 0\nq := for i = 0 to 2\n    tq += 1\n    i + 7",
        &[
            ("a", Int(7)),
            ("ta", Int(1)),
            ("c", Int(10)),
            ("tc", Int(1)),
            ("w", Int(1)),
            ("d", Int(5)),
            ("td", Int(1)),
            ("e", Int(9)),
            ("te", Int(3)),
            ("h", Int(3)),
            ("th", Int(3)),
            ("jv", Int(7)),
            ("jn", Int(1)),
            ("l", Int(8)),
            ("tl", Int(2)),
            ("p", Int(7)),
            ("tp", Int(1)),
            ("q", Int(9)),
            ("tq", Int(9)),
        ],
    );
}

#[test]
fn a_var_no_pass_has_filled_runs_its_loop_again() {
    // TradingView, 2026-12-01. Only a pass that reaches the end of the body fills the variable,
    // with a value or without one.
    let session = run(
        "var int t1 = 0\nvar a = for i = 0 to 2\n    t1 += 1\n    if true\n        continue\n    i\n\
         var int t2 = 0\nvar b = for i = 0 to 2\n    t2 += 1\n    if true\n        break\n    i\n\
         var int t3 = 0\nvar int w = 0\nvar c = while bar_index > 5 and w < 3\n    w += 1\n    t3 += 1\n    bar_index\n\
         var int t4 = 0\nvar d = for i = 0 to 2\n    t4 += 1\n    if i == 2\n        i + 7\n\
         var int t5 = 0\nvar e = for i = 0 to 2\n    t5 += 1\n    if bar_index < 3\n        break\n    i + 7\n\
         var int t6 = 0\nvar f = for i = 0 to 2\n    t6 += 1\n    if bar_index < 3\n        continue\n    bar_index * 10 + i",
        10,
    );
    for (name, value) in [
        ("a", Na),
        ("t1", Int(30)),
        ("b", Na),
        ("t2", Int(10)),
        ("c", Int(6)),
        ("t3", Int(1)),
        ("d", Na),
        ("t4", Int(1)),
        ("e", Int(7)),
        ("t5", Int(4)),
        ("f", Int(30)),
        ("t6", Int(10)),
    ] {
        assert_eq!(session.working.variables.get(name), Some(&value), "{name}");
    }
}

#[test]
fn a_bool_with_no_value_is_false() {
    // TradingView, 2026-12-01: v6 has no `na` bool. The int beside one in a tuple stays `na`.
    let no = || RuntimeValue::Bool(false);
    gives(
        "a = if close < 0\n    true\n\
         b = switch\n    close < 0 => true\n\
         c = while close < 0\n    true\n\
         d = for i = 0 to 2\n    if i == 9\n        true\n\
         e = for v in array.new_bool()\n    v\n\
         f() =>\n    if close < 0\n        true\ng = f()\n\
         h = if true\n    if close < 0\n        true\n\
         [p, q] = if close < 0\n    [true, 1]\n\
         k = for i = 0 to 3\n    if true\n        break\n    true\n\
         var bool y = for i = 0 to 2\n    if true\n        continue\n    true\n\
         t() =>\n    if close < 0\n        [close > 0, 2]\n[r, s] = t()\n\
         outer() => inner()\ninner() =>\n    if close < 0\n        close > open\nz = outer()\n\
         m = map.new<int, bool>()\nn = if close < 0\n    m.contains(1)\n\
         u = if close < 0\n    barstate.isfirst",
        &[
            ("a", no()),
            ("b", no()),
            ("c", no()),
            ("d", no()),
            ("e", no()),
            ("g", no()),
            ("h", no()),
            ("p", no()),
            ("q", Na),
            ("k", no()),
            ("y", no()),
            ("r", no()),
            ("s", Na),
            ("z", no()),
            ("n", no()),
            ("u", no()),
        ],
    );
}

#[test]
fn the_other_places_a_bool_has_no_value_give_false() {
    // TradingView, 2026-12-01: a new bool array, a key a bool map lacks and a bool field nothing
    // set. One bar, so the history read is of a bar that never was.
    let session = run(
        "z = (close > 0)[1]\nup = close > 0\ny = up[1]\nn = close[1]\n\
         arr = array.new_bool(1)\nr = arr.get(0)\ng = array.new<bool>(1).get(0)\n\
         mp = map.new<int, bool>()\ns = mp.get(1)\nd = mp.remove(1)\np = mp.put(1, true)\n\
         type T\n    bool flag\n    int count\nt = T.new()\ntf = t.flag\ntc = t.count",
        1,
    );
    let no = RuntimeValue::Bool(false);
    for name in ["z", "y", "r", "g", "s", "d", "p", "tf"] {
        assert_eq!(session.working.variables.get(name), Some(&no), "{name}");
    }
    // A field of an object that is not there has no history to read, and still does not fail.
    gives(
        "type Z\n    float top\nZ z = na\nbefore = z.top[1]",
        &[("before", Na)],
    );
    for name in ["n", "tc"] {
        assert_eq!(session.working.variables.get(name), Some(&Na), "{name}");
    }
}

#[test]
fn builtins_over_a_bool_give_false_where_they_have_nothing() {
    // TradingView, 2026-12-01. `up` is true on bars 0, 3, 6.
    let session = |count| {
        run(
            "up = bar_index % 3 == 0\nc1 = ta.change(up)\nc2 = ta.change(up, 2)\n\
             vw = ta.valuewhen(bar_index % 2 == 0, up, 1)\n\
             q = ta.valuewhen(false, close > open, 0)\nv = ta.valuewhen(false, close, 0)\n\
             s = request.security(syminfo.tickerid, \"60\", close > 0)\n\
             sf = request.security(syminfo.tickerid, \"60\", close)\n\
             [t, u] = request.security(syminfo.tickerid, \"60\", [close > 0, close])\n\
             sw = if close < 0\n    request.security(syminfo.tickerid, \"60\", close > 0)\n\
             bool typed = ta.change(up)",
            count,
        )
    };
    let yes = RuntimeValue::Bool(true);
    let no = RuntimeValue::Bool(false);
    for (count, c1, c2, vw) in [
        (1, &no, &no, &no),
        (2, &yes, &no, &no),
        (3, &no, &yes, &yes),
        (4, &yes, &yes, &yes),
        (5, &yes, &no, &no),
        (6, &no, &yes, &no),
        (7, &yes, &yes, &no),
    ] {
        let session = session(count);
        let get = |name: &str| session.working.variables.get(name);
        assert_eq!(
            (get("c1"), get("c2"), get("vw")),
            (Some(c1), Some(c2), Some(vw)),
            "{count} bars"
        );
        for name in ["q", "s", "t", "sw"] {
            assert_eq!(get(name), Some(&no), "{name}, {count} bars");
        }
        for name in ["v", "sf", "u"] {
            assert_eq!(get(name), Some(&Na), "{name}, {count} bars");
        }
    }
}

#[test]
fn a_reassignment_fills_a_var_its_loop_has_not() {
    // TradingView, 2026-12-01: no pass can finish before bar 10; bar 3 reassigns, `na` too.
    let declare = |counter: &str, declaration: &str| {
        format!(
            "var int {counter} = 0\n{declaration} = for i = 0 to 0\n    {counter} += 1\n    \
             if bar_index < 10\n        break\n    100 + bar_index\n"
        )
    };
    let session = run(
        &format!(
            "{}if bar_index == 3\n    a := 5\n{}if bar_index == 3\n    b := 5\n\
             {}if bar_index == 3\n    c := na\n\
             var array<int> passes = array.from(0)\n\
             f() =>\n    var v = for i = 0 to 0\n        passes.set(0, passes.get(0) + 1)\n        \
             if bar_index < 10\n            break\n        100\n    \
             if bar_index == 3\n        v := 7\n    v\n\
             d = f()\nn = passes.get(0)",
            declare("t1", "var a"),
            declare("t2", "varip b"),
            declare("t3", "var c"),
        ),
        13,
    );
    for (name, value) in [
        ("a", Int(5)),
        ("t1", Int(4)),
        ("b", Int(5)),
        ("t2", Int(4)),
        ("c", Na),
        ("t3", Int(4)),
        ("d", Int(7)),
        ("n", Int(4)),
    ] {
        assert_eq!(session.working.variables.get(name), Some(&value), "{name}");
    }
}

#[test]
fn a_chart_flag_is_fixed_for_a_run_and_a_bar_flag_is_not() {
    let codes = |body: &str| -> Vec<String> {
        let source = format!("//@version=6\nindicator(\"T\")\n{body}\nplot(close)");
        compiler::compile(&source, Limits::default(), &NoLibraries)
            .diagnostics
            .into_iter()
            .map(|diagnostic| diagnostic.code)
            .collect()
    };
    for body in [
        "simple bool d = timeframe.isdaily",
        "simple int len = timeframe.isintraday ? 20 : 50",
        "simple bool c = chart.is_standard",
    ] {
        assert!(codes(body).is_empty(), "{body}: {:?}", codes(body));
    }
    for body in [
        "simple bool s = session.ismarket",
        "simple bool l = barstate.islast",
    ] {
        assert_eq!(codes(body), ["PINE3031"], "{body}");
    }
}

#[test]
fn a_source_given_by_label_in_any_order_is_the_one_that_types_the_result() {
    // Both compile on TradingView: the first gives a float, the second a bool.
    gives(
        "x = ta.valuewhen(source = close, condition = close > open, occurrence = 0)\n\
         y = x + 1\n\
         up = close > open\n\
         bool b = ta.change(length = 1, source = up)\n\
         bool v = ta.valuewhen(occurrence = 0, source = up, condition = false)",
        &[("v", RuntimeValue::Bool(false))],
    );
}

#[test]
fn a_field_reassignment_and_a_bool_matrix_read_false_where_they_have_nothing() {
    // TradingView, 2026-12-01. Cells added without values are `false` too.
    let no = || RuntimeValue::Bool(false);
    gives(
        "type T\n    bool f\nT t = T.new()\n\
         y = if close > 0\n    t.f := true\n\
         z = if close < 0\n    t.f := true\n\
         set() =>\n    if close < 0\n        t.f := true\nfz = set()\n\
         m = matrix.new<bool>(1, 1, true)\nw = if close < 0\n    m.get(0, 0)\n\
         g() =>\n    if close < 0\n        matrix.get(m, 0, 0)\nv = g()\n\
         u = matrix.new<bool>(1, 1).get(0, 0)\n\
         n = matrix.new<bool>(1, 2, true)\nn.add_row()\nn.add_col()\n\
         a = n.get(1, 0)\nb = n.get(0, 2)\n\
         e = matrix.new<bool>()\ne.add_row(0, array.from(true))\ne.add_row()\nc = e.get(1, 0)\n\
         r = if close < 0\n    n.row(0).get(0)\n\
         k = matrix.new<int>(1, 1).get(0, 0)",
        &[
            ("y", RuntimeValue::Bool(true)),
            ("z", no()),
            ("fz", no()),
            ("w", no()),
            ("v", no()),
            ("u", no()),
            ("a", no()),
            ("b", no()),
            ("c", no()),
            ("r", no()),
            ("k", Na),
        ],
    );
}

#[test]
fn a_bool_through_an_untyped_parameter_reads_false_where_nothing_is_given() {
    // TradingView, 2026-12-01: the argument's type decides, per call.
    let no = || RuntimeValue::Bool(false);
    gives(
        "h(x) =>\n    if close < 0\n        x\n\
         a = h(true)\nb = h(1.5)\nc = h(na(close) ? 1.0 : 2.0)\n\
         h2(x) =>\n    r = if close < 0\n        x\n    r\n\
         d = h2(true)\ne = h2(2.5)\n\
         h3(x) =>\n    y = x\n    if close < 0\n        y\n\
         f = h3(true)\ng = h3(3)\n\
         h4(x, y) =>\n    switch\n        close < 0 => x\n        close < -1 => y\n\
         k = h4(true, false)\nl = h4(\"s\", \"t\")\n\
         n = if close < 0\n    h(true)\nq = if close < 0\n    h(1.5)",
        &[
            ("a", no()),
            ("b", Na),
            ("c", Na),
            ("d", no()),
            ("e", Na),
            ("f", no()),
            ("g", Na),
            ("k", no()),
            ("l", Na),
            ("n", no()),
            ("q", Na),
        ],
    );
}

#[test]
fn a_method_reads_its_bool_arguments_one_place_after_the_receiver() {
    // The receiver is the method's first parameter: `b.m(true)` hands `true` to `y`, the second.
    // Counted from the written arguments, a bool for `y` read as na and a bool for the receiver
    // took the place of the parameter after it.
    let no = || RuntimeValue::Bool(false);
    gives(
        "method m(bool x, y) =>\n    if close < 0\n        y\n\
         b = close > open\n\
         r1 = if close < 0\n    b.m(true)\n\
         r2 = if close < 0\n    b.m(1.5)\n\
         r3 = if close < 0\n    (close > open).m(true)\n\
         method k(bool x, y, c) =>\n    if c\n        y\n\
         u = if close < 0\n    x = true\n    x.k(2.5, false)\n\
         w = if close < 0\n    x = true\n    x.k(false, false)",
        &[
            ("r1", no()),
            ("r2", Na),
            ("r3", no()),
            ("u", Na),
            ("w", no()),
        ],
    );
}

#[test]
fn a_comparison_and_or_not_give_a_bool_also_of_what_is_not_known() {
    // Whatever the operands are, they are a bool: an empty last line of one reads false.
    let no = || RuntimeValue::Bool(false);
    gives(
        "gt(x, y) =>\n    if close < 0\n        x > y\n\
         eq(x, y) =>\n    if close < 0\n        x == y\n\
         both(x, y) =>\n    if close < 0\n        x and y\n\
         either(x, y) =>\n    if close < 0\n        x or y\n\
         neg(x) =>\n    if close < 0\n        not x\n\
         a = gt(1, 2)\nb = eq(\"s\", \"t\")\nc = both(true, false)\nd = either(false, true)\n\
         e = neg(true)",
        &[
            ("a", no()),
            ("b", no()),
            ("c", no()),
            ("d", no()),
            ("e", no()),
        ],
    );
}
