//! The timing model, asserted exactly: a recorder on a [`SteppingClock`] makes every duration a
//! count of clock reads, so counts, inclusive and exclusive times and the totals that must add up
//! are checked as equalities, never within a tolerance.

use std::sync::Arc;

use crate::pine::compiler::{self, NoLibraries};
use crate::pine::runtime::session::Session;
use crate::pine::syntax::token::Limits;
use crate::pine::tests::bench::{self, bars, run_script};
use degenview_market_core::Kline;

use super::clock::{Clock, MonotonicClock, SteppingClock};
use super::session::StartError;
use super::wait::WaitMeter;
use super::*;

const STEP: u64 = 1_000;

fn script(body: &str) -> String {
    format!("//@version=6\nindicator(\"T\")\n{body}")
}

/// The line of `body`'s first line in a `script`.
const FIRST_LINE: usize = 3;

fn recorder(session: &Session, step: u64) -> ProfileRuntime {
    let table = Arc::new(RegionTable::build(&session.program));
    ProfileRuntime::with_clock(table, Box::new(SteppingClock::new(step)))
}

/// Runs `source` over `data` on a stepping clock and returns what was measured.
fn profile(source: &str, data: &[Kline]) -> ProfileReport {
    let mut session = run_script(source, data, false, |session| {
        let runtime = recorder(session, STEP);
        session.attach_profiler(runtime);
    });
    session
        .detach_profiler()
        .expect("recorder")
        .finish(Completeness::Complete)
}

fn line(report: &ProfileReport, number: usize) -> LineStats {
    report
        .lines()
        .into_iter()
        .find(|line| line.line == number)
        .unwrap_or_else(|| panic!("no measurements on line {number}"))
}

fn rising(data: &[Kline]) -> u64 {
    data.iter().filter(|bar| bar.close > bar.open).count() as u64
}

/// The invariants every report must satisfy, whatever the script.
fn assert_consistent(report: &ProfileReport) {
    let summary = report.summary;
    let exclusive: u64 = report.stats.iter().map(|stats| stats.exclusive_ns).sum();
    assert_eq!(
        summary.attributed_ns, exclusive,
        "line times partition the time"
    );
    assert!(
        exclusive <= summary.total_ns,
        "regions took {exclusive} of {}",
        summary.total_ns
    );
    assert_eq!(
        summary.unattributed_ns(),
        summary.total_ns - exclusive,
        "what no region covers is the rest"
    );
    for (index, stats) in report.stats.iter().enumerate() {
        assert!(
            stats.exclusive_ns <= stats.inclusive_ns,
            "region {index}: exclusive {} over inclusive {}",
            stats.exclusive_ns,
            stats.inclusive_ns
        );
        assert!(stats.inclusive_ns <= summary.total_ns);
        assert!(
            stats.slowest_ns <= stats.inclusive_ns,
            "region {index}: slowest {} over inclusive {}",
            stats.slowest_ns,
            stats.inclusive_ns
        );
        assert!(
            stats.slowest_ns * stats.executions >= stats.inclusive_ns || stats.executions == 0,
            "region {index}: slowest {} under the average of {} over {}",
            stats.slowest_ns,
            stats.inclusive_ns,
            stats.executions
        );
        let region = report.table.get(index as u32).unwrap();
        if let Some(parent) = region.parent {
            assert!(parent < index as u32, "a parent comes first");
        }
    }
    let measured: u64 = report.stats.iter().map(|stats| stats.executions).sum();
    assert_eq!(summary.measured_executions, measured);
}

// MARK: Counts

#[test]
fn a_statement_runs_once_per_bar() {
    let data = bars(40, 60_000);
    let report = profile(&script("a = close\nb = a + 1\nplot(b)\n"), &data);
    for number in [FIRST_LINE, FIRST_LINE + 1, FIRST_LINE + 2] {
        assert_eq!(line(&report, number).executions, 40);
    }
    assert_eq!(report.summary.bars, 40);
    assert_consistent(&report);
}

#[test]
fn the_script_declaration_is_not_a_region() {
    let data = bars(5, 60_000);
    let report = profile(&script("plot(close)\n"), &data);
    assert!(report.lines().iter().all(|line| line.line >= FIRST_LINE));
    assert_eq!(report.table.len(), 1);
}

#[test]
fn a_loop_counts_entries_and_its_body_counts_iterations() {
    let data = bars(25, 60_000);
    let report = profile(
        &script("s = 0.0\nfor i = 0 to 9\n    s += i\nplot(s)\n"),
        &data,
    );
    let header = line(&report, FIRST_LINE + 1);
    let body = line(&report, FIRST_LINE + 2);
    assert_eq!(header.executions, 25, "the loop is entered once per bar");
    assert_eq!(body.executions, 250, "and its body runs ten times each");
    assert_eq!(report.iterations(header.region), Some(250));
    assert_eq!(header.block, Some((FIRST_LINE + 1, FIRST_LINE + 2)));
    assert_consistent(&report);
}

#[test]
fn nested_loops_multiply() {
    let data = bars(10, 60_000);
    let report = profile(
        &script("t = 0.0\nfor i = 1 to 4\n    for j = 1 to 3\n        t += i * j\nplot(t)\n"),
        &data,
    );
    let outer = line(&report, FIRST_LINE + 1);
    let inner = line(&report, FIRST_LINE + 2);
    let body = line(&report, FIRST_LINE + 3);
    assert_eq!(outer.executions, 10);
    assert_eq!(inner.executions, 40, "entered once per outer iteration");
    assert_eq!(body.executions, 120);
    assert_eq!(report.iterations(outer.region), Some(40));
    assert_eq!(report.iterations(inner.region), Some(120));
    assert_eq!(outer.block, Some((FIRST_LINE + 1, FIRST_LINE + 3)));
    assert_consistent(&report);
}

