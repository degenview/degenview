//! One call site reading many series, and the arguments it has to keep the same.

use super::*;
use crate::runtime::request::arguments::calc_bars_count;
use crate::runtime::support::MAX_SERIES_CANDLES;
use crate::runtime::value::RuntimeValue;

#[test]
fn calc_bars_count_is_read_once_and_bounded() {
    let count = |value: RuntimeValue| {
        calc_bars_count(&HashMap::from([("calc_bars_count".to_owned(), value)]))
    };
    assert_eq!(count(RuntimeValue::Int(5)), 5);
    assert_eq!(count(RuntimeValue::Int(-3)), 0);
    assert_eq!(count(RuntimeValue::Int(i64::MAX)), MAX_SERIES_CANDLES);
    assert_eq!(count(RuntimeValue::Na), 0);
    assert_eq!(calc_bars_count(&HashMap::new()), 0);
}

/// Three symbols of one-minute candles closing at 100.., 200.. and 300..
fn three_symbols() -> TestProvider {
    let mut provider = TestProvider::default();
    for (symbol, base) in [("A", 100.0), ("B", 200.0), ("C", 300.0)] {
        for interval in [60.0, 30.0] {
            provider.candles.insert(
                SecurityKey {
                    symbol: symbol.to_owned(),
                    interval,
                    depth: SeriesDepth::Chart,
                },
                vec![
                    bar(0, base),
                    bar(60_000, base + 1.0),
                    bar(120_000, base + 2.0),
                ],
            );
        }
    }
    provider
}

fn last_values(body: &str) -> Vec<Option<f64>> {
    let chart = [bar(0, 1.0), bar(60_000, 2.0), bar(120_000, 3.0)];
    let source = format!("//@version=6\nindicator(\"T\")\n{body}");
    run(&source, three_symbols(), &chart)
        .plots
        .iter()
        .map(|plot| plot.values.last().copied().flatten())
        .collect()
}

#[test]
fn one_request_in_a_loop_reads_each_symbol() {
    let values = last_values(
        "symbols = array.from(\"A\", \"B\", \"C\")\n\
         out = array.new_float()\n\
         for symbol in symbols\n    \
             array.push(out, request.security(symbol, \"1\", close))\n\
         plot(array.get(out, 0))\nplot(array.get(out, 1))\nplot(array.get(out, 2))",
    );
    assert_eq!(values, [Some(102.0), Some(202.0), Some(302.0)]);
}

#[test]
fn one_request_reads_each_timeframe_and_option() {
    let values = last_values(
        "one(tf, ahead) => request.security(syminfo.tickerid, tf, bar_index, lookahead = ahead)\n\
         out = array.new_float()\n\
         for tf in array.from(\"1\", \"3\")\n    \
             array.push(out, one(tf, barmerge.lookahead_on))\n\
         plot(array.get(out, 0))\nplot(array.get(out, 1))",
    );
    assert_eq!(values, [Some(2.0), Some(0.0)]);
}

#[test]
fn one_lower_timeframe_request_in_a_loop_reads_each_symbol() {
    let values = last_values(
        "out = array.new_float()\n\
         for symbol in array.from(\"A\", \"B\")\n    \
             array.push(out, array.last(request.security_lower_tf(symbol, \"30S\", close)))\n\
         plot(array.get(out, 0))\nplot(array.get(out, 1))",
    );
    assert_eq!(values, [Some(102.0), Some(202.0)]);
}

/// A series the call turns to on a later bar builds its history from the start, and the one it
/// left keeps its own.
#[test]
fn a_request_that_changes_symbol_between_bars_keeps_each_history() {
    let values =
        last_values("plot(request.security(bar_index == 1 ? \"B\" : \"A\", \"1\", ta.cum(close)))");
    assert_eq!(values, [Some(303.0)]);
}

#[test]
fn a_simple_argument_that_changes_is_refused() {
    for (name, argument) in [
        ("security", "calc_bars_count = bar_index + 1"),
        (
            "security",
            "gaps = bar_index == 0 ? barmerge.gaps_on : barmerge.gaps_off",
        ),
        (
            "security",
            "lookahead = bar_index == 0 ? barmerge.lookahead_on : barmerge.lookahead_off",
        ),
        ("security_lower_tf", "calc_bars_count = bar_index + 1"),
    ] {
        let program = compiler::compile(
            &format!(
                "//@version=6\nindicator(\"T\")\nx = request.{name}(syminfo.tickerid, \"1\", close, {argument})"
            ),
            Limits::default(),
            &NoLibraries,
        );
        let mut session = Session::new(
            program,
            HashMap::new(),
            Limits::default(),
            None,
            SymbolInfo::default(),
            None,
            None,
        );
        let mut run = |minute: i64| {
            session.execute(
                BarEvent {
                    candle: bar(minute * 60_000, 1.0),
                    phase: BarPhase::Historical,
                },
                minute == 1,
                None,
            )
        };
        assert!(run(0).is_ok(), "{argument}");
        let error = format!("{:?}", run(1).expect_err(argument));
        assert!(error.contains("PINE4046"), "{argument}: {error}");
    }
}
