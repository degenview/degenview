//! What a script may do with a loop's variable and a function's parameter, and with their names.
//! Each script was given to TradingView's v6 compiler (2026-12-25), which refuses the ones refused
//! here with these words.

use std::collections::HashMap;

use crate::compiler::program::{CompiledProgram, SymbolInfo};
use crate::compiler::{self, NoLibraries};
use crate::fixtures::bars;
use crate::runtime::session::Session;
use crate::runtime::value::RuntimeValue;
use crate::syntax::token::Limits;

fn compile(body: &str) -> CompiledProgram {
    let source = format!("//@version=6\nindicator(\"T\")\n{body}\nplot(close)");
    compiler::compile(&source, Limits::default(), &NoLibraries)
}

#[track_caller]
fn refused(body: &str, code: &str, message: &str) {
    let program = compile(body);
    let found: Vec<_> = (program.diagnostics.iter())
        .filter(|d| d.severity == crate::DiagnosticSeverity::Error)
        .map(|d| (d.code.as_str(), d.message.as_str()))
        .collect();
    assert_eq!(found, [(code, message)], "{body}");
}

#[track_caller]
fn gives(body: &str, name: &str, expected: RuntimeValue) {
    let program = compile(body);
    assert!(program.is_valid(), "{body}\n{:?}", program.diagnostics);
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
        .evaluate(&bars(3, 60_000))
        .unwrap_or_else(|error| panic!("{body}\n{error:?}"));
    assert_eq!(
        session.working.variables.get(name),
        Some(&expected),
        "{body}"
    );
}

use RuntimeValue::{Float, Int};

#[test]
fn a_parameter_cannot_be_assigned() {
    let message = "Function arguments cannot be mutable (\"p\").";
    for body in [
        "f(p) =>\n    p := p + 1\n    p\nx = f(close)",
        "f(p) =>\n    p += 1\n    p\nx = f(close)",
        "f(p) =>\n    if p > 1\n        p := 2\n    p\nx = f(close)",
        "f(p) =>\n    for i = 0 to 2\n        p := p + i\n    p\nx = f(close)",
        "method f(float p) =>\n    p := p + 1\n    p\nx = close.f()",
        "f(array<float> p) =>\n    p := array.new<float>(0)\n    p.size()\nx = f(array.new<float>(0))",
        "p = 1.0\nf(p) =>\n    p := p + 1\n    p\nx = f(close)",
    ] {
        refused(body, "CE10175", message);
    }
}

#[test]
fn what_a_parameter_holds_and_a_blocks_own_variable_can_be_assigned() {
    gives(
        "type T\n    float v\nf(T p) =>\n    p.v := 2.0\n    p.v\nx = f(T.new(1.0))",
        "x",
        Float(2.0),
    );
    gives(
        "f(p) =>\n    if p > 0\n        p = 3\n        p := p + 2\n        p\n    else\n        0\nx = f(1)",
        "x",
        Int(5),
    );
}

#[test]
fn a_loops_variable_cannot_be_assigned() {
    for (body, name) in [
        ("for i = 0 to 1\n    i := 3", "i"),
        ("for i = 0 to 1\n    i += 1", "i"),
        (
            "f(p) =>\n    for p = 0 to 2\n        p := 1\n    p\nx = f(close)",
            "p",
        ),
        (
            "for v in array.from(1.0)\n    for v = 0 to 1\n        v := 1",
            "v",
        ),
        ("for v in array.from(1.0)\n    v := 1.0", "v"),
    ] {
        refused(
            body,
            "PINE3075",
            &format!("Variable '{name}' cannot be mutable."),
        );
    }
}

