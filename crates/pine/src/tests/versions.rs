//! The same code as v5 and as v6. Where a value or a refusal is marked TV it was read from
//! TradingView with the same script in both versions (2026-12-10).

use std::collections::HashMap;

use crate::DiagnosticSeverity;
use crate::compiler::program::{CompiledProgram, SymbolInfo};
use crate::compiler::{self, NoLibraries};
use crate::fixtures::bars;
use crate::language::LanguageVersion::{self, V5, V6};
use crate::runtime::session::Session;
use crate::runtime::value::RuntimeValue;
use crate::syntax::token::Limits;
use degenview_market_core::Kline;

use RuntimeValue::{Bool, Float, Int, Na};

fn compile(version: LanguageVersion, body: &str) -> CompiledProgram {
    let source = format!(
        "//@version={}\nindicator(\"T\")\n{body}\nplot(close)",
        version.number()
    );
    compiler::compile(&source, Limits::default(), &NoLibraries)
}

fn run(version: LanguageVersion, body: &str, count: usize) -> Session {
    let program = compile(version, body);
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
        .evaluate(&bars(count, 60_000))
        .unwrap_or_else(|error| panic!("{body}\n{error:?}"));
    session
}

#[track_caller]
fn gives(version: LanguageVersion, body: &str, count: usize, expected: &[(&str, RuntimeValue)]) {
    let session = run(version, body, count);
    for (name, value) in expected {
        assert_eq!(
            session.working.variables.get(*name),
            Some(value),
            "v{} {name} in\n{body}",
            version.number()
        );
    }
}

/// The codes `body` is refused with.
fn errors(version: LanguageVersion, body: &str) -> Vec<String> {
    coded(version, body, DiagnosticSeverity::Error)
}

fn warnings(version: LanguageVersion, body: &str) -> Vec<String> {
    coded(version, body, DiagnosticSeverity::Warning)
}

fn coded(version: LanguageVersion, body: &str, severity: DiagnosticSeverity) -> Vec<String> {
    compile(version, body)
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.severity == severity)
        .map(|diagnostic| diagnostic.code)
        .collect()
}

fn text(value: &str) -> RuntimeValue {
    RuntimeValue::String(value.to_owned())
}

#[test]
fn constant_ints_divide_to_an_int_in_v5() {
    // TV.
    let body = "a = 5 / 2\nb = int(5) / int(2)\nx = 7\nc = x / 2\nd = -7 / 2\ne = 5 / 2 * 2.0\n\
                f = (true ? 7 : 8) / 2\nvar v = 9\ng = v / 2\ny = 7\ny := 9\nh = y / 2\n\
                i = math.max(5, 3) / 2\nj = str.length(\"ab\") / 4\nk = dayofweek.monday / 4\n\
                l = math.round(5 / 2)\nhalve(n) => n / 2\nm = halve(5)\nn = halve(7)\n\
                z = 7\nz /= 2\no = input.int(5) / 2\np = array.size(array.from(1, 2, 3)) / 2\n\
                q = (bar_index * 0 + 5) / 2";
    gives(
        V5,
        body,
        2,
        &[
            ("a", Int(2)),
            ("b", Int(2)),
            ("c", Int(3)),
            ("d", Int(-3)),
            ("e", Float(4.0)),
            ("f", Int(3)),
            ("g", Int(4)),
            ("h", Int(4)),
            ("i", Int(2)),
            ("j", Int(0)),
            ("k", Int(0)),
            ("l", Int(2)),
            ("m", Int(2)),
            ("n", Int(3)),
            ("o", Float(2.5)),
            ("p", Float(1.5)),
            ("q", Float(2.5)),
        ],
    );
    gives(
        V6,
        "a = 5 / 2\nx = 7\nc = x / 2\nhalve(n) => n / 2\nm = halve(5)",
        2,
        &[("a", Float(2.5)), ("c", Float(3.5)), ("m", Float(2.5))],
    );
}

