//! A script's variable named like a builtin series (`low = 5.0`) has a history of its own, and the
//! builtin keeps its own where the script's variable is not in scope.

use std::collections::HashMap;

use super::language::bars;
use crate::compiler::{self, LibraryResolver};
use crate::fixtures::{limits, run_script, symbol};
use crate::runtime::session::Session;
use crate::runtime::value::RuntimeValue;

const HEADER: &str = "//@version=6\nindicator(\"T\")\n";

fn run(body: &str, count: usize) -> Session {
    run_script(&format!("{HEADER}{body}\n"), &bars(count), false, |_| {})
}

fn value(session: &Session, name: &str) -> RuntimeValue {
    session
        .working
        .variables
        .get(name)
        .cloned()
        .unwrap_or_else(|| panic!("no variable {name}"))
}

/// What the first plot of `body` shows on each bar.
fn plotted(body: &str) -> Vec<Option<f64>> {
    run(body, 20).output().plots[0].values.clone()
}

#[test]
fn a_variable_named_like_a_bar_series_reads_its_own_history() {
    for name in [
        "open",
        "high",
        "low",
        "close",
        "volume",
        "hl2",
        "hlc3",
        "ohlc4",
        "time",
        "time_close",
        "bar_index",
    ] {
        let body = format!("{name} = 5.0\nlagged = {name}[1]\nplot(lagged)");
        assert_eq!(
            run(&body, 3).output().plots[0].values,
            [None, Some(5.0), Some(5.0)],
            "{name}"
        );
    }
}

#[test]
fn the_name_of_a_variable_does_not_change_what_its_history_holds() {
    for body in [
        "NAME = close * 2.0\nplot(NAME[1] + NAME[3])",
        "NAME = close * 2.0\nback = bar_index % 3\nplot(NAME[back])",
        "var NAME = 0.0\nNAME += 1.0\nplot(NAME[2])",
        "varip NAME = 0.0\nNAME += 1.0\nplot(NAME[1])",
        "pair() => [close * 2.0, open]\n[NAME, other] = pair()\nplot(NAME[1] + other)",
        "NAME = 0.0\nif bar_index % 2 == 0\n    NAME := close * 3.0\nplot(NAME[1])",
        "NAME = input.source(open, \"Price\")\nplot(NAME[1])",
        // A function reads the global.
        "NAME = close * 2.0\nbefore() => NAME[1]\nplot(before())",
        // Before its first bar a bool is false.
        "NAME = close > 0\nplot(NAME[2] ? 1 : 0)",
        // Computed on the requested series.
        "NAME = close * 2.0\nplot(request.security(syminfo.tickerid, \"5\", NAME[1]))",
        // Computed on the chart, and read as of the bars the request was not reached on.
        "NAME = request.security(syminfo.tickerid, timeframe.period, close) * 2.0\n\
         var float seen = na\n\
         if bar_index % 3 == 2\n    seen := request.security(syminfo.tickerid, \"5\", NAME)\n\
         plot(seen)",
    ] {
        let plain = plotted(&body.replace("NAME", "level"));
        assert!(plain.iter().any(Option::is_some), "plots nothing: {body}");
        assert_eq!(plotted(&body.replace("NAME", "low")), plain, "{body}");
    }
}

#[test]
fn a_local_of_a_builtins_name_leaves_the_builtins_history_outside_it() {
    let session = run(
        "parameter(close) => close[1]\n\
         local() =>\n    low = bar_index * 2.0\n    low[1]\n\
         fromParameter = parameter(bar_index * 1.0)\n\
         fromFunction = local()\n\
         fromBlock = 0.0\n\
         if true\n    high = bar_index * 3.0\n    fromBlock := high[1]\n\
         counted = 0\n\
         for open = 1 to 3\n    counted += open\n\
         lows = low[1]\nhighs = high[1]\ncloses = close[1]\nopens = open[1]",
        4,
    );
    for (name, expected) in [
        ("fromParameter", 2.0),
        ("fromFunction", 4.0),
        ("fromBlock", 6.0),
        ("counted", 6.0),
        // The third bar's.
        ("lows", 100.0),
        ("highs", 104.0),
        ("closes", 103.0),
        ("opens", 102.0),
    ] {
        assert_eq!(value(&session, name).number(), Some(expected), "{name}");
    }
}

#[test]
fn what_the_engine_computes_from_the_bars_ignores_the_scripts_variables() {
    let computed = "tr = ta.tr\nvwap = ta.vwap\nobv = ta.obv";
    let plain = run(computed, 6);
    let shadowed = run(
        &format!("high = 1.0\nlow = 2.0\nclose = 3.0\nvolume = 4.0\ntime = 5\n{computed}"),
        6,
    );
    for name in ["tr", "vwap", "obv"] {
        assert!(value(&plain, name).number().is_some(), "{name}");
        assert_eq!(value(&shadowed, name), value(&plain, name), "{name}");
    }
}

#[test]
fn a_library_reads_the_builtins_history_whatever_the_script_declares() {
    struct Library;
    impl LibraryResolver for Library {
        fn source_for_library(&self, _: &str) -> Option<String> {
            Some(
                "//@version=6\nlibrary(\"L\")\nexport before() => low[1]\n\
                 export early() => low[50]\nexport clock() => second[1]\n"
                    .to_owned(),
            )
        }
    }
    let source = format!(
        "{HEADER}import u/L/1 as l\nlow = close > 0\nsecond = 5\n\
         mine = low[1]\nmissing = low[50]\ntheirs = l.before()\ntheirsMissing = l.early()\n\
         skipped = 0.0\nif bar_index % 2 == 0\n    skipped := l.before()\n\
         clock = l.clock()\n"
    );
    let program = compiler::compile(&source, limits(), &Library);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        limits(),
        None,
        symbol(),
        None,
        None,
    );
    session.evaluate(&bars(5)).expect("runs");
    assert_eq!(value(&session, "mine"), RuntimeValue::Bool(true));
    assert_eq!(value(&session, "missing"), RuntimeValue::Bool(false));
    // The fourth bar's low, also where the library did not run on that bar.
    assert_eq!(value(&session, "theirs"), RuntimeValue::Float(101.0));
    assert_eq!(value(&session, "skipped"), RuntimeValue::Float(101.0));
    // The chart's series is a number, whatever the script's variable is.
    assert_eq!(value(&session, "theirsMissing"), RuntimeValue::Na);
    // A builtin that is not recorded on its own is still not the script's.
    assert_eq!(value(&session, "clock"), RuntimeValue::Int(0));
}