#[test]
fn while_loops_and_break_and_continue_count_what_ran() {
    let data = bars(8, 60_000);
    let report = profile(
        &script(
            "n = 0\nwhile n < 6\n    n += 1\n    if n == 2\n        continue\n    if n == 5\n        break\nplot(n)\n",
        ),
        &data,
    );
    let header = line(&report, FIRST_LINE + 1);
    assert_eq!(header.executions, 8);
    // n = 1..5 is five iterations: `continue` at 2 ends one early, `break` at 5 ends the loop.
    assert_eq!(report.iterations(header.region), Some(40));
    assert_eq!(line(&report, FIRST_LINE + 2).executions, 40);
    assert_eq!(
        line(&report, FIRST_LINE + 3).executions,
        40,
        "the first `if` is reached on every iteration"
    );
    assert_eq!(
        line(&report, FIRST_LINE + 4).executions,
        8,
        "continue ran once per bar"
    );
    assert_eq!(
        line(&report, FIRST_LINE + 5).executions,
        32,
        "the second `if` is reached unless `continue` skipped it"
    );
    assert_eq!(
        line(&report, FIRST_LINE + 6).executions,
        8,
        "break ran once per bar"
    );
    assert_consistent(&report);
}

#[test]
fn a_statement_cut_by_a_break_in_its_value_is_closed_like_any_other() {
    let data = bars(8, 60_000);
    let report = profile(
        &script(
            "n = 0\nfor i = 0 to 5\n    v = if true\n        if i == 3\n            break\n        i\n    n += v\nplot(n)\n",
        ),
        &data,
    );
    // `v = …` is entered on i = 0..3, and the line after it only when `v` was assigned.
    assert_eq!(line(&report, FIRST_LINE + 2).executions, 32);
    assert_eq!(line(&report, FIRST_LINE + 6).executions, 24);
    assert_eq!(line(&report, FIRST_LINE + 7).executions, 8, "the plot");
    assert_consistent(&report);
}

#[test]
fn a_branch_counts_only_when_it_runs() {
    let data = bars(60, 60_000);
    let report = profile(
        &script("x = 0.0\nif close > open\n    x := 1.0\nelse\n    x := 2.0\nplot(x)\n"),
        &data,
    );
    let up = rising(&data);
    let branch = line(&report, FIRST_LINE + 1);
    assert_eq!(branch.executions, 60);
    assert_eq!(line(&report, FIRST_LINE + 2).executions, up);
    assert_eq!(line(&report, FIRST_LINE + 4).executions, 60 - up);
    assert_eq!(
        report.branch_executions(branch.region),
        vec![Some(up), Some(60 - up)]
    );
    assert_consistent(&report);
}

#[test]
fn a_call_the_session_runs_ahead_of_its_statement_is_not_a_region_of_its_own() {
    // `ta.sma(close, 3)[1]` is the first thing its arm runs, and the session runs the call ahead
    // of the whole statement: the line still counts what the script's text says.
    let data = bars(40, 60_000);
    let body = "up = close > open\nx = if up\n    ta.sma(close, 3)[1]\nelse\n    na\nplot(x)\n";
    let report = profile(&script(body), &data);
    let plain = profile(&script(&body.replace("[1]", "")), &data);
    let counts = |report: &ProfileReport| {
        report
            .lines()
            .into_iter()
            .map(|line| (line.line, line.executions))
            .collect::<Vec<_>>()
    };
    assert_eq!(counts(&report), counts(&plain));
    assert_consistent(&report);
}

#[test]
fn what_the_session_runs_ahead_of_a_statement_is_time_of_that_statement() {
    // The call runs before the statement, on every bar, but it is the statement's cost: the line
    // spends one more clock tick than without the `[1]`, and still counts one execution per bar.
    let data = bars(20, 60_000);
    let body = "up = close > open\nx = up ? ta.sma(close, 3)[1] : na\nplot(x)\n";
    let ahead = profile(&script(body), &data);
    let plain = profile(&script(&body.replace("[1]", "")), &data);
    let statement = FIRST_LINE + 1;
    assert_eq!(line(&ahead, statement).executions, 20);
    assert_eq!(
        line(&ahead, statement).line_time_ns,
        line(&plain, statement).line_time_ns + 20 * STEP,
        "the moved call is charged to its statement"
    );
    // The longest execution takes the moved call with it, as the total does: it cannot be shorter
    // than the average.
    let stats = ahead.stats_of(line(&ahead, statement).region);
    assert!(
        stats.slowest_ns * stats.executions >= stats.inclusive_ns,
        "{stats:?}"
    );
    assert_consistent(&ahead);
}

#[test]
fn a_function_whose_first_statement_has_a_call_run_ahead_is_still_in_the_profile() {
    // The session puts the moved call ahead of the function's only statement. The function is named
    // by its declaration, so that does not hide it: its header and its call are measured.
    let data = bars(20, 60_000);
    let report = profile(
        &script("f(up) =>\n    up ? ta.sma(close, 3)[1] : na\nx = f(close > open)\nplot(x)\n"),
        &data,
    );
    let function = line(&report, FIRST_LINE);
    assert_eq!(function.kind, RegionKind::Function);
    assert_eq!(function.executions, 20);
    assert_eq!(line(&report, FIRST_LINE + 1).executions, 20);
    assert_eq!(report.call_sites_of(function.region).len(), 1);
    assert_consistent(&report);
}

#[test]
fn run_ahead_time_whose_statement_never_started_is_an_execution_of_its_own() {
    // The bar is cut after the call ran ahead and before its statement began: the time is in the
    // statement's total, so the statement has an execution to divide it by, and its slowest covers it.
    let source = script("up = close > open\nx = up ? ta.sma(close, 3) : na\n");
    let call = source.find("ta.sma").unwrap();
    let table = Arc::new(RegionTable::build(&compiler::compile(
        &source,
        Limits::default(),
        &NoLibraries,
    )));
    let mut runtime = ProfileRuntime::with_clock(table, Box::new(SteppingClock::new(STEP)));
    runtime.begin_bar();
    assert!(runtime.enter_run_ahead(call));
    runtime.exit();
    runtime.end_bar(BarOutcome::Cut, false);
    let report = runtime.finish(Completeness::Complete);
    let stats = report
        .stats
        .iter()
        .find(|stats| stats.inclusive_ns > 0)
        .unwrap();
    assert_eq!(stats.executions, 1);
    assert_eq!(stats.slowest_ns, stats.inclusive_ns);
    assert_consistent(&report);
}

#[test]
fn a_switch_counts_each_arm() {
    let data = bars(30, 60_000);
    let report = profile(
        &script(
            "k = bar_index % 3\nr = switch k\n    0 => 10.0\n    1 => 20.0\n    => 30.0\nplot(r)\n",
        ),
        &data,
    );
    let declaration = line(&report, FIRST_LINE + 1);
    assert_eq!(declaration.executions, 30);
    let arms: Vec<u64> = (FIRST_LINE + 2..=FIRST_LINE + 4)
        .map(|number| line(&report, number).executions)
        .collect();
    assert_eq!(arms, vec![10, 10, 10]);
    assert_consistent(&report);
}