#[test]
fn a_v5_bool_can_be_na() {
    // TV.
    let body = "bool x = na\nt = str.tostring(x)\na = x == false\nb = x != true\nc = not x\n\
                d = na(x) ? 1 : 2\ne = x or false\nf = x and true\ng = x or true\nh = x or x\n\
                i = x ? 1 : 2\nj = nz(x)\nfloat n = na\nbool k = n\nbool l = 0.0\nbool m = 2\n\
                o = (close > 0)[1]\np = if close < 0\n    true\narr = array.new_bool(1)\n\
                q = arr.get(0)\ntype T\n    bool flag\n    int count\nu = T.new()\nr = u.flag\n\
                mp = map.new<string, bool>()\ns = mp.get(\"missing\")\n\
                up = close > open\nv = ta.change(up)\nw = ta.valuewhen(false, up, 0)";
    gives(
        V5,
        body,
        1,
        &[
            ("x", Na),
            ("a", Na),
            ("b", Na),
            ("c", Bool(true)),
            ("d", Int(1)),
            ("e", Bool(false)),
            ("f", Bool(false)),
            ("g", Bool(true)),
            ("h", Bool(false)),
            ("i", Int(2)),
            ("j", Bool(false)),
            ("k", Na),
            ("l", Bool(false)),
            ("m", Bool(true)),
            ("o", Na),
            ("p", Na),
            ("q", Na),
            ("r", Na),
            ("s", Bool(false)),
            ("v", Na),
            ("w", Na),
        ],
    );
    gives(
        V6,
        "o = (close > 0)[1]\np = if close < 0\n    true\narr = array.new_bool(1)\n\
         q = arr.get(0)\ntype T\n    bool flag\nu = T.new()\nr = u.flag\nup = close > open\n\
         v = ta.change(up)\nw = ta.valuewhen(false, up, 0)",
        1,
        &[
            ("o", Bool(false)),
            ("p", Bool(false)),
            ("q", Bool(false)),
            ("r", Bool(false)),
            ("v", Bool(false)),
            ("w", Bool(false)),
        ],
    );
}

#[test]
fn a_comparison_with_na_is_na_in_v5_and_false_in_v6() {
    let body = "float n = na\na = n == 1\nb = n != 1\nc = n > 1\nd = n <= 1";
    // TV.
    gives(V5, body, 1, &[("a", Na), ("b", Na), ("c", Na), ("d", Na)]);
    let no = Bool(false);
    gives(
        V6,
        body,
        1,
        &[
            ("a", no.clone()),
            ("b", no.clone()),
            ("c", no.clone()),
            ("d", no),
        ],
    );
}

#[test]
fn v5_runs_both_sides_of_and_and_or() {
    let body = "var hits = array.new_int()\nadd() =>\n    hits.push(1)\n    true\n\
                a = false and add()\nb = true or add()\nc = true ? false : add()\n\
                n = hits.size()";
    // TV: both operands run; a ternary runs one arm.
    gives(
        V5,
        body,
        1,
        &[("n", Int(2)), ("a", Bool(false)), ("b", Bool(true))],
    );
    gives(V6, body, 1, &[("n", Int(0))]);
}

#[test]
fn a_for_loop_reads_its_end_once_in_v5() {
    let body = "var passes = 0\nend = 2\nfor i = 0 to end\n    passes += 1\n    if end < 5\n        end += 1";
    // TV.
    gives(V5, body, 1, &[("passes", Int(3))]);
    gives(V6, body, 1, &[("passes", Int(6))]);
}

#[test]
fn only_v6_counts_a_negative_index_from_the_end() {
    // TV.
    gives(
        V6,
        "a = array.from(1, 2, 3)\nlast = a.get(-1)\na.insert(-1, 9)\nj = array.join(a, \",\")",
        1,
        &[("last", Int(3)), ("j", text("1,2,9,3"))],
    );
    let program = compile(V5, "a = array.from(1, 2)\nx = a.get(-1)");
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    let Err(error) = session.evaluate(&bars(1, 60_000)) else {
        panic!("v5 counted from the end");
    };
    let error = format!("{error:?}");
    assert!(error.contains("out of bounds"), "{error}");
}

#[test]
fn timeframe_period_spells_one_day_by_version() {
    // TV (weekly: "W" and "1W").
    for (version, expected) in [(V5, "D"), (V6, "1D")] {
        let program = compile(version, "p = timeframe.period");
        let mut session = Session::new(
            program,
            HashMap::new(),
            Limits::default(),
            None,
            SymbolInfo::default(),
            None,
            None,
        );
        session.evaluate(&bars(3, 86_400_000)).expect("runs");
        assert_eq!(session.working.variables.get("p"), Some(&text(expected)));
    }
}

