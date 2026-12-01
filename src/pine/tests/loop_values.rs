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
    // TradingView gives `false` where the loop's type is bool. Here it is `na`, which a condition
    // reads as false, as it does for an `if` with no value.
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
            ("found", Na),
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