#[test]
fn two_statements_on_one_line_are_two_regions_that_add_up() {
    let data = bars(12, 60_000);
    let report = profile(&script("a = close, b = open\nplot(a + b)\n"), &data);
    let both = line(&report, FIRST_LINE);
    assert_eq!(both.executions, 24);
    assert_eq!(report.table.len(), 3);
    assert_consistent(&report);
}

#[test]
fn a_statement_spread_over_lines_belongs_to_its_first_line() {
    let data = bars(9, 60_000);
    let report = profile(
        &script("v = math.max(\n    close,\n    open)\nplot(v)\n"),
        &data,
    );
    assert_eq!(line(&report, FIRST_LINE).executions, 9);
    assert!(
        report
            .lines()
            .iter()
            .all(|line| line.line != FIRST_LINE + 1 && line.line != FIRST_LINE + 2)
    );
    let stats = report
        .table
        .regions()
        .iter()
        .find(|r| r.start.line == FIRST_LINE)
        .unwrap();
    assert_eq!(
        stats.end.line,
        FIRST_LINE + 2,
        "it ends where its last token is"
    );
    assert!(
        !stats.is_block(),
        "a wrapped expression is not a code block"
    );
}

// MARK: Functions

#[test]
fn a_function_counts_every_call_and_its_body_runs_per_call() {
    let data = bars(20, 60_000);
    let report = profile(
        &script(
            "f(x) =>\n    y = x * 2\n    y + 1\na = f(close)\nb = f(open)\nc = f(high)\nplot(a + b + c)\n",
        ),
        &data,
    );
    let function = line(&report, FIRST_LINE);
    assert_eq!(function.kind, RegionKind::Function);
    assert_eq!(function.executions, 60, "three call sites, twenty bars");
    assert_eq!(line(&report, FIRST_LINE + 1).executions, 60);
    assert_eq!(line(&report, FIRST_LINE + 2).executions, 60);
    for number in [FIRST_LINE + 3, FIRST_LINE + 4, FIRST_LINE + 5] {
        assert_eq!(line(&report, number).executions, 20);
    }
    let sites = report.call_sites_of(function.region);
    assert_eq!(sites.len(), 3);
    assert!(sites.iter().all(|site| site.calls == 20));
    let by_site: u64 = sites.iter().map(|site| site.inclusive_ns).sum();
    assert_eq!(
        by_site,
        report.stats_of(function.region).inclusive_ns,
        "the call sites add up to the function"
    );
    assert_consistent(&report);
}

#[test]
fn a_call_is_charged_to_the_statement_that_made_it_without_its_body() {
    let data = bars(10, 60_000);
    let report = profile(
        &script("f(x) =>\n    x * 2\na = f(close)\nplot(a)\n"),
        &data,
    );
    let call = line(&report, FIRST_LINE + 2);
    let function = line(&report, FIRST_LINE);
    assert!(
        call.time_ns > call.line_time_ns,
        "its time includes the call"
    );
    assert_eq!(
        call.time_ns - call.line_time_ns,
        function.time_ns,
        "what the statement does not spend itself, the function did"
    );
    assert_consistent(&report);
}

#[test]
fn nested_functions_do_not_double_count() {
    let data = bars(15, 60_000);
    let report = profile(bench::NESTED_FUNCTIONS, &data);
    assert_consistent(&report);
    let (hottest, stats) = report.hottest_function().expect("a function ran");
    let name = report.table.get(hottest).unwrap().name.clone();
    assert_eq!(
        name.as_deref(),
        Some("top"),
        "the outermost function includes the others"
    );
    assert!(stats.inclusive_ns <= report.summary.total_ns);
    let leaf = report
        .table
        .regions()
        .iter()
        .position(|r| r.name.as_deref() == Some("leaf"))
        .unwrap();
    assert_eq!(
        report.stats[leaf].executions,
        15 * 4,
        "leaf runs four times per bar"
    );
}

#[test]
fn a_user_function_in_a_loop_is_counted_per_call() {
    let data = bars(6, 60_000);
    let report = profile(
        &script("sq(x) =>\n    x * x\nt = 0.0\nfor i = 1 to 5\n    t += sq(i)\nplot(t)\n"),
        &data,
    );
    assert_eq!(line(&report, FIRST_LINE).executions, 30);
    assert_eq!(line(&report, FIRST_LINE + 4).executions, 30);
    assert_consistent(&report);
}

// MARK: Time

#[test]
fn on_a_stepping_clock_every_duration_is_a_count_of_reads() {
    // One statement per bar: the bar starts (read 0), the statement starts (1) and ends (2), the
    // bar ends (3).
    let data = bars(10, 60_000);
    let report = profile(&script("x = close\n"), &data);
    let statement = line(&report, FIRST_LINE);
    assert_eq!(report.summary.total_ns, 10 * 3 * STEP);
    assert_eq!(statement.time_ns, 10 * STEP);
    assert_eq!(statement.line_time_ns, 10 * STEP);
    assert_eq!(report.summary.unattributed_ns(), 10 * 2 * STEP);
    assert_eq!(report.stats_of(statement.region).slowest_ns, STEP);
    assert_consistent(&report);
}

#[test]
fn a_parent_is_charged_for_its_children_inclusively_and_not_exclusively() {
    // Per bar: bar start (0), loop starts (1); three iterations each start and end the body (2 reads);
    // the loop ends (8), the bar ends (9).
    let data = bars(4, 60_000);
    let report = profile(&script("for i = 0 to 2\n    y = i\n"), &data);
    let header = line(&report, FIRST_LINE);
    let body = line(&report, FIRST_LINE + 1);
    assert_eq!(body.time_ns, 4 * 3 * STEP);
    assert_eq!(header.time_ns, 4 * 7 * STEP);
    assert_eq!(header.line_time_ns, 4 * 4 * STEP);
    assert_eq!(body.line_time_ns, body.time_ns);
    assert_eq!(report.summary.total_ns, 4 * 9 * STEP);
    assert_consistent(&report);
}