#[test]
fn colours_that_changed_keep_their_v5_values() {
    // TV.
    let body = "r = color.red\nt = color.teal\ny = color.yellow\nb = color.blue";
    let color = RuntimeValue::Color;
    gives(
        V5,
        body,
        1,
        &[
            ("r", color(0xff52_52ff)),
            ("t", color(0x0089_7bff)),
            ("y", color(0xffeb_3bff)),
            ("b", color(0x2962_ffff)),
        ],
    );
    gives(
        V6,
        body,
        1,
        &[
            ("r", color(0xf236_45ff)),
            ("t", color(0x0899_81ff)),
            ("y", color(0xfdd8_35ff)),
            ("b", color(0x2962_ffff)),
        ],
    );
}

#[test]
fn the_history_of_a_field_is_the_fields_in_v5() {
    // TV: `keep.v[1]` is what the field held a bar ago; `(keep[1]).v` reads the same object.
    gives(
        V5,
        "type T\n    int v\nvar keep = T.new(0)\nkeep.v := bar_index\na = keep.v[1]\nobject = keep[1]",
        4,
        &[("a", Int(2))],
    );
}

#[test]
fn a_number_stands_for_a_bool_in_v5_only() {
    // TV: v5 warns, v6 refuses.
    for body in [
        "x = volume ? 1 : 2",
        "if bar_index\n    label.new(0, 0)",
        "x = not bar_index",
        "x = close and open",
        "bool x = 1",
        "x = switch\n    volume => 1",
        "x = (close > 0) == 1",
    ] {
        assert!(
            errors(V5, body).is_empty(),
            "{body}: {:?}",
            errors(V5, body)
        );
        assert!(
            warnings(V5, body).contains(&"PINE3033".to_owned()),
            "{body}"
        );
        assert!(!errors(V6, body).is_empty(), "{body} runs in v6");
    }
    gives(
        V5,
        "a = bar_index ? 1 : 2\nb = not bar_index\nc = 5 and true",
        1,
        &[("a", Int(2)), ("b", Bool(true)), ("c", Bool(true))],
    );
}

/// `body` is refused with `code` by the versions of `refused` and compiles in the others.
#[track_caller]
fn refused_by(refused: &[LanguageVersion], code: &str, body: &str) {
    for version in LanguageVersion::ALL {
        let found = errors(version, body);
        if refused.contains(&version) {
            assert!(
                found.iter().any(|found| found == code),
                "v{} accepts\n{body}\n{found:?}",
                version.number()
            );
        } else {
            assert!(
                found.is_empty(),
                "v{} refuses\n{body}\n{:?}",
                version.number(),
                compile(version, body).diagnostics
            );
        }
    }
}

#[test]
fn each_version_refuses_what_tradingview_refuses_in_it() {
    // TV.
    for body in [
        "a = 6[1]",
        "a = true[1]",
        "a = \"a\"[1]",
        "a = color.red[1]",
    ] {
        refused_by(&[V6], "CE10167", body);
    }
    refused_by(
        &[],
        "",
        "c = color.red\na = c[1]\nb = syminfo.mintick[1]\nd = na[1]",
    );
    for body in [
        "plot(close, style = na)",
        "plotshape(true, location = na)",
        "plot(close, linewidth = 0)",
        "hline(1, linewidth = 0)",
    ] {
        let code = if body.contains("linewidth") {
            "CE10040"
        } else {
            "CE10123"
        };
        refused_by(&[V6], code, body);
    }
    refused_by(&[], "", "plot(close, color = na, linewidth = input.int(0))");
    refused_by(
        &[V6],
        "CE10139",
        "s = if close > open\n    shape.circle\nplotshape(true, style = s)",
    );
    refused_by(
        &[V6],
        "CE10072",
        "plot(close, color = color.red, color = color.blue)",
    );
    refused_by(&[V6], "CE10120", "plot(close, transp = 80)");
    refused_by(&[V6], "CE10187", "a = close == na");
    refused_by(&[V6], "CE10187", "a = close != na");
    refused_by(&[V6], "PINE3021", "bool x = na");
    refused_by(&[V6], "PINE3021", "x = close > open ? true : na");
    refused_by(&[V6], "CE10123", "x = na(close > open)");
    refused_by(&[V6], "CE10123", "x = nz(close > open)");
    refused_by(&[V6], "CE10123", "x = fixnan(close > open)");
    // Newer names and parameters.
    refused_by(&[V5], "CE10272", "x = bid");
    refused_by(&[V5], "CE10272", "x = timeframe.main_period");
    refused_by(
        &[V5],
        "CE10120",
        "plot(close, linestyle = plot.linestyle_dashed)",
    );
    refused_by(&[V5], "CE10123", "label.new(bar_index, close, size = 14)");
    refused_by(&[], "", "bid = close\nplot(bid)");
}

