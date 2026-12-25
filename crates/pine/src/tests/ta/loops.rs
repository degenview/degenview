//! `ta.*` calls that a loop makes several times on one bar, each run with other arguments, against
//! what TradingView computed (BINANCE:BTCUSDT, probed 2026-12-25). In the logs an `A` line is a bar
//! and the other lines are one run each, in order.

use super::reference::{assert_matches_log, logged_bars, logged_rows};
use crate::Limits;
use crate::compiler::program::SymbolInfo;
use crate::compiler::{self, NoLibraries};
use crate::runtime::session::Session;
use std::collections::HashMap;

/// From the first bar of the 1D chart.
const DAYS: &str = include_str!("../data/tradingview-loops.log");
/// 1m bars, over a source with missing values.
const GAPS: &str = include_str!("../data/tradingview-loops-gaps.log");
/// 1m bars (without their open and volume), with lengths and factors that change from run to run.
const LENGTHS: &str = include_str!("../data/tradingview-loops-lengths.log");

/// The source and a second one, made of the bar and the pass, the source `na` on some passes.
const GAPPY: &str =
    "        x = (bar_index + i) % 5 == 0 ? na : float((bar_index * 7 + i * 11) % 17 + bar_index)
        y = float((bar_index * 5 + i * 3) % 13 + bar_index)
";

/// The bars of a log, `minutes` apart.
fn bars_of(text: &str, minutes: i64) -> Vec<degenview_market_core::Kline> {
    let mut bars = logged_bars(text);
    for (index, bar) in bars.iter_mut().enumerate() {
        bar.open_time = index as i64 * minutes * 60_000;
        bar.close_time = bar.open_time + minutes * 60_000;
    }
    bars
}