#[test]
fn a_block_line_shows_the_whole_block_and_its_header_only_its_own() {
    let data = bars(3, 60_000);
    let report = profile(&script("for i = 0 to 4\n    y = i\n    z = y\n"), &data);
    let header = line(&report, FIRST_LINE);
    let inside = line(&report, FIRST_LINE + 1).time_ns + line(&report, FIRST_LINE + 2).time_ns;
    assert_eq!(header.time_ns, header.line_time_ns + inside);
}

#[test]
fn a_conditional_that_does_not_run_costs_only_its_condition() {
    let mut data = bars(10, 60_000);
    for bar in &mut data {
        bar.close = bar.open - 1.0;
    }
    let report = profile(
        &script("x = 0.0\nif close > open\n    x := 1.0\nplot(x)\n"),
        &data,
    );
    assert!(
        report
            .lines()
            .iter()
            .all(|line| line.line != FIRST_LINE + 2),
        "a branch that never ran has no measurements"
    );
    assert_eq!(line(&report, FIRST_LINE + 1).executions, 10);
}

// MARK: The recorder alone

fn single() -> ProfileRuntime {
    ProfileRuntime::with_clock(
        Arc::new(RegionTable::single()),
        Box::new(SteppingClock::new(STEP)),
    )
}

#[test]
fn recursion_adds_a_regions_inclusive_time_once() {
    let mut runtime = single();
    runtime.begin_bar();
    // The region calls itself: reads 1 (outer starts), 2 (inner starts), 3 (inner ends), 4 (outer
    // ends); the bar ends at read 5.
    assert!(runtime.enter_statement(0));
    assert!(runtime.enter_statement(0));
    runtime.exit();
    runtime.exit();
    runtime.end_bar(BarOutcome::Completed, false);
    let report = runtime.finish(Completeness::Complete);
    let stats = report.stats_of(0);
    assert_eq!(stats.executions, 2);
    assert_eq!(
        stats.inclusive_ns,
        3 * STEP,
        "the outer execution's time, once"
    );
    assert_eq!(
        stats.exclusive_ns,
        3 * STEP,
        "inner 1 + outer 2: no moment twice"
    );
    assert_eq!(stats.slowest_ns, 3 * STEP);
    assert!(stats.exclusive_ns <= stats.inclusive_ns);
    assert_eq!(report.summary.total_ns, 5 * STEP);
}

#[test]
fn a_region_left_open_is_closed_by_the_end_of_the_bar() {
    let mut runtime = single();
    runtime.begin_bar();
    runtime.enter_statement(0);
    runtime.end_bar(BarOutcome::Completed, true);
    let report = runtime.finish(Completeness::Complete);
    assert_eq!(report.stats_of(0).executions, 1);
    assert_eq!(report.summary.realtime_bars, 1);
    assert_eq!(
        report.summary.attributed_ns,
        report.stats_of(0).exclusive_ns
    );
    assert!(report.summary.attributed_ns <= report.summary.total_ns);
}

#[test]
fn an_offset_that_is_not_a_region_is_not_timed() {
    let mut runtime = single();
    runtime.begin_bar();
    assert!(!runtime.enter_statement(7));
    assert!(!runtime.enter_function(7, 0));
    runtime.end_bar(BarOutcome::Completed, false);
    let report = runtime.finish(Completeness::Complete);
    assert_eq!(report.summary.measured_executions, 0);
}

#[test]
fn a_refused_bar_is_not_counted() {
    let mut runtime = single();
    runtime.begin_bar();
    runtime.end_bar(BarOutcome::Skipped, false);
    let report = runtime.finish(Completeness::Complete);
    assert_eq!((report.summary.bars, report.summary.total_ns), (0, 0));
}

#[test]
fn shares_are_of_the_script_total_and_an_empty_profile_has_none() {
    let mut runtime = single();
    runtime.begin_bar();
    runtime.enter_statement(0);
    runtime.exit();
    runtime.end_bar(BarOutcome::Completed, false);
    let report = runtime.finish(Completeness::Complete);
    assert!((report.share(STEP) - 1.0 / 3.0).abs() < 1e-12);
    let empty = single().finish(Completeness::Complete);
    assert_eq!(empty.share(5), 0.0);
}

// MARK: Calibration

#[test]
fn calibration_reports_what_measuring_costs_and_never_subtracts_it() {
    let table = Arc::new(RegionTable::single());
    let mut runtime = ProfileRuntime::new(Arc::clone(&table), Box::new(MonotonicClock::new()));
    runtime.begin_bar();
    for _ in 0..1000 {
        runtime.enter_statement(0);
        runtime.exit();
    }
    runtime.end_bar(BarOutcome::Completed, false);
    let report = runtime.finish(Completeness::Complete);
    let summary = report.summary;
    assert!(summary.pair_cost_ns > 0, "measuring takes time");
    assert_eq!(summary.overhead_ns, 1000 * summary.pair_cost_ns);
    assert!(summary.resolution_ns >= 1);
    // The measured time is what the clock saw: it was not reduced by the overhead.
    assert_eq!(summary.attributed_ns, report.stats_of(0).exclusive_ns);
}

// MARK: Equivalence

fn plain_and_profiled(source: &str, data: &[Kline], security: bool) -> (u64, u64) {
    let plain = bench::checksum(&run_script(source, data, security, |_| {}).output());
    let profiled = bench::checksum(
        &run_script(source, data, security, |session| {
            let runtime = recorder(session, 7);
            session.attach_profiler(runtime);
        })
        .output(),
    );
    (plain, profiled)
}

#[test]
fn profiling_changes_no_output() {
    let data = bars(600, 60_000);
    let cases: [(&str, String, bool); 7] = [
        ("simple", bench::SIMPLE.to_owned(), false),
        ("many ta", bench::MANY_TA.to_owned(), false),
        ("containers", bench::CONTAINERS.to_owned(), false),
        ("functions", bench::NESTED_FUNCTIONS.to_owned(), false),
        ("history", bench::LONG_HISTORY.to_owned(), false),
        ("strategy", bench::STRATEGY.to_owned(), false),
        ("security", bench::SECURITY.to_owned(), true),
    ];
    for (name, source, security) in cases {
        let (plain, profiled) = plain_and_profiled(&source, &data, security);
        assert_eq!(
            plain, profiled,
            "{name}: profiling changed what the script computed"
        );
    }
}