#[test]
fn a_request_in_a_local_scope_needs_dynamic_requests() {
    // TV.
    let request = "request.security(syminfo.tickerid, \"D\", close)";
    let in_if = format!("float x = na\nif close > open\n    x := {request}");
    refused_by(&[V5], "CE10054", &in_if);
    let in_loop = format!("float x = na\nfor i = 0 to 1\n    x := {request}");
    refused_by(&[V5], "CE10054", &in_loop);
    // v5 lets these run on every bar.
    refused_by(&[], "", &format!("x = close > open ? {request} : na"));
    refused_by(
        &[],
        "",
        &format!("f() => {request}\nfloat x = na\nif close > open\n    x := f()"),
    );
    refused_by(
        &[],
        "",
        &format!("float x = na\nif true\n    x := {request}"),
    );
    for (version, allowed) in [(V5, "true"), (V6, "false")] {
        let source = format!(
            "//@version={}\nindicator(\"T\", dynamic_requests = {allowed})\n{in_if}\nplot(x)",
            version.number()
        );
        let program = compiler::compile(&source, Limits::default(), &NoLibraries);
        assert_eq!(program.is_valid(), allowed == "true", "{source}");
    }
}

#[test]
fn a_number_given_to_a_bool_parameter_is_cast_in_v5() {
    // TV: v5 warns, v6 refuses.
    for body in [
        "x = ta.barssince(bar_index)",
        "alertcondition(volume, \"V\")",
        "f(bool b) => b ? 1 : 0\nx = f(bar_index)",
    ] {
        assert!(
            errors(V5, body).is_empty(),
            "{body}: {:?}",
            errors(V5, body)
        );
        assert!(!errors(V6, body).is_empty(), "{body} runs in v6");
    }
    gives(
        V5,
        "f(bool b) => b ? 1 : 0\nx = f(bar_index)\ny = ta.barssince(bar_index - 1)",
        3,
        &[("x", Int(1)), ("y", Int(0))],
    );
}

#[test]
fn a_series_offset_and_symbol_are_limited_by_version() {
    // TV.
    assert!(errors(V5, "plot(close, offset = bar_index)").is_empty());
    assert!(!errors(V6, "plot(close, offset = bar_index)").is_empty());
    refused_by(&[], "", "plot(close, offset = input.int(1))");
    let symbol = "s = bar_index > 0 ? syminfo.tickerid : \"\"\n\
                  x = request.security(s, \"D\", close)";
    refused_by(&[V5], "CE10123", symbol);
}

