//! One `request.security` call reading several series, in a loop or through an argument that
//! changes, has to give what a call of its own for each series gives: on history, on live ticks and
//! on the bars that follow.

use std::collections::HashMap;

use crate::compiler::NoLibraries;
use crate::compiler::program::SymbolInfo;
use crate::runtime::execution::ExecutionController;
use crate::runtime::support::{ChartSpan, SecurityDataProvider, SecurityKey};
use crate::syntax::token::Limits;
use degenview_market_core::Kline;

const HOUR: i64 = 3_600_000;

fn candle(open_time: i64, length: i64, close: f64) -> Kline {
    Kline {
        open_time,
        close_time: open_time + length - 1,
        open: close - 1.0,
        high: close + 2.0,
        low: close - 2.0,
        close,
        volume: 1.0,
    }
}

fn price(symbol: &str, open_time: i64) -> f64 {
    let base = match symbol {
        "A" => 100.0,
        "B" => 2_000.0,
        _ => 30_000.0,
    };
    base + ((open_time / HOUR) * 7 % 23) as f64
}

struct Markets;

impl SecurityDataProvider for Markets {
    fn candles(&self, _key: &SecurityKey) -> Option<Vec<Kline>> {
        None
    }

    fn candles_over(&self, key: &SecurityKey, chart: ChartSpan) -> Option<Vec<Kline>> {
        let length = (key.interval * 1000.0) as i64;
        Some(
            (0..(chart.end_ms + length - 1) / length)
                .map(|index| {
                    let open = index * length;
                    candle(open, length, price(&key.symbol, open))
                })
                .collect(),
        )
    }
}

fn controller(body: &str) -> ExecutionController {
    ExecutionController::new(
        &format!("//@version=6\nindicator(\"T\")\n{body}"),
        HashMap::new(),
        SymbolInfo {
            ticker_id: "SELF".to_owned(),
            ..SymbolInfo::default()
        },
        None,
        Limits::default(),
        &NoLibraries,
        Some(Box::new(Markets)),
        None,
    )
    .expect("valid controller")
    .with_bar_seconds(3600.0)
}

/// Runs both scripts through a history load, two live ticks on each of the next bars and the close
/// of each, and holds their plots equal after every step.
fn assert_same(one: &str, each: &str) {
    let (mut one, mut each) = (controller(one), controller(each));
    let mut bars: Vec<Kline> = (0..30)
        .map(|hour| candle(hour * HOUR, HOUR, price("SELF", hour * HOUR)))
        .collect();
    let mut step = |bars: &[Kline], now: i64, when: &str| {
        let left = one.update(bars, None, now);
        let right = each.update(bars, None, now);
        assert!(left.error.is_none(), "{when}: {:?}", left.error);
        assert!(right.error.is_none(), "{when}: {:?}", right.error);
        assert_eq!(left.output.plots.len(), right.output.plots.len(), "{when}");
        for (index, (left, right)) in left
            .output
            .plots
            .iter()
            .zip(&right.output.plots)
            .enumerate()
        {
            assert_eq!(left.values, right.values, "{when}: plot {index}");
            assert!(left.values.iter().any(Option::is_some), "plot {index}");
        }
    };
    step(&bars, 29 * HOUR + 60_000, "history");
    for hour in 30..40 {
        bars.push(candle(hour * HOUR, HOUR, price("SELF", hour * HOUR)));
        step(&bars, hour * HOUR + 60_000, "first tick");
        bars.last_mut().expect("bar").close += 5.0;
        step(&bars, hour * HOUR + 120_000, "second tick");
        step(&bars, (hour + 1) * HOUR + 1, "close");
    }
}

#[test]
fn a_loop_over_series_matches_a_call_for_each() {
    for (call, pick) in [
        ("request.security(s, tf, close)", ""),
        ("request.security(s, tf, ta.sma(close, 3))", ""),
        (
            "request.security(s, tf, ta.cum(close), lookahead = barmerge.lookahead_on)",
            "",
        ),
        (
            "request.security(s, tf, close, gaps = barmerge.gaps_on)",
            "",
        ),
        ("request.security_lower_tf(s, \"15\", close)", "array.sum"),
    ] {
        let value = |s: &str, tf: &str| {
            let call = call
                .replace("(s,", &format!("({s},"))
                .replace(" tf,", &format!(" {tf},"));
            if pick.is_empty() {
                call
            } else {
                format!("{pick}({call})")
            }
        };
        let symbols = ["A", "B", "SELF"];
        let frames = ["60", "240"];
        let one = format!(
            "out = array.new_float()\n\
             for s in array.from(\"A\", \"B\", \"SELF\")\n    \
                 for tf in array.from(\"60\", \"240\")\n        \
                     array.push(out, {})\n{}",
            value("s", "tf"),
            (0..6)
                .map(|at| format!("plot(array.get(out, {at}))\n"))
                .collect::<String>()
        );
        let mut each = String::new();
        for s in symbols {
            for tf in frames {
                each += &format!(
                    "plot({})\n",
                    value(&format!("\"{s}\""), &format!("\"{tf}\""))
                );
            }
        }
        assert_same(&one, &each);
    }
}