#[test]
fn profiling_a_strategy_leaves_its_trades_and_alerts_as_they_were() {
    let data = bars(600, 60_000);
    let plain = run_script(bench::STRATEGY, &data, false, |_| {});
    let mut profiled = run_script(bench::STRATEGY, &data, false, |session| {
        let runtime = recorder(session, 7);
        session.attach_profiler(runtime);
    });
    let a = plain.output().strategy.expect("strategy report");
    let b = profiled.output().strategy.expect("strategy report");
    assert_eq!(a.trades.len(), b.trades.len());
    assert!(!a.trades.is_empty());
    assert_eq!(plain.emitted_alerts.len(), profiled.emitted_alerts.len());
    let report = profiled
        .detach_profiler()
        .unwrap()
        .finish(Completeness::Complete);
    assert_consistent(&report);
}

#[test]
fn profiled_runs_fail_the_way_plain_runs_do() {
    let source = script("a = array.new_float(0)\nx = array.get(a, 3)\nplot(x)\n");
    let data = bars(5, 60_000);
    let program = compiler::compile(&source, Limits::default(), &NoLibraries);
    assert!(program.is_valid());
    let run = |profiled: bool| {
        let mut session = Session::new(
            program.clone(),
            Default::default(),
            Limits::default(),
            Some(0.01),
            Default::default(),
            None,
            None,
        );
        if profiled {
            let runtime = recorder(&session, STEP);
            session.attach_profiler(runtime);
        }
        let Err(error) = session.evaluate(&data) else {
            panic!("the script should fail");
        };
        (format!("{error:?}"), session)
    };
    let (plain, _) = run(false);
    let (profiled, mut session) = run(true);
    assert_eq!(plain, profiled);
    let report = session
        .detach_profiler()
        .unwrap()
        .finish(Completeness::Complete);
    assert_eq!(report.summary.bars, 1, "the failing bar was the only one");
    let failing = line(&report, FIRST_LINE + 1);
    assert_eq!(failing.executions, 1, "the statement that failed ran once");
    assert_consistent(&report);
}

// MARK: Sessions

fn config(source: &str, data: Vec<Kline>) -> ProfileConfig {
    let mut config = ProfileConfig::new(source, Default::default(), data, 0);
    config.limits = Limits::default();
    config
}

