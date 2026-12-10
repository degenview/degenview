//! The same code as v5 and as v6. Where a value or a refusal is marked TV it was read from
//! TradingView with the same script in both versions (2026-12-10).

use std::collections::HashMap;

use crate::pine::compiler::program::{CompiledProgram, SymbolInfo};
use crate::pine::compiler::{self, NoLibraries};
use crate::pine::language::LanguageVersion::{self, V5, V6};
use crate::pine::runtime::session::Session;
use crate::pine::runtime::value::RuntimeValue;
use crate::pine::syntax::token::Limits;
use crate::pine::tests::bench::bars;
use crate::pine::DiagnosticSeverity;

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
        &[("a", no.clone()), ("b", no.clone()), ("c", no.clone()), ("d", no)],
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
        assert!(errors(V5, body).is_empty(), "{body}: {:?}", errors(V5, body));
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