#[test]
fn a_symbol_that_changes_between_bars_matches_a_call_for_each() {
    assert_same(
        "plot(request.security(bar_index % 5 < 2 ? \"A\" : \"B\", \"240\", ta.sma(close, 3)))",
        "a = request.security(\"A\", \"240\", ta.sma(close, 3))\n\
         b = request.security(\"B\", \"240\", ta.sma(close, 3))\n\
         plot(bar_index % 5 < 2 ? a : b)",
    );
}

#[test]
fn a_loop_inside_a_requested_expression_matches_a_call_for_each() {
    assert_same(
        "total() =>\n    sum = 0.0\n    for s in array.from(\"A\", \"B\")\n        \
             sum += request.security(s, \"240\", close)\n    sum\n\
         plot(request.security(\"SELF\", \"240\", total()))",
        "total() =>\n    request.security(\"A\", \"240\", close) + request.security(\"B\", \"240\", close)\n\
         plot(request.security(\"SELF\", \"240\", total()))",
    );
}

/// The bars the call skips count all the same: TradingView evaluates the expression on every bar.
#[test]
fn a_call_under_a_condition_matches_one_that_always_runs() {
    for (symbol, timeframe) in [("A", "240"), ("SELF", "240"), ("A", "60")] {
        let call = format!("request.security(\"{symbol}\", \"{timeframe}\", ta.sma(close, 3))");
        assert_same(
            &format!("v = 0.0\nif bar_index % 5 < 2\n    v := {call}\nplot(v)"),
            &format!("a = {call}\nplot(bar_index % 5 < 2 ? a : 0.0)"),
        );
    }
}

#[test]
fn a_finer_call_under_a_condition_matches_one_that_always_runs() {
    let call = "request.security_lower_tf(\"A\", \"15\", ta.sma(close, 9))";
    assert_same(
        &format!("v = 0.0\nif bar_index % 5 < 2\n    v := array.sum({call})\nplot(v)"),
        &format!("a = array.sum({call})\nplot(bar_index % 5 < 2 ? a : 0.0)"),
    );
}

/// Each intrabar is one more value of the requested series, those of bars that closed live too.
#[test]
fn a_finer_series_keeps_counting_on_live_bars() {
    let mut script = controller(
        "a = request.security_lower_tf(\"A\", \"15\", ta.cum(1.0))\nplot(array.first(a))",
    );
    let mut bars: Vec<Kline> = (0..30)
        .map(|hour| candle(hour * HOUR, HOUR, price("SELF", hour * HOUR)))
        .collect();
    script.update(&bars, None, 29 * HOUR + 60_000);
    for hour in 30..34 {
        bars.push(candle(hour * HOUR, HOUR, price("SELF", hour * HOUR)));
        script.update(&bars, None, hour * HOUR + 60_000);
    }
    let update = script.update(&bars, None, 34 * HOUR + 1);
    let expected: Vec<Option<f64>> = (0..34).map(|hour| Some(f64::from(4 * hour + 1))).collect();
    assert_eq!(update.output.plots[0].values, expected);
}

/// The newest candle of each series closes at 1.0 until `closed` is set, then at 2.0.
struct Forming(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl SecurityDataProvider for Forming {
    fn candles(&self, _key: &SecurityKey) -> Option<Vec<Kline>> {
        None
    }

    fn candles_over(&self, key: &SecurityKey, chart: ChartSpan) -> Option<Vec<Kline>> {
        let length = (key.interval * 1000.0) as i64;
        let count = (chart.end_ms + length - 1) / length;
        let closed = self.0.load(std::sync::atomic::Ordering::SeqCst);
        Some(
            (0..count)
                .map(|index| {
                    let newest = index + 1 == count;
                    candle(
                        index * length,
                        length,
                        if newest && !closed { 1.0 } else { 2.0 },
                    )
                })
                .collect(),
        )
    }
}

/// The close of a live bar takes in the candle as it ended, not as a tick last read it.
#[test]
fn a_finer_candle_read_forming_is_read_again_when_the_bar_closes() {
    let closed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut script = ExecutionController::new(
        "//@version=6\nindicator(\"T\")\na = request.security_lower_tf(\"A\", \"15\", ta.cum(close))\nplot(array.last(a))",
        HashMap::new(),
        SymbolInfo::default(),
        None,
        Limits::default(),
        &NoLibraries,
        Some(Box::new(Forming(closed.clone()))),
        None,
    )
    .expect("valid controller")
    .with_bar_seconds(3600.0);
    let bars: Vec<Kline> = (0..3).map(|hour| candle(hour * HOUR, HOUR, 1.0)).collect();
    script.update(&bars[..2], None, HOUR + 60_000);
    script.update(&bars, None, 2 * HOUR + 60_000);
    closed.store(true, std::sync::atomic::Ordering::SeqCst);
    let mut next = bars.clone();
    next.push(candle(3 * HOUR, HOUR, 1.0));
    let update = script.update(&next, None, 3 * HOUR + 60_000);
    // Twelve intrabars at 2.0, but for the one bar 1 closed on before the source had its end.
    assert_eq!(update.output.plots[0].values[2], Some(23.0));
}