fn wait(session: &mut ProfileSession) -> ProfileOutcome {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        if let Some(outcome) = session.poll() {
            return outcome;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the session never ended"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

#[test]
fn a_session_profiles_a_script_on_its_own_thread() {
    let data = bars(300, 60_000);
    let now = data.last().unwrap().close_time + 1;
    let mut config = config(&script("a = ta.sma(close, 5)\nplot(a)\n"), data);
    config.now_ms = now;
    let mut session = ProfileSession::start(config, Arc::new(|| {})).expect("starts");
    let outcome = wait(&mut session);
    let report = outcome.result.expect("a profile");
    assert!(report.is_complete());
    assert_eq!(report.summary.bars, 300);
    assert_eq!(session.progress().0, 300);
    assert!(session.is_finished());
    assert!(outcome.compile_ns > 0);
    assert_consistent(&report);
    assert!(report.summary.pair_cost_ns > 0, "a session calibrates");
}

#[test]
fn a_script_that_does_not_compile_is_reported_and_not_profiled() {
    let data = bars(10, 60_000);
    let mut session =
        ProfileSession::start(config(&script("x = nope(\n"), data), Arc::new(|| {})).unwrap();
    assert!(wait(&mut session).result.is_err());
}

#[test]
fn a_session_without_bars_does_not_start() {
    assert!(matches!(
        ProfileSession::start(config(&script("x = close\n"), Vec::new()), Arc::new(|| {})),
        Err(StartError::NoBars)
    ));
}

#[test]
fn a_cancelled_session_delivers_a_labelled_partial_profile() {
    let data = bars(500, 60_000);
    let now = data.last().unwrap().close_time + 1;
    let mut config = config(
        &script("t = 0.0\nfor i = 0 to 200000\n    t += i\nplot(t)\n"),
        data,
    );
    config.now_ms = now;
    let mut session = ProfileSession::start(config, Arc::new(|| {})).unwrap();
    while session.progress().0 == 0 && session.thread_alive() {
        std::thread::yield_now();
    }
    session.cancel();
    let report = wait(&mut session).result.expect("a partial profile");
    assert_eq!(
        report.completeness,
        Completeness::Partial(Interruption::Cancelled)
    );
    assert!(!report.is_complete());
    assert!(report.summary.bars < 500);
    assert_consistent(&report);
}

#[test]
fn a_script_that_fails_keeps_what_it_measured_before_failing() {
    let data = bars(20, 60_000);
    let now = data.last().unwrap().close_time + 1;
    let mut config = config(
        &script("a = array.new_float(0)\nx = bar_index < 6 ? 1.0 : array.get(a, 3)\nplot(x)\n"),
        data,
    );
    config.now_ms = now;
    let mut session = ProfileSession::start(config, Arc::new(|| {})).unwrap();
    let report = wait(&mut session).result.expect("a partial profile");
    assert!(matches!(
        report.completeness,
        Completeness::Partial(Interruption::Failed(_))
    ));
    assert_eq!(
        report.summary.bars, 7,
        "six that ran and the one that failed"
    );
    assert_consistent(&report);
}

#[test]
fn dropping_a_session_ends_its_thread() {
    let data = bars(500, 60_000);
    let now = data.last().unwrap().close_time + 1;
    let mut config = config(
        &script("t = 0.0\nfor i = 0 to 1000000\n    t += i\nplot(t)\n"),
        data,
    );
    config.now_ms = now;
    let session = ProfileSession::start(config, Arc::new(|| {})).unwrap();
    let alive = session.liveness();
    drop(session);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while alive.strong_count() > 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "the thread never ended"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

#[test]
fn a_profile_is_not_extended_by_a_second_run() {
    // Two sessions on the same text profile independently: their counters are their own.
    let data = bars(50, 60_000);
    let now = data.last().unwrap().close_time + 1;
    let make = || {
        let mut config = config(&script("a = close\nplot(a)\n"), data.clone());
        config.now_ms = now;
        ProfileSession::start(config, Arc::new(|| {})).unwrap()
    };
    let (mut first, mut second) = (make(), make());
    let a = wait(&mut first).result.unwrap();
    let b = wait(&mut second).result.unwrap();
    assert_eq!(a.summary.bars, 50);
    assert_eq!(b.summary.bars, 50);
    assert_eq!(a.stats_of(0).executions, 50);
    assert_eq!(b.stats_of(0).executions, 50);
}

// MARK: Regions

fn table(body: &str) -> RegionTable {
    let program = compiler::compile(&script(body), Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    RegionTable::build(&program)
}

#[test]
fn a_regions_end_is_where_its_last_token_is() {
    let table = table(
        "f(x) =>\n    y = x + 1\n    y * 2\nfor i = 0 to 3\n    t = f(i)\n    u = (t +\n        1)\n\nplot(close)\n",
    );
    let by_line = |line: usize| {
        table
            .regions()
            .iter()
            .find(|region| region.start.line == line)
            .unwrap()
    };
    assert_eq!(
        by_line(3).end.line,
        5,
        "the function reaches its last body line"
    );
    assert_eq!(
        by_line(6).end.line,
        9,
        "the loop reaches the end of a wrapped statement"
    );
    assert_eq!(
        by_line(8).end.line,
        9,
        "a wrapped statement ends on its last line"
    );
    assert_eq!(by_line(11).end.line, 11);
    assert!(by_line(3).is_block() && by_line(6).is_block());
    assert!(!by_line(8).is_block() && !by_line(11).is_block());
}

#[test]
fn regions_know_their_parents_and_the_first_statement_of_each_block() {
    let table = table("if close > open\n    a = 1\n    b = 2\nelse\n    c = 3\n");
    let regions = table.regions();
    assert_eq!(regions.len(), 4);
    assert_eq!(regions[0].kind, RegionKind::Branch);
    assert_eq!(regions[0].blocks, vec![Some(1), Some(3)]);
    assert!(regions[1..].iter().all(|region| region.parent == Some(0)));
}

#[test]
fn a_value_block_is_inside_the_declaration_it_gives_a_value_to() {
    let table = table("x = if close > open\n    1.0\nelse\n    2.0\nplot(x)\n");
    let regions = table.regions();
    assert_eq!(regions[0].kind, RegionKind::Statement);
    assert_eq!(regions[1].kind, RegionKind::Branch);
    assert_eq!(regions[1].parent, Some(0));
    assert!(regions[0].end.line >= regions[1].end.line);
}

#[test]
fn identities_are_offsets_so_unicode_and_comments_do_not_move_them() {
    let table = table("// ünïcode — comment\nπ = close // trailing\n\n    \na = π + 1\nplot(a)\n");
    let lines: Vec<usize> = table.regions().iter().map(|r| r.start.line).collect();
    assert_eq!(lines, vec![4, 7, 8]);
    for region in table.regions() {
        assert_eq!(
            table.at_offset(region.offset),
            Some(
                table
                    .regions()
                    .iter()
                    .position(|r| r.offset == region.offset)
                    .unwrap() as u32
            )
        );
    }
}

#[test]
fn functions_are_found_by_their_declaration() {
    let table = table("f(x) =>\n    x + 1\ng(x) =>\n    x + 2\nplot(f(close) + g(close))\n");
    let f = table
        .regions()
        .iter()
        .position(|r| r.name.as_deref() == Some("f"))
        .unwrap();
    assert_eq!(table.function_at(table.regions()[f].offset), Some(f as u32));
    // Not by what is in its body, and not a statement that is not a function.
    let first = table.regions()[f].blocks[0].unwrap();
    assert_eq!(
        table.function_at(table.regions()[first as usize].offset),
        None
    );
    assert_eq!(table.function_at(0), None);
}

#[test]
fn a_call_run_ahead_belongs_to_the_statement_written_in_the_open_region() {
    let source = "up = close > open\nx = if up\n    ta.sma(close, 3)[1]\nelse\n    na\n\
                  f(c) =>\n    c ? ta.ema(close, 3)[1] : na\nplot(f(up))\n";
    let table = table(source);
    let call = |text: &str| script(source).find(text).unwrap();
    let region_of = |text: &str| table.at_offset(call(text)).unwrap();
    // Written inside an arm of `x = if …`, run ahead of the whole of it.
    assert_eq!(
        table.statement_around(call("ta.sma"), None),
        Some(region_of("x = if"))
    );
    // Inside a function: the statement of its body, with the function open around it.
    let f = region_of("f(c) =>");
    assert_eq!(
        table.statement_around(call("ta.ema"), Some(f)),
        Some(region_of("c ? ta.ema"))
    );
    // Nothing written directly in a region that does not contain it.
    assert_eq!(table.statement_around(call("ta.ema"), None), Some(f));
    assert_eq!(
        table.statement_around(call("ta.ema"), Some(region_of("up = "))),
        None
    );
}

// MARK: Library code and untimed frames

struct Libraries;

impl compiler::LibraryResolver for Libraries {
    fn source_for_library(&self, path: &str) -> Option<String> {
        (path == "user/Math/1").then(|| {
            "//@version=6\nlibrary(\"Math\")\nexport double(float x) =>\n    a = x * 2\n    b = a + 1\n    b\n"
                .to_owned()
        })
    }
}

#[test]
fn library_code_is_part_of_the_statement_that_called_it_and_never_a_line_of_the_script() {
    let source = script("import user/Math/1 as m\ny = m.double(close)\nplot(y)\n");
    let program = compiler::compile(&source, Limits::default(), &Libraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        Default::default(),
        Limits::default(),
        Some(0.01),
        Default::default(),
        None,
        None,
    );
    let runtime = recorder(&session, STEP);
    session.attach_profiler(runtime);
    session.evaluate(&bars(12, 60_000)).expect("runs");
    let report = session
        .detach_profiler()
        .unwrap()
        .finish(Completeness::Complete);
    assert_consistent(&report);
    // `y = …` and `plot(y)`: the library's three statements are not regions of this script.
    assert_eq!(report.table.len(), 2);
    let call = line(&report, FIRST_LINE + 1);
    assert_eq!(call.executions, 12);
    assert_eq!(
        call.time_ns, call.line_time_ns,
        "the library's time is the call's own"
    );
    assert!(
        report.call_sites.is_empty(),
        "library functions are not tracked"
    );
    assert_eq!(report.summary.measured_executions, 24);
}

#[test]
fn an_untimed_frame_passes_what_ran_inside_it_to_the_region_around_it() {
    let mut runtime = single();
    runtime.begin_bar();
    // A (read 1) runs library code, untimed, that runs B (reads 2 and 3); A ends at read 4.
    assert!(runtime.enter_statement(0));
    runtime.enter_untimed();
    assert!(runtime.enter_statement(0));
    runtime.exit();
    runtime.exit();
    runtime.exit();
    runtime.end_bar(BarOutcome::Completed, false);
    let report = runtime.finish(Completeness::Complete);
    let stats = report.stats_of(0);
    assert_eq!(stats.executions, 2);
    assert_eq!(stats.inclusive_ns, 3 * STEP, "the outer execution");
    assert_eq!(
        stats.exclusive_ns,
        3 * STEP,
        "B's one step is not counted twice"
    );
    assert_eq!(
        report.summary.total_ns,
        5 * STEP,
        "untimed frames cost no read"
    );
}

// MARK: Waiting for data

#[test]
fn time_spent_waiting_for_data_is_in_no_region_and_not_in_the_total() {
    let waited = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let mut runtime = single().exclude_waiting(Arc::clone(&waited));
    runtime.begin_bar(); // read 0
    runtime.enter_statement(0); // read 1000
    // A fetch of 400 ns happens here, while the statement is open.
    waited.fetch_add(400, std::sync::atomic::Ordering::Relaxed);
    runtime.exit(); // the clock reads 2000; less the 400 waited
    runtime.end_bar(BarOutcome::Completed, false); // 3000 less 400
    let report = runtime.finish(Completeness::Complete);
    assert_eq!(report.stats_of(0).inclusive_ns, STEP - 400);
    assert_eq!(report.summary.total_ns, 3 * STEP - 400);
    assert_eq!(report.summary.waited_ns, 400);
    assert_eq!(
        report.summary.attributed_ns + report.summary.unattributed_ns(),
        report.summary.total_ns
    );
}

/// A clock that moves only when told to: time passes for whoever reads it exactly when a test
/// says something took time.
#[derive(Clone, Default)]
struct ManualClock(Arc<std::sync::atomic::AtomicU64>);

impl ManualClock {
    fn advance(&self, ns: u64) {
        self.0.fetch_add(ns, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Clock for ManualClock {
    fn now_ns(&mut self) -> u64 {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// How long [`SlowFetch`] takes on its clock.
const FETCH_NS: u64 = 60_000_000;

/// A provider whose every fetch takes [`FETCH_NS`] and counts itself.
struct SlowFetch {
    clock: ManualClock,
    fetches: Arc<std::sync::atomic::AtomicU64>,
}

impl crate::pine::runtime::support::SecurityDataProvider for SlowFetch {
    fn candles(&self, key: &crate::pine::runtime::support::SecurityKey) -> Option<Vec<Kline>> {
        self.clock.advance(FETCH_NS);
        self.fetches
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Some(bars(40, (key.interval * 1000.0) as i64))
    }

    fn symbol_info(&self, symbol: &str) -> crate::pine::compiler::program::SymbolInfo {
        crate::pine::compiler::program::SymbolInfo {
            grid: degenview_market_core::market::bucket::Grid::UsEquities,
            ..crate::pine::compiler::program::SymbolInfo::of_ticker_id(symbol)
        }
    }
}

#[test]
fn the_meter_forwards_every_request_and_counts_the_time() {
    use crate::pine::runtime::support::{
        ChartSpan, SecurityDataProvider, SecurityKey, SeriesDepth,
    };

    let clock = ManualClock::default();
    let slow = SlowFetch {
        clock: clock.clone(),
        fetches: Default::default(),
    };
    let waited = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let meter = WaitMeter::new(Box::new(slow), Arc::clone(&waited), Box::new(clock));
    let key = SecurityKey {
        symbol: "X".into(),
        interval: 60.0,
        depth: SeriesDepth::Chart,
    };
    assert_eq!(meter.candles(&key).map(|c| c.len()), Some(40));
    // `candles_over` falls back to `candles` for a provider that does not care about the span.
    let span = ChartSpan {
        start_ms: 0,
        end_ms: 1,
        spacing_ms: 1,
    };
    assert_eq!(meter.candles_over(&key, span).map(|c| c.len()), Some(40));
    assert_eq!(
        waited.load(std::sync::atomic::Ordering::Relaxed),
        2 * FETCH_NS
    );
    // A profiled run cuts a market's buckets where the provider says, as any other run does.
    assert_eq!(
        meter.symbol_info("X").grid,
        degenview_market_core::market::bucket::Grid::UsEquities
    );
}

#[test]
fn a_slow_fetch_is_not_charged_to_the_line_that_asked_for_it() {
    let clock = ManualClock::default();
    let fetches = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let data = bars(20, 60_000);
    let now = data.last().unwrap().close_time + 1;
    let mut config = config(
        &script("htf = request.security(\"OTHER\", \"5\", close)\nplot(htf)\n"),
        data,
    );
    config.now_ms = now;
    config.security_data = Some(Box::new(SlowFetch {
        clock: clock.clone(),
        fetches: Arc::clone(&fetches),
    }));
    config.clock = Arc::new(move || Box::new(clock.clone()));
    let mut session = ProfileSession::start(config, Arc::new(|| {})).unwrap();
    let report = wait(&mut session).result.expect("a profile");
    let fetches = fetches.load(std::sync::atomic::Ordering::Relaxed);
    assert!(fetches > 0, "the line fetched");
    assert_eq!(report.summary.waited_ns, fetches * FETCH_NS);
    // Only fetches move this clock, so any time at all in a line or the total is a wait charged.
    assert_eq!(line(&report, FIRST_LINE).time_ns, 0);
    assert_eq!(report.summary.total_ns, 0);
    assert_consistent(&report);
}

// MARK: Interrupted and exceptional runs

/// Runs `source` on a controller with a profiler, as a session does, but on this thread so that
/// the cancellation flag can be set at an exact moment. `steps` are (bars to run, then raise the
/// flag before the next update).
fn controller_run(
    source: &str,
    data: &[Kline],
    limits: Limits,
    cancel: &Arc<std::sync::atomic::AtomicBool>,
    steps: &[usize],
) -> (ProfileReport, u64) {
    use crate::pine::runtime::execution::ExecutionController;
    use std::sync::atomic::{AtomicU64, Ordering};

    let progress = Arc::new(AtomicU64::new(0));
    let waited = Arc::new(AtomicU64::new(0));
    let mut controller = ExecutionController::new(
        source,
        Default::default(),
        Default::default(),
        None,
        limits,
        &NoLibraries,
        None,
        Some(Arc::clone(cancel)),
    )
    .expect("compiles")
    .with_profiler(
        Arc::clone(&progress),
        waited,
        Box::new(MonotonicClock::new()),
    );
    let now = data.last().unwrap().close_time + 1;
    let mut last = controller.update(&data[..0], None, now);
    for &count in steps {
        last = controller.update(&data[..count], None, now);
        if count < data.len() {
            cancel.store(true, Ordering::Release);
        }
    }
    let completeness = match last.error {
        None => Completeness::Complete,
        Some(error) if error.code == "PINE8008" => Completeness::Partial(Interruption::Cancelled),
        Some(error) if error.code == "PINE8007" => Completeness::Partial(Interruption::TimedOut),
        Some(error) => Completeness::Partial(Interruption::Failed(error)),
    };
    let report = controller.finish_profile(completeness).expect("a recorder");
    (report, progress.load(Ordering::Relaxed))
}

#[test]
fn a_run_cancelled_before_its_first_bar_counts_no_bar() {
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let data = bars(10, 60_000);
    let (report, progress) = controller_run(
        &script("x = close\nplot(x)\n"),
        &data,
        Limits::default(),
        &cancel,
        &[10],
    );
    assert_eq!(
        report.completeness,
        Completeness::Partial(Interruption::Cancelled)
    );
    assert_eq!(
        (report.summary.bars, report.summary.total_ns, progress),
        (0, 0, 0)
    );
    assert_eq!(report.summary.measured_executions, 0);
    assert!(!report.summary.cut_bar);
    assert_consistent(&report);
}

#[test]
fn a_run_with_no_time_left_counts_no_bar() {
    let data = bars(10, 60_000);
    let now = data.last().unwrap().close_time + 1;
    let mut config = config(&script("x = close\nplot(x)\n"), data);
    config.now_ms = now;
    config.limits.deadline_seconds = 0.0;
    let mut session = ProfileSession::start(config, Arc::new(|| {})).unwrap();
    let report = wait(&mut session).result.expect("a partial profile");
    assert_eq!(
        report.completeness,
        Completeness::Partial(Interruption::TimedOut)
    );
    assert_eq!((report.summary.bars, report.summary.total_ns), (0, 0));
    assert!(!report.summary.cut_bar);
    assert_consistent(&report);
}

#[test]
fn a_run_cancelled_between_bars_keeps_the_bars_it_finished() {
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let data = bars(10, 60_000);
    // Three bars run, the flag goes up, and the update for the rest stops before its first bar.
    let (report, progress) = controller_run(
        &script("x = close\nplot(x)\n"),
        &data,
        Limits::default(),
        &cancel,
        &[3, 10],
    );
    assert_eq!(
        report.completeness,
        Completeness::Partial(Interruption::Cancelled)
    );
    assert_eq!((report.summary.bars, progress), (3, 3));
    assert!(!report.summary.cut_bar, "no bar was cut short");
    assert_consistent(&report);
}

#[test]
fn a_bar_that_runs_out_of_time_is_kept_and_marked_cut() {
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let data = bars(10, 60_000);
    let limits = Limits {
        deadline_seconds: 0.01,
        ..Limits::default()
    };
    let (report, progress) = controller_run(
        &script("t = 0.0\nfor i = 0 to 1000000\n    t += i\nplot(t)\n"),
        &data,
        limits,
        &cancel,
        &[10],
    );
    assert_eq!(
        report.completeness,
        Completeness::Partial(Interruption::TimedOut)
    );
    assert_eq!(report.summary.bars, 1, "the bar that was cut short");
    assert_eq!(progress, 0, "and it is not a finished bar");
    assert!(report.summary.cut_bar);
    assert!(report.summary.measured_executions > 0);
    assert_consistent(&report);
}

#[test]
fn a_bar_that_never_ended_still_adds_up() {
    // What a panic leaves behind: a bar begun, regions open, no end_bar.
    let mut runtime = ProfileRuntime::with_clock(
        Arc::new(RegionTable::single_function()),
        Box::new(SteppingClock::new(STEP)),
    );
    runtime.begin_bar();
    assert!(runtime.enter_function(0, 1));
    assert!(runtime.enter_function(0, 2));
    let report = runtime.finish(Completeness::Partial(Interruption::Cancelled));
    assert_consistent(&report);
    assert_eq!(report.summary.bars, 0, "not a finished bar");
    assert!(report.summary.cut_bar);
    assert!(report.summary.total_ns >= report.summary.attributed_ns);
    assert!(report.summary.total_ns > 0, "its time is in the total");
}

#[test]
fn a_panic_inside_a_security_fetch_leaves_a_consistent_failed_report() {
    use crate::pine::runtime::support::{SecurityDataProvider, SecurityKey};

    struct Panics;
    impl SecurityDataProvider for Panics {
        fn candles(&self, _: &SecurityKey) -> Option<Vec<Kline>> {
            panic!("provider failure (expected by this test)");
        }
    }
    let data = bars(10, 60_000);
    let now = data.last().unwrap().close_time + 1;
    let mut config = config(
        &script("htf = request.security(\"OTHER\", \"5\", close)\nplot(htf)\n"),
        data,
    );
    config.now_ms = now;
    config.security_data = Some(Box::new(Panics));
    let mut session = ProfileSession::start(config, Arc::new(|| {})).unwrap();
    let report = wait(&mut session).result.expect("a report");
    assert!(matches!(
        report.completeness,
        Completeness::Partial(Interruption::Failed(_))
    ));
    assert_consistent(&report);
}

// MARK: The cost of measuring

#[test]
fn statements_and_calls_are_calibrated_and_charged_separately() {
    let mut runtime = ProfileRuntime::new(
        Arc::new(RegionTable::single_function()),
        Box::new(MonotonicClock::new()),
    );
    runtime.begin_bar();
    for _ in 0..300 {
        runtime.enter_function(0, 1);
        runtime.exit();
    }
    let added = runtime.end_bar(BarOutcome::Completed, false);
    let report = runtime.finish(Completeness::Complete);
    let summary = report.summary;
    assert!(summary.pair_cost_ns > 0 && summary.call_pair_cost_ns > 0);
    assert_eq!(
        summary.overhead_ns,
        300 * summary.call_pair_cost_ns,
        "calls are charged at the call cost, not the statement cost"
    );
    assert_eq!(
        added.as_nanos() as u64,
        summary.overhead_ns,
        "and the deadline gets back the same"
    );
}