#[test]
fn a_loops_variable_has_no_history() {
    for (body, name) in [
        ("for i = 0 to 1\n    label.new(bar_index, i[1])", "i"),
        ("for i = 0 to 1\n    label.new(bar_index, i[0])", "i"),
        (
            "for i = 0 to 1\n    label.new(bar_index, (close + i)[1])",
            "i",
        ),
        ("for i = 0 to 1\n    label.new(bar_index, (-i)[1])", "i"),
        (
            "for i = 0 to 1\n    label.new(bar_index, (i > 0 ? close : open)[1])",
            "i",
        ),
        (
            "for i = 0 to 1\n    label.new(bar_index, (close[i])[1])",
            "i",
        ),
        (
            "for i = 0 to 1\n    if close > open\n        label.new(bar_index, i[1])",
            "i",
        ),
        (
            "for i = 0 to 1\n    for j = 0 to 1\n        label.new(bar_index, i[1] + j)",
            "i",
        ),
        (
            "for i = 0 to 1\n    for j = i[1] to 3\n        label.new(bar_index, j)",
            "i",
        ),
        ("x = for i = 0 to 1\n    i[1]", "i"),
        (
            "f() =>\n    s = 0.0\n    for i = 0 to 1\n        s += i[1]\n    s\nx = f()",
            "i",
        ),
        (
            "i = close\nfor i = 0 to 1\n    label.new(bar_index, i[1])",
            "i",
        ),
        (
            "for x in array.from(1.0)\n    label.new(bar_index, x[1])",
            "x",
        ),
        (
            "for [i, x] in array.from(1.0)\n    label.new(bar_index, i[1])",
            "i",
        ),
        (
            "for [i, x] in array.from(1.0)\n    label.new(bar_index, x[1])",
            "x",
        ),
        (
            "i = 0\nfor [i, x] in array.from(1.0)\n    label.new(bar_index, i[1])",
            "i",
        ),
        (
            "for q in array.from(chart.point.now(close))\n    label.new(q[1])",
            "q",
        ),
        (
            "type T\n    float v\nfor q in array.from(T.new(1.0))\n    label.new(bar_index, (q[1]).v)",
            "q",
        ),
    ] {
        refused(
            body,
            "CE10070",
            &format!("Variable \"{name}\" doesn't have history values."),
        );
    }
}

#[test]
fn what_is_made_of_a_loops_variable_has_a_history() {
    for body in [
        "for i = 0 to 1\n    label.new(bar_index, close[i])",
        "for i = 0 to 1\n    j = i\n    label.new(bar_index, j[1])",
        "for i = 0 to 1\n    label.new(bar_index, nz(i)[1])",
        "type T\n    float v\nfor q in array.from(T.new(1.0))\n    label.new(bar_index, (q.v + 1)[1])",
        "for i = 0 to 1\n    label.new(bar_index, math.max(i, 1)[1])",
        "a = array.from(1.0, 2.0)\nfor i = 0 to 1\n    label.new(bar_index, a.get(i)[1])",
        "f(v) => v[1]\nfor i = 0 to 1\n    label.new(bar_index, f(i))",
        "f(v) => v\nfor i = 0 to 1\n    label.new(bar_index, f(i)[1])",
        "for i = 0 to 1\n    if true\n        i = 5.0\n        label.new(bar_index, i[1])",
        "for i = 0 to 1\n    i = i * 2\n    label.new(bar_index, i[1])",
        "f(i) =>\n    for i = 0 to 1\n        i\n    i[1]\nx = f(close)",
        "i = close\nfor [i, v] in array.from(1.0)\n    label.new(bar_index, v)\nx = i[1]",
    ] {
        let program = compile(body);
        assert!(program.is_valid(), "{body}\n{:?}", program.diagnostics);
    }
}

#[test]
fn a_loops_body_may_declare_the_name_of_its_variable() {
    // The loop counts on as if the body had named its own variable differently.
    gives("s = 0\nfor a = 0 to 2\n    a = 5\n    s += a", "s", Int(15));
    gives(
        "s = 0\nfor a = 0 to 2\n    a = a * 10\n    s += a",
        "s",
        Int(30),
    );
    gives(
        "s = 0.0\nfor a = 0 to 2\n    float a = a + 0.5\n    a := a * 2\n    s += a",
        "s",
        Float(9.0),
    );
    gives(
        "s = 0.0\nfor a in array.from(1.0, 2.0)\n    a = a + 1\n    s += a",
        "s",
        Float(5.0),
    );
    gives(
        "s = 0.0\nfor [i, a] in array.from(1.0, 2.0)\n    i = i + 1\n    a = a * i\n    s += a",
        "s",
        Float(5.0),
    );
    gives(
        "pair() => [7, 8]\ns = 0\nfor a = 0 to 1\n    [a, b] = pair()\n    s += a + b",
        "s",
        Int(30),
    );
}

#[test]
fn a_var_named_like_the_loops_variable_keeps_its_own_value() {
    // Three passes on each of three bars add 1 to it: the counter never gets into it.
    gives(
        "last = 0\nfor a = 5 to 7\n    var a = 100\n    a += 1\n    last := a",
        "last",
        Int(109),
    );
}

#[test]
fn a_name_is_still_declared_once_in_a_body() {
    for (body, name) in [
        ("for a = 0 to 1\n    a = 2\n    a = 3", "a"),
        ("f(a) =>\n    a = 2\n    a\nx = f(1)", "a"),
    ] {
        refused(
            body,
            "PINE3020",
            &format!("Variable '{name}' is already declared in this scope."),
        );
    }
}