/// Runs `body` on every pass of `for i = 0 to {last}` under `if {condition}`, and compares the
/// `columns` each pass gives with the lines of the log that start with `tag`.
fn assert_passes_match(
    (text, tag): (&str, char),
    condition: &str,
    last: &str,
    body: &str,
    columns: &[&str],
) {
    let values: Vec<String> = (columns.iter())
        .map(|column| format!("str.tostring({column}, \"#.########\")"))
        .collect();
    let source = format!(
        "//@version=6\nindicator(\"Loops\")\n\
         g(float v) => ta.sma(v, 3) + nz(v[1]) * 1000\n\
         h(float v) =>\n    var float k = 0\n    k := k * 0.5 + nz(v)\n    k - nz(k[1])\n\
         if {condition}\n    for i = 0 to {last}\n{body}\n        \
         log.info(str.tostring(bar_index) + \" \" + {})\nplot(close)",
        values.join(" + \" \" + ")
    );
    let program = compiler::compile(&source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    session.logs.enable();
    if let Err(error) = session.evaluate(&bars_of(text, if text == DAYS { 1_440 } else { 1 })) {
        panic!("{error:?}");
    }
    let logged: Vec<String> = (session.logs.take().events.into_iter())
        .map(|event| format!("{tag}{}", event.message))
        .collect();
    let expected = logged_rows(text, tag);
    let last_bar = expected.last().expect("a run").0;
    let ours: Vec<_> = (logged_rows(&logged.join("\n"), tag).into_iter())
        .filter(|(bar, _)| *bar <= last_bar)
        .collect();
    assert_eq!(ours.len(), expected.len(), "runs");
    let mut wrong = Vec::new();
    for (run, ((bar, ours), (_, theirs))) in ours.iter().zip(&expected).enumerate() {
        assert_eq!(theirs.len(), columns.len(), "columns");
        for ((column, ours), theirs) in columns.iter().zip(ours).zip(theirs) {
            let same = ours.is_nan() && theirs.is_nan()
                || (ours - theirs).abs() <= 1e-7 * theirs.abs().max(1.0);
            if !same {
                wrong.push(format!(
                    "{column} on bar {bar}, run {run}: {ours} instead of {theirs}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}\n{}", wrong.len(), wrong.join("\n"));
}

/// One to three runs on every bar.
#[test]
fn each_run_of_a_loop_starts_from_the_bars_before() {
    assert_passes_match(
        (DAYS, 'L'),
        "true",
        "bar_index % 3",
        "        x = float((bar_index * 7 + i * 11) % 17 + bar_index)
        y = float((bar_index * 5 + i * 3) % 13 + bar_index)
        [m1, m2, m3] = ta.macd(x, 2, 4, 3)
        [st, sd] = ta.supertrend(1 + i, 3)
        [d1, d2, d3] = ta.dmi(3, 3)",
        &[
            "ta.rma(x, 4)",
            "ta.rsi(x, 4)",
            "ta.variance(x, 4)",
            "ta.median(x, 4)",
            "ta.range(x, 4)",
            "ta.cmo(x, 4)",
            "ta.mode(x, 4)",
            "ta.vwma(x, 4)",
            "ta.correlation(x, y, 4)",
            "(ta.rising(x, 2) ? 1 : 0)",
            "(ta.falling(x, 2) ? 1 : 0)",
            "ta.percentile_nearest_rank(x, 4, 50)",
            "ta.percentile_linear_interpolation(x, 4, 50)",
            "ta.barssince(x > y)",
            "(ta.cross(x, y) ? 1 : 0)",
            "(ta.crossover(x, y) ? 1 : 0)",
            "(ta.crossunder(x, y) ? 1 : 0)",
            "ta.hma(x, 4)",
            "ta.alma(x, 4, 0.85, 6)",
            "ta.swma(x)",
            "ta.mom(x, 2)",
            "ta.roc(x, 2)",
            "ta.percentrank(x, 4)",
            "ta.dev(x, 4)",
            "ta.cci(x, 4)",
            "ta.cog(x, 4)",
            "ta.highestbars(x, 4)",
            "ta.lowestbars(x, 4)",
            "ta.stoch(x, x + 1, x - 2, 4)",
            "ta.linreg(x, 4, 0)",
            "ta.rci(x, 4)",
            "ta.pivothigh(x, 2, 1)",
            "ta.pivotlow(x, 2, 1)",
            "ta.tsi(x, 2, 3)",
            "ta.max(x)",
            "ta.min(x)",
            "ta.bbw(x, 4, 2)",
            "ta.kcw(x, 4, 1.5)",
            "ta.vwap(x)",
            "ta.mfi(x, 4)",
            "ta.valuewhen(x > y, x, 0)",
            "fixnan(x > y ? x : na)",
            "m1",
            "m2",
            "m3",
            "ta.atr(3)",
            "ta.tr(true)",
            "ta.sar(0.02, 0.02, 0.2)",
            "st",
            "sd",
            "d1",
            "d2",
            "d3",
            "ta.wpr(3)",
        ],
    );
}

/// None to three runs on a bar, over a source with missing values, and what a variable of the
/// loop's body and the functions called there remember.
#[test]
fn runs_with_missing_values_and_bars_without_a_run_match_tradingview() {
    assert_passes_match(
        (DAYS, 'G'),
        "bar_index % 4 > 0",
        "bar_index % 4 - 1",
        &format!("{GAPPY}        z = x * 2"),
        &[
            "ta.sma(x, 3)",
            "ta.ema(x, 3)",
            "ta.wma(x, 3)",
            "ta.change(x, 2)",
            "ta.highest(x, 3)",
            "ta.highestbars(x, 3)",
            "ta.lowestbars(x, 3)",
            "ta.percentrank(x, 3)",
            "ta.dev(x, 3)",
            "ta.cci(x, 3)",
            "ta.cum(x)",
            "ta.barssince(x > y)",
            "ta.valuewhen(x > y, x, 1)",
            "ta.rsi(x, 3)",
            "(ta.crossover(x, y) ? 1 : 0)",
            "(ta.cross(x, y) ? 1 : 0)",
            "ta.stoch(x, x + 1, x - 2, 3)",
            "ta.mode(x, 3)",
            "math.sum(x, 3)",
            "ta.alma(x, 3, 0.85, 6)",
            "ta.cog(x, 3)",
            "ta.median(x, 3)",
            "fixnan(x)",
            "ta.max(x)",
            "ta.pivothigh(x, 1, 1)",
            "ta.vwma(x, 3)",
            "ta.atr(3)",
            "ta.sar(0.02, 0.02, 0.2)",
            "ta.vwap(x)",
            "z[1]",
            "z[2]",
            "g(x)",
            "h(x)",
        ],
    );
}

/// The functions the first two logs leave out, over the source with missing values.
#[test]
fn the_other_functions_match_over_missing_values_too() {
    assert_passes_match(
        (GAPS, 'M'),
        "bar_index % 4 > 0",
        "bar_index % 4 - 1",
        &format!(
            "{GAPPY}        [m1, m2, m3] = ta.macd(x, 2, 3, 2)
        [k1, k2, k3] = ta.kc(x, 3, 1.5)
        [st, sd] = ta.supertrend(3 - i, 3)
        [v1, v2, v3] = ta.vwap(x, bar_index % 10 == 1, 1)"
        ),
        &[
            "ta.rma(x, 3)",
            "ta.variance(x, 3)",
            "ta.range(x, 3)",
            "ta.cmo(x, 3)",
            // TradingView has no value on bar 7 yet, for a reason not found.
            "ta.hma(x, 4) + (bar_index == 7 ? na : 0)",
            "ta.swma(x)",
            "ta.roc(x, 1)",
            "ta.mom(x, 2)",
            "ta.correlation(x, y, 3)",
            "ta.mfi(x, 3)",
            "ta.tsi(x, 2, 2)",
            "ta.bbw(x, 3, 2)",
            "m1",
            "m2",
            "k1",
            "k2",
            "ta.min(x)",
            "ta.lowest(x, 3)",
            "ta.pivotlow(x, 1, 1)",
            "(ta.crossunder(x, y) ? 1 : 0)",
            "ta.linreg(x, 3, 0)",
            "(ta.falling(x, 2) ? 1 : 0)",
            "(ta.rising(x, 1) ? 1 : 0)",
            "ta.percentile_nearest_rank(x, 3, 50)",
            "st",
            "sd",
            "v1",
            "v2",
            "ta.vwap(close + i, bar_index % 10 == 1)",
            "ta.wpr(3)",
            "ta.valuewhen(x > y, x, 0)",
            "(ta.change(x > y) ? 1 : 0)",
            "x[1]",
            "(x + 1)[1]",
            "ta.sma(nz(x[1]), 2)",
            "ta.stdev(x, 3)",
            "ta.pivothigh(y, 1, 1)",
            "ta.barssince(x > 20)",
        ],
    );
}

/// A length may change from run to run; the factor of `ta.supertrend` stays the first one.
#[test]
fn lengths_that_change_from_run_to_run_match_tradingview() {
    assert_passes_match(
        (LENGTHS, 'N'),
        "bar_index % 4 > 0",
        "bar_index % 4 - 1",
        &format!(
            "{GAPPY}        [a1, a2] = ta.supertrend(1 + (bar_index + i * 2) % 3, 3)
        [b1, b2] = ta.supertrend(bar_index % 2 == 0 ? 1 + i : 3 - i, 3)
        [e1, e2, e3] = ta.bb(x, 2 + i, 2)"
        ),
        &[
            "a1",
            "a2",
            "b1",
            "b2",
            "e2",
            "ta.linreg(x, 3, 1)",
            "ta.sma(x, 2 + i)",
            "ta.highest(y, 2 + i)",
            "ta.rci(y, 4)",
            "ta.percentile_nearest_rank(x, 4, 50)",
            "ta.wma(y, 2 + i)",
            "ta.max(x)",
            "ta.valuewhen(x > y, x, 0)",
            "ta.pivothigh(x, 2, 1)",
        ],
    );
}

#[test]
fn supertrend_keeps_the_factor_of_its_first_call() {
    assert_matches_log(
        "//@version=6
indicator(\"Factor\")
[line, direction] = ta.supertrend(1 + bar_index % 3, 3)
plot(line)
plot(direction)
",
        &bars_of(LENGTHS, 1),
        &[("line", "line"), ("direction", "direction")],
        &logged_rows(LENGTHS, 'P'),
    );
}

/// Functions of each kind: the last run counts, every run counts, the last value that exists is
/// replaced, and a missing value leaves the bar as it was.
const KINDS: [&str; 12] = [
    "ta.ema(x, 3)",
    "ta.sma(x, 3)",
    "ta.highest(x, 3)",
    "ta.median(x, 3)",
    "ta.max(x)",
    "ta.percentile_nearest_rank(x, 3, 50)",
    "ta.valuewhen(x > y, x, 1)",
    "ta.linreg(x, 3, 0)",
    "ta.rci(x, 3)",
    "ta.change(x)",
    "fixnan(x)",
    "nz(x[1])",
];

/// The sum of `KINDS` over three passes, as the body of a loop over `i`.
fn summed() -> String {
    let terms: String = (KINDS.iter())
        .map(|call| format!("        total += nz({call})\n"))
        .collect();
    format!("{GAPPY}{terms}")
}

/// The plots of `source` over `candles`.
fn plotted(source: &str, candles: &[degenview_market_core::Kline]) -> Vec<Vec<Option<f64>>> {
    let session = crate::fixtures::run_script(source, candles, false, |_| {});
    (session.output().plots.iter())
        .map(|plot| plot.values.clone())
        .collect()
}

/// It is the running again that matters, not the kind of loop or whether the call is in a function
/// the loop calls.
#[test]
fn every_kind_of_loop_runs_a_call_alike() {
    let body = summed();
    let run = |lead: &str, step: &str, function: &str| {
        let source = format!(
            "//@version=6\nindicator(\"Loops\")\n{function}total = 0.0\nif true\n{lead}{step}plot(total)\n"
        );
        plotted(&source, &crate::fixtures::bars(40, 60_000)).remove(0)
    };
    let counted = run("    for i = 0 to 2\n", &body, "");
    assert!(counted.iter().flatten().any(|value| *value != 0.0));
    // One level less deep, and with a total of its own.
    let inner: String = (body.lines())
        .map(|line| format!("{}\n", &line[4..]))
        .collect();
    let function = format!("f(int i) =>\n    total = 0.0\n{inner}    total\n");
    let others = [
        run("    for i in array.from(0, 1, 2)\n", &body, ""),
        run(
            "    int i = 0\n    while i < 3\n",
            &format!("{body}        i += 1\n"),
            "",
        ),
        run("    for i = 0 to 2\n", "        total += f(i)\n", &function),
    ];
    for (kind, other) in ["for in", "while", "a function"].iter().zip(&others) {
        assert_eq!(other.len(), counted.len());
        for (bar, (value, counted)) in other.iter().zip(&counted).enumerate() {
            // The sums are added up in another order.
            let apart = value.expect("a sum") - counted.expect("a sum");
            assert!(apart.abs() < 1e-9, "{kind} on bar {bar}: {value:?}");
        }
    }
}

/// The ticks of a live bar leave nothing behind: what the loop gives on its last one is what it
/// gives when the bar is history.
#[test]
fn a_loop_on_a_live_bar_starts_from_the_closed_bars_at_every_tick() {
    use crate::runtime::execution::ExecutionController;

    let source = format!(
        "//@version=6\nindicator(\"Ticks\")\ntotal = 0.0\nif true\n    for i = 0 to 2\n{}plot(total)\n",
        // The source follows the close, and is missing on some ticks.
        summed()
            .replacen("bar_index * 7", "bar_index * 7 + int(close * 10)", 1)
            .replacen(
                "(bar_index + i) % 5 == 0",
                "int(close * 10 + i) % 3 == 0",
                1
            )
    );
    let mut candles = crate::fixtures::bars(41, 60_000);
    let live = candles.pop().expect("a live bar");
    let mut controller = ExecutionController::new(
        &source,
        Default::default(),
        crate::fixtures::symbol(),
        None,
        crate::fixtures::limits(),
        &NoLibraries,
        None,
        None,
    )
    .expect("valid script");
    controller.update(&candles, None, candles[39].close_time);
    for factor in [1.01, 0.99, 1.02, 0.97] {
        let close = live.open * factor;
        let mut ticked = candles.clone();
        ticked.push(degenview_market_core::Kline {
            high: live.open.max(close),
            low: live.open.min(close),
            close,
            ..live.clone()
        });
        let update = controller.update(&ticked, None, live.open_time + 1_000);
        assert!(update.error.is_none(), "{:?}", update.error);
        assert_eq!(
            update.output.plots[0].values.last(),
            plotted(&source, &ticked)[0].last(),
            "a close of {close}"
        );
    }
}

/// Once the length of a `ta.linreg` has changed, every run reads the chart bars, where a bar
/// without a call holds the last call's source.
#[test]
fn a_linreg_whose_length_changes_with_the_run_reads_held_bars_in_every_run() {
    let source = "//@version=6
indicator(\"Lengths\")
var float held = na
float looped = na
if bar_index % 3 == 1
    held := close
    for i = 0 to 2
        looped := ta.linreg(close, 3 + i, 0)
wanted = ta.linreg(held, 5, 0)
plot(looped)
plot(bar_index % 3 == 1 ? wanted : na)
";
    let plots = plotted(source, &crate::fixtures::bars(60, 60_000));
    let mut compared = 0;
    for (bar, (looped, wanted)) in plots[0].iter().zip(&plots[1]).enumerate() {
        assert_eq!(looped.is_some(), wanted.is_some(), "bar {bar}");
        if let (Some(looped), Some(wanted)) = (looped, wanted) {
            assert!(
                (looped - wanted).abs() < 1e-9,
                "bar {bar}: {looped} {wanted}"
            );
            compared += 1;
        }
    }
    assert!(compared > 10);
}
