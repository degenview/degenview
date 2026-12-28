//! A request's expression that changes a collection or object also runs on the chart, as in
//! TradingView (probed on a BTCUSDT 1D chart requesting "W": a `bump(cnt)` expression leaves
//! `cnt.n` at the chart's bar count while the request counts weekly bars).

use super::lookahead::{hourly, plot_values, session_with};
use crate::compiler::program::{BarEvent, BarPhase};
use crate::fixtures::run_script;

const HEAD: &str = "//@version=6\nindicator(\"T\")\ntype T\n    int n = 0\n    int last = 0\nbump(T o) =>\n    o.n += 1\n    o.last := time\n    o.n\npush(array<int> a) =>\n    array.push(a, 1)\n    array.size(a)\n";

/// The last value of each plot of `body` over twelve hourly bars.
fn last(body: &str) -> Vec<Option<f64>> {
    let session = run_script(&format!("{HEAD}{body}"), &hourly(12), false, |_| {});
    session
        .output()
        .plots
        .iter()
        .map(|plot| plot.values.last().copied().flatten())
        .collect()
}

#[test]
fn the_charts_object_changes_on_every_chart_bar_with_the_charts_values() {
    let body = "var T o = T.new()\nr = request.security(syminfo.tickerid, \"240\", bump(o))\nplot(r)\nplot(o.n)\nplot(o.last - time)";
    assert_eq!(last(body), [Some(3.0), Some(12.0), Some(0.0)]);
}

#[test]
fn an_array_changes_whether_handed_over_reached_or_changed_by_a_builtin() {
    let handed = "var a = array.new_int()\nr = request.security(syminfo.tickerid, \"240\", push(a))\nplot(r)\nplot(array.size(a))";
    assert_eq!(last(handed), [Some(3.0), Some(12.0)]);
    let reached = "var a = array.new_int()\ng() =>\n    a.push(1)\n    a.size()\nr = request.security(syminfo.tickerid, \"240\", g())\nplot(r)\nplot(a.size())";
    assert_eq!(last(reached), [Some(3.0), Some(12.0)]);
    let builtin = "var a = array.new_int(100, 1)\nr = request.security(syminfo.tickerid, \"240\", a.shift())\nplot(r)\nplot(a.size())";
    assert_eq!(last(builtin), [Some(1.0), Some(88.0)]);
}

#[test]
fn it_runs_as_often_as_the_call_does() {
    let conditional = "var a = array.new_int()\nif bar_index % 2 == 0\n    x = request.security(syminfo.tickerid, \"240\", push(a))\nplot(a.size())";
    assert_eq!(last(conditional), [Some(6.0)]);
    let looped = "var a = array.new_int()\nfor i = 0 to 1\n    x = request.security(syminfo.tickerid, \"240\", push(a))\nplot(a.size())";
    assert_eq!(last(looped), [Some(24.0)]);
    let own_timeframe = "var a = array.new_int()\nr = request.security(syminfo.tickerid, \"60\", push(a))\nplot(r)\nplot(a.size())";
    assert_eq!(last(own_timeframe), [Some(12.0), Some(12.0)]);
    let invalid = "var a = array.new_int()\nr = request.security(\"NO:SUCH\", \"240\", push(a), ignore_invalid_symbol = true)\nplot(a.size())";
    assert_eq!(last(invalid), [Some(12.0)]);
}

#[test]
fn an_expression_that_changes_nothing_does_not_run_on_the_chart() {
    let body = "f() =>\n    if timeframe.period == \"60\"\n        runtime.error(\"ran on the chart\")\n    close\ng() =>\n    a = array.new_int()\n    a.push(1)\n    f()\nplot(request.security(syminfo.tickerid, \"240\", g()))";
    assert_eq!(last(body).len(), 1);
}

#[test]
fn the_charts_run_writes_no_log() {
    let source = format!(
        "{HEAD}var a = array.new_int()\nf() =>\n    log.info(\"ran\")\n    push(a)\nplot(request.security(syminfo.tickerid, \"240\", f()))"
    );
    let mut session = session_with(&source, None);
    session.logs.enable();
    session.evaluate(&hourly(12)).expect("script runs");
    let written = session.logs.take().events;
    assert!(!written.is_empty());
    assert!(written.iter().all(|event| event.request.is_some()));
}

#[test]
fn a_live_bars_ticks_leave_one_change() {
    let chart = hourly(6);
    let source = format!(
        "{HEAD}var a = array.new_int()\nr = request.security(syminfo.tickerid, \"240\", push(a))\nplot(a.size(), \"size\")"
    );
    let mut session = session_with(&source, None);
    session
        .load_history(&chart[..5], Some(&chart[5]), None)
        .expect("history runs");
    for is_new in [true, false, false] {
        session
            .execute(
                BarEvent {
                    candle: chart[5].clone(),
                    phase: BarPhase::RealtimeTick { is_new },
                },
                true,
                None,
            )
            .expect("a tick runs");
        assert_eq!(plot_values(&session, "size").last(), Some(&Some(6.0)));
    }
}
