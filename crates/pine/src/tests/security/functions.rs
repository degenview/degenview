//! A request inside a function computes its parameters and locals on the requested series, as
//! TradingView does (probed on a BTCUSDT 1D chart requesting "W": `h(bar_index)` with
//! `request.security(…, "W", x)` inside gives the weekly `bar_index`).

use super::lookahead::hourly;
use crate::compiler::program::{BarEvent, BarPhase};
use crate::compiler::{self, LibraryResolver};
use crate::fixtures::{MINUTE_MS, bars, limits, run_script, symbol};
use crate::runtime::session::Session;
use crate::runtime::support::{SecurityDataProvider, SecurityKey};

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
fn a_local_computed_from_a_parameter_is_computed_there_too() {
    check(
        "h(x) =>\n    y = x * 10\n    z = y + x\n    W( z)\nplot(h(bar_index))",
        &[22.0],
    );
    check(
        "add(a) => a + 1\nh(x) =>\n    y = add(x)\n    W( add(y))\nplot(h(bar_index))",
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

/// Where the type checker settles on no one definition, each that may run has its slice.
#[test]
fn a_call_settled_only_when_it_runs_has_its_slice() {
    check(
        "h(int x) => W( x + 1)\nh(float x) => W( x + 2)\no(x) => h(x)\nplot(o(bar_index))",
        &[3.0],
    );
    check(
        "method get(T this) => W( this.v)\nvar o = T.new()\no.v := bar_index\nw(x) => x.get()\nplot(w(o))",
        &[2.0],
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

#[test]
fn a_long_chain_of_variables_is_computed_in_order() {
    let chain: String = (1..300)
        .map(|n| format!("v{n} = v{} + 1\n", n - 1))
        .collect();
    check(
        &format!("v0 = bar_index\n{chain}h(x) => W( x + v299)\nplot(h(0))"),
        &[301.0],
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

/// Live ticks of a bar leave nothing in the state of a request made inside a function, and the
/// value matches the one the close alone gives.
#[test]
fn ticks_leave_nothing_behind_in_a_functions_request() {
    let source = "//@version=6
indicator(\"T\")
type T
    float v = 0
deep(T o, float x) =>
    var int n = 0
    n += 1
    seen = array.from(o.v, x, n)
    request.security(syminfo.tickerid, \"5\", array.sum(seen) + nz(x[1]) + nz(o.v[1]))
outer(float a) =>
    var o = T.new(0)
    o.v += a
    deep(o, a * 2)
plot(outer(close))
var float kept = na
if close > 0
    w = close + 1
    kept := outer(w)
plot(kept)
";
    let all = bars(90, MINUTE_MS);
    let (history, later) = all.split_at(60);
    let live = |ticks: usize| {
        let mut session = run_script(source, history, true, |_| {});
        for bar in later {
            for step in 0..ticks {
                let mut tick = bar.clone();
                tick.close = bar.close * (1.0 + step as f64 * 0.01);
                tick.high = tick.high.max(tick.close);
                let phase = BarPhase::RealtimeTick { is_new: step == 0 };
                run(&mut session, tick, phase);
            }
            let phase = BarPhase::RealtimeClose { is_new: ticks == 0 };
            run(&mut session, bar.clone(), phase);
        }
        format!("{:?}", session.output().plots)
    };
    assert_eq!(live(5), live(0));
}

fn run(session: &mut Session, candle: degenview_market_core::Kline, phase: BarPhase) {
    session
        .execute(BarEvent { candle, phase }, true, None)
        .expect("the bar runs");
}

const LIBRARY: &str = "//@version=6
library(\"L\")
OFFSET = 100
add(x) => x + OFFSET
export direct(float x) =>
    request.security(syminfo.tickerid, \"240\", x)
export worked(float x) =>
    y = x * 10
    request.security(syminfo.tickerid, \"240\", add(y))
export nested(float x) =>
    direct(x + 1)
export type T
    float v = 0
export read(T o) =>
    request.security(syminfo.tickerid, \"240\", o.v)
export build() =>
    o = T.new(bar_index)
    read(o)
export method get(T this) =>
    request.security(syminfo.tickerid, \"240\", this.v)
export method plus(T this, float x) =>
    y = this.v + x
    request.security(syminfo.tickerid, \"240\", y)
export over(int x) =>
    request.security(syminfo.tickerid, \"240\", x + 1)
export over(float x) =>
    request.security(syminfo.tickerid, \"240\", x + 2)
export fill(array<float> a) =>
    request.security(syminfo.tickerid, \"240\", array.push(a, close))
";

struct Library;

impl LibraryResolver for Library {
    fn source_for_library(&self, _path: &str) -> Option<String> {
        Some(LIBRARY.to_owned())
    }
}

#[test]
fn a_request_in_a_library_function_computes_on_the_requested_series() {
    let source = "//@version=6
indicator(\"T\")
import u/L/1 as lib
SHIFT = 7
h() => lib.worked(bar_index)
plot(lib.direct(bar_index))
plot(lib.worked(bar_index))
plot(lib.nested(bar_index + SHIFT))
plot(h())
plot(lib.build())
var o = lib.T.new(bar_index)
plot(lib.read(o))
var p = lib.T.new(0)
p.v := bar_index
plot(p.get())
plot(p.plus(bar_index))
plot(lib.over(bar_index))
var a = array.new_float()
x = lib.fill(a)
plot(a.size())
";
    let program = compiler::compile(source, limits(), &Library);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let chart = hourly(12);
    let provider = FourHourly(chart.clone());
    let mut session = Session::new(
        program,
        Default::default(),
        limits(),
        Some(0.01),
        symbol(),
        Some(Box::new(provider)),
        None,
    );
    session.evaluate(&chart).expect("script runs");
    let last: Vec<_> = session
        .output()
        .plots
        .iter()
        .map(|plot| plot.values.last().copied().flatten())
        .collect();
    // The requested series' last bar number is 2.
    assert_eq!(
        last,
        [2.0, 120.0, 10.0, 120.0, 2.0, 0.0, 2.0, 4.0, 3.0, 12.0].map(Some)
    );
}

/// The chart's bars folded to four hours.
struct FourHourly(Vec<degenview_market_core::Kline>);

impl SecurityDataProvider for FourHourly {
    fn candles(&self, _: &SecurityKey) -> Option<Vec<degenview_market_core::Kline>> {
        let folded = self.0.chunks(4).map(|members| {
            let mut candle = members[0].clone();
            for bar in &members[1..] {
                candle.absorb(bar);
            }
            candle
        });
        Some(folded.collect())
    }
}

#[test]
fn the_shapes_a_block_can_take_around_a_request() {
    // A block nested in another, reading both levels.
    check(
        "float p = 0\nif close > 0\n    a = bar_index\n    if close > 1\n        b = a + 1\n        p := W( b)\nplot(p)",
        &[3.0],
    );
    check(
        "float p = 0\nif close < 0\n    p := 1\nelse\n    w = bar_index\n    p := W( w)\nplot(p)",
        &[2.0],
    );
    // A global the block reassigns before the request.
    check(
        "float g = 0\nfloat p = 0\nif close > 0\n    g := bar_index * 3\n    p := W( g)\nplot(p)",
        &[6.0],
    );
    check(
        "float p = switch\n    close > 0 =>\n        w = bar_index\n        W( w)\n    => 0.0\nplot(p)",
        &[2.0],
    );
    check(
        "float p = 0\nif close > 0\n    var int n = 0\n    n += 1\n    p := W( n)\nplot(p)",
        &[3.0],
    );
    check(
        "h(x) =>\n    float r = 0\n    if close > 0\n        y = x + 1\n        r := W( y)\n    r\nplot(h(bar_index))",
        &[3.0],
    );
}

/// What a function is handed, or computes, from a request keeps the chart's value: run again it
/// would nest requests, and the requested series has no history of a request's results.
#[test]
fn a_value_that_comes_from_a_request_keeps_the_charts() {
    const EARLIER: &str =
        "d = request.security(syminfo.tickerid, \"240\", bar_index)\nprev = d[1]\n";
    // On the chart's last bar `d` is 2 and `d[1]`, the previous chart bar's, 1.
    check(
        &format!(
            "h(v) => W( v)\n{EARLIER}plot(h(d))\nplot(h(prev))\nplot(h(d[1]))\nplot(h(nz(d[1]) + 1))"
        ),
        &[2.0, 1.0, 1.0, 2.0],
    );
    check(
        &format!(
            "g() =>\n    v = d[1]\n    W( v)\nh(x) =>\n    y = x * 10\n    W( y)\n{EARLIER}plot(g())\nplot(h(prev))"
        ),
        &[1.0, 10.0],
    );
    check(
        "h(v) => W( v)\n[a, b] = request.security(syminfo.tickerid, \"240\", [bar_index, 7])\nplot(h(a[1]))",
        &[1.0],
    );
}

/// The same for a request made through a function: replayed inside one, the lower timeframe
/// would stop the script.
#[test]
fn a_value_requested_through_a_function_is_not_requested_again() {
    let source = "//@version=6
indicator(\"T\")
g() => request.security_lower_tf(syminfo.tickerid, \"60\", close)
h(x) => request.security(syminfo.tickerid, \"30\", x)
k() =>
    n = g().size()
    request.security(syminfo.tickerid, \"30\", n)
m = g().size()
plot(h(g().size()))
plot(h(m))
plot(k())
";
    let session = run_script(source, &hourly(12), true, |_| {});
    let last: Vec<_> = session
        .output()
        .plots
        .iter()
        .map(|plot| plot.values.last().copied().flatten())
        .collect();
    assert_eq!(last, [1.0, 1.0, 1.0].map(Some));
}

#[test]
fn a_collection_held_by_a_local_changes_on_the_chart_too() {
    check(
        "f(x) =>\n    a = array.new_float()\n    W( array.push(a, x))\n    a.size()\nplot(f(close))",
        &[1.0],
    );
    check(
        "g(T o) =>\n    o.v += 1\n    o.v\nf() =>\n    var T o = T.new()\n    W( g(o))\n    o.v\nplot(f())",
        &[12.0],
    );
}

#[test]
fn a_change_through_an_alias_is_in_the_slice() {
    // A parameter's alias.
    check(
        "f(array<float> a) =>\n    b = a\n    b.push(bar_index)\n    W( a.sum())\nplot(f(array.new_float()))",
        &[2.0],
    );
    // A local's.
    check(
        "f() =>\n    l = array.new_float()\n    b = l\n    b.push(bar_index)\n    W( l.sum())\nplot(f())",
        &[2.0],
    );
    check(
        "f() =>\n    o = T.new(bar_index)\n    p = o\n    p.v := p.v + 1000\n    W( o.v)\nplot(f())",
        &[1002.0],
    );
}

/// A library imported by the script and by another library of it.
struct Twice;

impl LibraryResolver for Twice {
    fn source_for_library(&self, path: &str) -> Option<String> {
        let outer =
            "//@version=6\nlibrary(\"A\")\nimport u/B/1 as b\nexport via(float x) => b.sec(x)\n";
        let inner = "//@version=6\nlibrary(\"B\")\nexport sec(float x) =>\n    y = x + 1000\n    request.security(syminfo.tickerid, \"240\", y + 1000)\n";
        Some(if path.contains("/A/") { outer } else { inner }.to_owned())
    }
}

#[test]
fn a_library_imported_twice_reads_its_own_names_either_way() {
    for imports in [
        "import u/A/1 as a\nimport u/B/1 as b",
        "import u/B/1 as b\nimport u/A/1 as a",
    ] {
        let source = format!(
            "//@version=6\nindicator(\"T\")\n{imports}\nplot(b.sec(bar_index))\nplot(a.via(bar_index))\n"
        );
        let program = compiler::compile(&source, limits(), &Twice);
        assert!(program.is_valid(), "{:?}", program.diagnostics);
        let chart = hourly(12);
        let mut session = Session::new(
            program,
            Default::default(),
            limits(),
            Some(0.01),
            symbol(),
            Some(Box::new(FourHourly(chart.clone()))),
            None,
        );
        session.evaluate(&chart).expect("script runs");
        let last: Vec<_> = session
            .output()
            .plots
            .iter()
            .map(|plot| plot.values.last().copied().flatten())
            .collect();
        assert_eq!(last, [2002.0, 2002.0].map(Some), "{imports}");
    }
}

/// The rest of a function is still computed on the requested series around a value it takes from a
/// request: that one is read as the chart has it (here `k` is 1).
#[test]
fn what_surrounds_a_requested_value_is_computed_on_the_requested_series() {
    const K: &str = "k = request.security(syminfo.tickerid, \"240\", 1)\n";
    for (body, expected) in [
        (
            "h() =>\n    var n = 0\n    n += k > 0 ? 1 : 0\n    W( n)\nplot(h())",
            3.0,
        ),
        (
            "h() =>\n    x = 0\n    if k > 0\n        x := bar_index\n    W( x)\nplot(h())",
            2.0,
        ),
        (
            "h() =>\n    float s = 0\n    for i = 1 to 3\n        s += bar_index + k\n    W( s)\nplot(h())",
            9.0,
        ),
        ("h() =>\n    y = bar_index + k\n    W( y)\nplot(h())", 3.0),
        ("h(x) => W( x)\nplot(h(bar_index + k))", 3.0),
        (
            "h() =>\n    [a, b] = [bar_index, k]\n    W( a + b)\nplot(h())",
            3.0,
        ),
        (
            "f(T t) => W( bar_index + t.v)\no = T.new(k + 4)\nplot(f(o))",
            7.0,
        ),
        (
            "h(array<float> a) => W( a.sum() + bar_index)\nplot(h(array.from(k, 2)))",
            5.0,
        ),
        (
            "h() =>\n    a = array.new_float()\n    a.push(bar_index)\n    a.push(W( 100))\n    W( a.get(0))\nplot(h())",
            2.0,
        ),
        (
            "h() =>\n    x = bar_index\n    y = x * 10\n    x := W( 5)\n    W( y)\nplot(h())",
            20.0,
        ),
        // A method of the script's that requests shares its name with the array's.
        (
            "method get(T this) => W( this.v)\nh() =>\n    a = array.from(bar_index)\n    x = a.get(0)\n    W( x)\nplot(h())",
            2.0,
        ),
        (
            "sum = W( 1)\nh() =>\n    a = array.from(bar_index, 1)\n    s = a.sum()\n    W( s)\nplot(h())",
            3.0,
        ),
    ] {
        check(&format!("{K}{body}"), &[expected]);
    }
}

/// A request that reassigns what the slice needs leaves nothing to compute it from: the chart's
/// values.
#[test]
fn a_name_a_request_reassigns_reads_the_charts_value() {
    check(
        "r() => W( bar_index)\nh() =>\n    y = 0\n    y := r()\n    W( y)\nplot(h())",
        &[2.0],
    );
    check(
        "h() =>\n    y = 0\n    y := W( bar_index)\n    W( y + bar_index)\nplot(h())",
        &[4.0],
    );
}

/// A statement that changes something on the way, or builds a collection or object around a
/// request's result, is run again as written.
#[test]
fn a_change_made_with_a_requested_value_is_not_lost() {
    const R: &str = "r() => W( 100)\n";
    for (body, expected) in [
        (
            "var arr = array.new_float(1, 0.0)\narr.set(0, r())\nh() => W( arr.get(0) + bar_index)\nplot(h())",
            102.0,
        ),
        (
            "h() =>\n    s = T.new()\n    s.v := r()\n    W( s.v + bar_index)\nplot(h())",
            102.0,
        ),
        (
            "h() =>\n    a = array.new_float()\n    a.push(bar_index)\n    a.push(r())\n    W( a.get(1) + bar_index)\nplot(h())",
            102.0,
        ),
        (
            "h() =>\n    a = array.from(r(), 2)\n    W( a.sum() + bar_index)\nplot(h())",
            104.0,
        ),
        ("g(T t) => W( t.v + bar_index)\nplot(g(T.new(r())))", 102.0),
        (
            "h() =>\n    y = 0\n    y := r()\n    W( y + bar_index)\nplot(h())",
            102.0,
        ),
        (
            "g(x) =>\n    n = r()\n    x\nh() =>\n    v = g(bar_index)\n    W( v)\nplot(h())",
            2.0,
        ),
        (
            "k = W( 1)\nh() =>\n    y = bar_index + k\n    W( y[1])\nplot(h())",
            2.0,
        ),
    ] {
        check(&format!("{R}{body}"), &[expected]);
    }
}

/// TradingView reads 5 (BTCUSDT 1D requesting "W"): the local's history holds what the request
/// reassigned it to.
#[test]
fn the_history_of_a_local_a_request_reassigns_is_the_charts() {
    check(
        "f() =>\n    x = bar_index\n    z = x[1]\n    x := W( 5)\n    W( z)\nplot(f())",
        &[5.0],
    );
}
