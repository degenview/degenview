//! A request inside a function computes its parameters and locals on the requested series, as
//! TradingView does (probed on a BTCUSDT 1D chart requesting "W": `h(bar_index)` with
//! `request.security(…, "W", x)` inside gives the weekly `bar_index`).

use super::lookahead::hourly;
use crate::fixtures::run_script;

const WEEKLY: &str = "request.security(syminfo.tickerid, \"240\",";

/// The last value of each plot of `body` over twelve hourly bars, three of the requested bars.
fn last(body: &str) -> Vec<Option<f64>> {
    let source = format!(
        "//@version=6\nindicator(\"T\")\ntype T\n    float v = 0\nread(T o) => o.v\n{body}"
    );
    let session = run_script(&source, &hourly(12), false, |_| {});
    session
        .output()
        .plots
        .iter()
        .map(|plot| plot.values.last().copied().flatten())
        .collect()
}

/// What `body` plots, expected in the requested series' bar numbers: the last one is 2.
fn check(body: &str, expected: &[f64]) {
    let expected: Vec<_> = expected.iter().copied().map(Some).collect();
    assert_eq!(last(&body.replace("W(", WEEKLY)), expected, "{body}");
}

#[test]
fn a_parameter_is_the_argument_on_the_requested_series() {
    check(
        "h(x) => W( x)\nplot(h(bar_index))\nplot(h(bar_index * 2))",
        &[2.0, 4.0],
    );
    // Through two functions, with an expression on the way and a label.
    check(
        "inner(b) => W( b)\nouter(a) => inner(b = a + 10)\nplot(outer(bar_index))",
        &[12.0],
    );
    check("h(x, y = bar_index) => W( x + y)\nplot(h(1))", &[3.0]);
    // Its history is the requested series' too.
    check("h(x) => W( x[1])\nplot(h(bar_index))", &[1.0]);
}

#[test]
fn a_functions_locals_are_computed_on_the_requested_series() {
    check(
        "g() =>\n    x = bar_index\n    float y = 0\n    y := x * 10\n    W( y)\nplot(g())",
        &[20.0],
    );
    check(
        "g() =>\n    var int n = 0\n    n += 1\n    W( n)\nplot(g())",
        &[3.0],
    );
    check(
        "g() =>\n    a = array.new_int()\n    for i = 0 to 1\n        a.push(bar_index)\n    W( a.sum())\nplot(g())",
        &[4.0],
    );
}

#[test]
fn an_object_handed_down_is_the_requested_series_own() {
    check(
        "f(T o) => read(o)\ng(T o) => W( f(o))\nvar T o = T.new(bar_index)\nplot(g(o))",
        &[0.0],
    );
    check(
        "g() =>\n    T l = T.new(bar_index)\n    W( read(l))\nplot(g())",
        &[2.0],
    );
    check(
        "method get(T this) => W( this.v)\nvar T o = T.new()\no.v := bar_index\nplot(o.get())",
        &[2.0],
    );
    check(
        "up(T t) =>\n    t.v := t.v + 1000\n    W( t.v)\nvar T o = T.new()\no.v := bar_index\nplot(up(o))\nplot(o.v)",
        &[1002.0, 1011.0],
    );
}

#[test]
fn a_local_of_the_block_around_a_call_is_computed_too() {
    check(
        "float p = 0\nif close > 0\n    w = bar_index\n    p := W( w)\nplot(p)",
        &[2.0],
    );
    check(
        "h(x) => W( x)\nfloat p = 0\nif close > 0\n    w = bar_index\n    p := h(w)\nplot(p)",
        &[2.0],
    );
}

/// The script of issue 1794, as its screenshot shows it: an object handed through two functions to
/// a request, which failed with "Field 'h' not found on this value".
#[test]
fn the_reported_script_runs() {
    let chart = hourly(600);
    let session = run_script(include_str!("issue_1794.pine"), &chart, true, |_| {});
    let sizes = &session.output().plots[0].values;
    assert_eq!(sizes.last().copied().flatten(), Some(1800.0));
}