/// A whole script of `version`, run over `count` bars.
fn script(version: LanguageVersion, body: &str, count: usize) -> Session {
    let source = format!("//@version={}\n{body}", version.number());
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

#[test]
fn v5_orders_are_placed_only_when_when_holds() {
    let body = "strategy(\"T\", pyramiding = 10)\n\
                strategy.entry(\"a\", strategy.long, when = bar_index == 1)\n\
                strategy.entry(\"b\", strategy.long, 1, na, na, \"\", strategy.oca.none, \"\", \
                bar_index == 2)\n\
                strategy.close(\"a\", bar_index == 3)";
    let session = script(V5, body, 6);
    let broker = &session.working.broker;
    let open: Vec<&str> = broker
        .open_trades
        .iter()
        .map(|trade| trade.entry_id.as_str())
        .collect();
    assert_eq!(open, ["b"]);
    assert_eq!(broker.closed_trades.len(), 1);
    assert_eq!(broker.closed_trades[0].entry_id, "a");
    assert_eq!(broker.closed_trades[0].exit_bar, 4);
}

#[test]
fn v5_transp_fades_an_opaque_colour() {
    // TV: a colour that has its own transparency keeps it.
    let session = script(
        V5,
        "indicator(\"T\")\n\
         plot(close, \"opaque\", color.red, transp = 80)\n\
         plot(close, \"own\", color.new(color.red, 50), transp = 80)\n\
         plot(close, \"series\", close > open ? color.red : color.red, transp = 80)",
        2,
    );
    let color = |title: &str| {
        session
            .working
            .plots
            .values()
            .find(|plot| plot.title.as_deref() == Some(title))
            .map(|plot| plot.color)
    };
    assert_eq!(color("opaque"), Some(0xFF52_5233));
    assert_eq!(color("own"), Some(0xFF52_527F));
    assert_eq!(color("series"), Some(0xFF52_52FF));
}

/// Bars of `(open, high, low, close)`, a minute apart.
fn candles(prices: &[(f64, f64, f64, f64)]) -> Vec<Kline> {
    prices
        .iter()
        .enumerate()
        .map(|(index, &(open, high, low, close))| Kline {
            open_time: index as i64 * 60_000,
            close_time: index as i64 * 60_000 + 59_999,
            open,
            high,
            low,
            close,
            volume: 1.0,
        })
        .collect()
}

/// A `strategy()` of `version` with `arguments`, its body run over `bars`.
fn traded(version: LanguageVersion, arguments: &str, body: &str, bars: &[Kline]) -> Session {
    let source = format!(
        "//@version={}\nstrategy(\"T\", initial_capital = 1000{arguments})\n{body}",
        version.number()
    );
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
        .evaluate(bars)
        .unwrap_or_else(|error| panic!("{source}\n{error:?}"));
    session
}

fn position(session: &Session) -> f64 {
    session.working.broker.position_size()
}

#[test]
fn v6_refuses_an_entry_the_funds_do_not_cover() {
    let flat = candles(&[(100.0, 100.0, 100.0, 100.0); 3]);
    let order = "if bar_index == 0\n    strategy.entry(\"L\", strategy.long, qty = 11)";
    assert_eq!(position(&traded(V6, "", order, &flat)), 0.0);
    // v5 asks for no margin unless the script does.
    assert_eq!(position(&traded(V5, "", order, &flat)), 11.0);
    assert_eq!(
        position(&traded(V5, ", margin_long = 100", order, &flat)),
        0.0
    );
    assert_eq!(
        position(&traded(V6, ", margin_long = 0", order, &flat)),
        11.0
    );
}

#[test]
fn the_funds_are_checked_at_the_close_and_again_at_the_fill() {
    // TV: refused when either price is out of reach, whatever the other allows.
    let rise = candles(&[
        (100.0, 100.0, 100.0, 100.0),
        (101.0, 101.0, 101.0, 101.0),
        (101.0, 101.0, 101.0, 101.0),
    ]);
    let order = "if bar_index == 0\n    strategy.entry(\"L\", strategy.long, qty = 10)";
    assert_eq!(position(&traded(V6, "", order, &rise)), 0.0);
    let below = "if bar_index == 0\n    \
                 strategy.entry(\"L\", strategy.long, qty = 10.5, limit = 90)";
    let dip = candles(&[
        (100.0, 100.0, 100.0, 100.0),
        (100.0, 100.0, 80.0, 100.0),
        (100.0, 100.0, 100.0, 100.0),
    ]);
    assert_eq!(position(&traded(V6, "", below, &dip)), 0.0);
}

#[test]
fn a_share_of_equity_is_sized_at_the_close_with_the_commission() {
    // TV.
    let flat = candles(&[(100.0, 100.0, 100.0, 100.0); 3]);
    let arguments = ", default_qty_type = strategy.percent_of_equity, \
                     default_qty_value = 100, commission_type = strategy.commission.percent, \
                     commission_value = 1";
    let order = "if bar_index == 0\n    strategy.entry(\"L\", strategy.long)";
    let size = position(&traded(V6, arguments, order, &flat));
    assert!((size - 1000.0 / 101.0).abs() < 1e-9, "{size}");
}

#[test]
fn a_margin_call_closes_four_times_the_shortfall_at_the_bars_extreme() {
    // TV: 20 long at 100 on 1000 with a 50 % margin; at the low of 80 the equity is 600 and the
    // margin 800, so 4 x 200 / 0.5 / 80 = 20 is closed.
    let fall = candles(&[
        (100.0, 100.0, 100.0, 100.0),
        (100.0, 101.0, 100.0, 100.0),
        (99.0, 99.0, 90.0, 92.0),
        (92.0, 92.0, 92.0, 92.0),
    ]);
    let order = "if bar_index == 0\n    strategy.entry(\"L\", strategy.long, qty = 19)";
    let session = traded(V6, ", margin_long = 50", order, &fall);
    let broker = &session.working.broker;
    let call = broker.closed_trades.first().expect("a margin call");
    assert_eq!(
        (call.exit_id.as_str(), call.exit_comment.as_str()),
        ("Close position order", "Margin call")
    );
    assert_eq!((call.exit_price, call.exit_bar), (90.0, 2));
    // Equity 810, margin 855: 4 x trunc(45 / 0.5 / 90 = 1) = 4.
    assert_eq!(call.quantity, 4.0);
    assert_eq!(broker.position_size(), 15.0);
}

#[test]
fn which_exit_level_counts_when_both_are_given() {
    let wave = candles(&[
        (100.0, 100.0, 100.0, 100.0),
        (100.0, 100.0, 100.0, 100.0),
        (100.0, 106.0, 100.0, 100.0),
        (100.0, 100.0, 100.0, 100.0),
    ]);
    // The ticks say 105; the price says 103.
    let orders = "if bar_index == 0\n    strategy.entry(\"L\", strategy.long, qty = 1)\n\
                  strategy.exit(\"x\", \"L\", profit = 5 / syminfo.mintick, limit = 103)";
    for (version, price) in [(V5, 103.0), (V6, 103.0)] {
        let session = traded(version, "", orders, &wave);
        assert_eq!(session.working.broker.closed_trades[0].exit_price, price);
    }
    let farther = orders.replace("limit = 103", "limit = 105.5");
    for (version, price) in [(V5, 105.5), (V6, 105.0)] {
        let session = traded(version, "", &farther, &wave);
        assert_eq!(session.working.broker.closed_trades[0].exit_price, price);
    }
}

#[test]
fn past_9000_trades_v5_stops_and_v6_trims_the_oldest() {
    let flat = candles(&[(100.0, 100.0, 100.0, 100.0); 9010]);
    let body = "strategy.entry(\"e\", bar_index % 2 == 0 ? strategy.long : strategy.short, \
                qty = 1)\n\
                first = strategy.closedtrades.first_index\n\
                oldest = strategy.closedtrades.entry_price(0)";
    let session = traded(V6, "", body, &flat);
    let closed = session.working.broker.closed_trades.len();
    assert!(closed > 9000);
    let variable = |name: &str| session.working.variables.get(name).cloned();
    assert_eq!(variable("first"), Some(Int(closed as i64 - 9000)));
    assert_eq!(variable("oldest"), Some(Na));

    let source = format!("//@version=5\nstrategy(\"T\")\n{body}");
    let program = compiler::compile(&source, Limits::default(), &NoLibraries);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    assert!(session.evaluate(&flat).is_err());
}

#[test]
fn a_call_on_the_right_of_and_or_is_warned_about_only_where_it_can_be_skipped() {
    let body = "x = close > open and ta.sma(close, 3) > 0";
    assert!(!warnings(V5, body).iter().any(|code| code == "CW10002"));
    assert!(warnings(V6, body).iter().any(|code| code == "CW10002"));
}

fn converted(source: &str) -> crate::language::convert::Conversion {
    crate::language::convert::convert(source, &NoLibraries)
        .unwrap_or_else(|refusal| panic!("{source}\n{refusal:?}"))
}

#[test]
fn converting_rewrites_what_changed_and_keeps_the_rest() {
    let source = "//@version=5\n\
        strategy(\"c\", overlay=true)\n\
        // comment kept\n\
        len = 7\n\
        a = len / 2          // halves\n\
        b = close > open\n\
        bool c = na\n\
        d = nz(b)\n\
        e = bar_index ? 1 : 2\n\
        if bar_index % 2\n    \
        strategy.entry(\"L\", strategy.long, when = b)\n\
        strategy.close(\"L\", when = not b)\n\
        plot(close, transp = 80, color = color.red)\n\
        z = 6[1]\n\
        plot(c or d ? e : z + a, linewidth = 0)\n\
        bool q = b ? true : na\n\
        plotshape(q, color = color.teal, offset = 1, color = color.red)\n\
        m = (len + 1) / 2 * 3\n\
        len2 = 9\n\
        len2 /= 2\n\
        plot(m + len2)\n";
    let conversion = converted(source);
    let expected = "//@version=6\n\
        strategy(\"c\", overlay=true)\n\
        // comment kept\n\
        len = 7\n\
        a = int(len / 2)          // halves\n\
        b = close > open\n\
        bool c = false\n\
        d = b\n\
        e = bool(bar_index) ? 1 : 2\n\
        if bool(bar_index % 2)\n    \
        if b\n        \
        strategy.entry(\"L\", strategy.long)\n\
        if not b\n    \
        strategy.close(\"L\")\n\
        plot(close, color = color.red)\n\
        z = 6\n\
        plot(c or d ? e : z + a, linewidth = math.max(1, 0))\n\
        bool q = b ? true : false\n\
        plotshape(q, color = color.teal, offset = 1)\n\
        m = int((len + 1) / 2) * 3\n\
        len2 = 9\n\
        len2 := int(len2 / (2))\n\
        plot(m + len2)\n";
    assert_eq!(conversion.source, expected);
    assert!(conversion.errors.is_empty(), "{:?}", conversion.errors);
    use crate::language::convert::Concern;
    for concern in [
        Concern::DefaultMargin,
        Concern::TransparencyDropped,
        Concern::DuplicateDropped,
        Concern::ColorShade,
    ] {
        assert!(
            conversion.notes.iter().any(|note| note.concern == concern),
            "{concern:?}: {:?}",
            conversion.notes
        );
    }
}

#[test]
fn a_converted_script_trades_and_computes_as_the_original() {
    let source = "//@version=5\n\
        strategy(\"c\", initial_capital = 100000, margin_long = 0, margin_short = 0)\n\
        fast = 7 / 2\n\
        up = close > open\n\
        strategy.entry(\"L\", strategy.long, when = up and bar_index % 3)\n\
        strategy.close(\"L\", when = not up)\n\
        total = 0.0\n\
        total := nz(total[1]) + fast + (up ? 1 : 0)\n";
    let conversion = converted(source);
    assert!(conversion.errors.is_empty(), "{:?}", conversion.errors);
    let run = |source: &str| {
        let program = compiler::compile(source, Limits::default(), &NoLibraries);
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
        session.evaluate(&bars(200, 60_000)).expect("runs");
        (
            session.working.variables.get("total").cloned(),
            session.working.broker.closed_trades.to_vec(),
        )
    };
    let (before, after) = (run(source), run(&conversion.source));
    assert!(!before.1.is_empty());
    assert_eq!(before, after);
}

#[test]
fn only_a_v5_script_that_compiles_is_converted() {
    use crate::language::convert::{Refusal, convert};
    let v6 = "//@version=6\nindicator(\"x\")\nplot(close)";
    assert!(matches!(convert(v6, &NoLibraries), Err(Refusal::NotV5)));
    let broken = "//@version=5\nindicator(\"x\")\nplot(nothing)";
    assert!(matches!(
        convert(broken, &NoLibraries),
        Err(Refusal::DoesNotCompile)
    ));
}

#[test]
fn converting_when_warns_only_of_arguments_that_become_conditional() {
    use crate::language::convert::Concern;
    let conditional = |order: &str| {
        let source = format!("//@version=5\nstrategy(\"T\")\n{order}\n");
        converted(&source)
            .notes
            .iter()
            .any(|note| note.concern == Concern::ArgumentsNowConditional)
    };
    assert!(!conditional(
        "strategy.entry(\"L\", strategy.long, when = ta.crossover(close, open))"
    ));
    assert!(conditional(
        "strategy.entry(\"L\", strategy.long, qty = ta.sma(volume, 2), when = close > open)"
    ));
}

#[test]
fn a_byte_order_mark_and_windows_line_ends_convert_like_plain_text() {
    let plain = "//@version=5\nindicator(\"T\")\nx = 7 / 2\nplot(x)\n";
    let marked = format!("\u{feff}{}", plain.replace('\n', "\r\n"));
    assert_eq!(converted(&marked).source, converted(plain).source);
}
