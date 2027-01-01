//! Requests for a timeframe finer than the chart's.

use super::*;

#[test]
fn security_to_a_finer_timeframe_reads_the_last_intrabar() {
    let mut provider = TestProvider::default();
    provider.candles.insert(
        SecurityKey {
            symbol: String::new(),
            interval: 15.0,
            depth: SeriesDepth::Chart,
        },
        vec![
            bar(60_000, 1.0),
            bar(75_000, 2.0),
            bar(90_000, 3.0),
            bar(105_000, 4.0),
        ],
    );
    let chart = [bar(0, 10.0), bar(60_000, 11.0)];
    let source = "//@version=6\nindicator(\"T\")\nx = request.security(syminfo.tickerid, \"15S\", close)\nplot(x)";
    let output = run(source, provider, &chart);
    // The second bar's last 15s intrabar closes at 4; the first bar has none.
    assert_eq!(output.plots[0].values.last(), Some(&Some(4.0)));
    assert_eq!(output.plots[0].values.first(), Some(&None));
    // Without finer candles the run fails (the helper swallows the error): nothing is plotted.
    let missing = run(source, TestProvider::default(), &chart);
    assert!(
        missing
            .plots
            .iter()
            .all(|plot| plot.values.iter().all(Option::is_none))
    );
}

#[test]
fn security_lower_tf_serves_another_symbols_intrabars() {
    let mut provider = TestProvider::default();
    provider.candles.insert(
        SecurityKey {
            symbol: "ETHUSDT".to_owned(),
            interval: 15.0,
            depth: SeriesDepth::Chart,
        },
        vec![bar(60_000, 5.0), bar(75_000, 6.0), bar(90_000, 7.0)],
    );
    let chart = [bar(0, 10.0), bar(60_000, 11.0)];
    let output = run(
        "//@version=6\nindicator(\"T\")\nplot(array.sum(request.security_lower_tf(\"ETHUSDT\", \"15S\", close)))",
        provider,
        &chart,
    );
    assert_eq!(output.plots[0].values, [Some(0.0), Some(18.0)]);
}

#[test]
fn a_function_returning_a_tuple_gives_one_array_per_value() {
    let mut provider = TestProvider::default();
    provider.candles.insert(
        SecurityKey {
            symbol: String::new(),
            interval: 15.0,
            depth: SeriesDepth::Chart,
        },
        vec![
            bar(60_000, 1.0),
            bar(75_000, 2.0),
            bar(90_000, 3.0),
            bar(105_000, 4.0),
        ],
    );
    let chart = [bar(0, 10.0), bar(60_000, 11.0)];
    let output = run(
        "//@version=6\nindicator(\"T\")\npair() =>\n    [close, close * 2]\n\
         [first, second] = request.security_lower_tf(syminfo.tickerid, \"15S\", pair())\n\
         plot(array.sum(first))\nplot(array.sum(second))",
        provider,
        &chart,
    );
    // The first bar has no intrabars: both arrays are empty. The second sums 1 + 2 + 3 + 4 and double.
    assert_eq!(output.plots[0].values, [Some(0.0), Some(10.0)]);
    assert_eq!(output.plots[1].values, [Some(0.0), Some(20.0)]);
}

#[test]
fn security_lower_tf_serves_intrabars() {
    let mut provider = TestProvider::default();
    provider.candles.insert(
        SecurityKey {
            symbol: String::new(),
            interval: 15.0,
            depth: SeriesDepth::Chart,
        },
        vec![
            bar(60_000, 1.0),
            bar(75_000, 2.0),
            bar(90_000, 3.0),
            bar(105_000, 4.0),
        ],
    );
    let chart = [bar(0, 10.0), bar(60_000, 11.0)];
    let output = run(
        "//@version=6\nindicator(\"T\")\nx = array.sum(request.security_lower_tf(syminfo.tickerid, \"15S\", close))\nplot(x)",
        provider,
        &chart,
    );
    // On the second bar the four 15s intrabars sum to 1 + 2 + 3 + 4.
    assert_eq!(output.plots[0].values.last(), Some(&Some(10.0)));
}

#[test]
fn security_to_a_finer_timeframe_with_lookahead_reads_the_first_intrabar() {
    // TradingView, probe S1: an AAPL 1D chart reads a "60" request's last candle of the day
    // (15:30), and its first one (9:30) with lookahead_on.
    let provider = || finer_candles(15.0, 60_000, 105_000);
    let chart = [bar(0, 10.0), bar(60_000, 11.0)];
    let source = |lookahead: &str| {
        format!(
            "//@version=6\nindicator(\"T\")\nplot(request.security(syminfo.tickerid, \"15S\", close{lookahead}))"
        )
    };
    let off = run(&source(""), provider(), &chart);
    assert_eq!(off.plots[0].values.last(), Some(&Some(105_000.0)));
    let on = run(
        &source(", lookahead = barmerge.lookahead_on"),
        provider(),
        &chart,
    );
    assert_eq!(on.plots[0].values.last(), Some(&Some(60_000.0)));
}

#[test]
fn a_finer_requests_last_confirmed_history_candle_is_the_last_to_close_before_the_load() {
    // TradingView, probe S2 (BTCUSDT 4h, loaded at 13:57 inside the live bar 12:00-16:00): of
    // the 15m candles of the live bar the 13:30 one is the last confirmed history candle, the
    // 13:45 one forming at the load is the last and the only realtime one; the chart's last
    // history bar has none of them.
    let hour = 3_600_000;
    let minute = 60_000;
    let chart = hourly_chart(0, 4);
    let provider = finer_candles(900.0, 0, 4 * hour + 30 * minute);
    let plots = loaded(
        "plot(array.indexof(request.security_lower_tf(syminfo.tickerid, \"15\", barstate.islastconfirmedhistory ? 1.0 : 0.0), 1.0))\n\
         plot(array.indexof(request.security_lower_tf(syminfo.tickerid, \"15\", barstate.islast ? 1.0 : 0.0), 1.0))\n\
         plot(array.indexof(request.security_lower_tf(syminfo.tickerid, \"15\", barstate.isrealtime ? 1.0 : 0.0), 1.0))",
        provider,
        &chart,
        3_600.0,
        Some((bar(4 * hour, 1.0), 4 * hour + 40 * minute)),
    );
    let flagged = |plot: usize, at: usize| plots[plot][at];
    for plot in 0..3 {
        assert_eq!(
            flagged(plot, 3),
            Some(-1.0),
            "the last history bar, plot {plot}"
        );
    }
    assert_eq!(
        flagged(0, 4),
        Some(1.0),
        "last confirmed history: the 4:15 candle"
    );
    assert_eq!(flagged(1, 4), Some(2.0), "last: the 4:30 candle");
    assert_eq!(
        flagged(2, 4),
        Some(2.0),
        "realtime: the 4:30 candle forming at the load"
    );
}

#[test]
fn a_finer_request_on_a_live_bar_reads_the_first_intrabar_with_lookahead_on_and_the_latest_without()
{
    // TradingView, probe S3 (BTCUSDT 5m, a "1" request, 2026-11-24): on the live bar the request
    // with lookahead_on returns the chart bar's FIRST 1m candle at every tick, both for a bar
    // the script was loaded inside and for one that opened while it ran; without lookahead it
    // follows the latest candle. (The Pine docs say a realtime bar returns the latest intrabar
    // whatever the setting; the measurement does not.)
    let hour = 3_600_000;
    let minute = 60_000;
    let source = |lookahead: &str| {
        format!("plot(request.security(syminfo.tickerid, \"15\", close{lookahead}))")
    };
    let read = |lookahead: &str| {
        loaded(
            &source(lookahead),
            finer_candles(900.0, 0, 4 * hour + 30 * minute),
            &hourly_chart(0, 4),
            3_600.0,
            Some((bar(4 * hour, 1.0), 4 * hour + 40 * minute)),
        )
    };
    // The candles' close is their open time: the live bar holds the 4:00, 4:15 and 4:30 ones.
    let latest = read("");
    assert_eq!(latest[0][4], Some((4 * hour + 30 * minute) as f64));
    let first = read(", lookahead = barmerge.lookahead_on");
    assert_eq!(first[0][4], Some((4 * hour) as f64));
}

/// Both calls read another symbol's intrabars: what the expression logs names that symbol, not the
/// chart's.
#[test]
fn a_log_line_from_another_symbols_intrabars_names_that_symbol() {
    let minute = |open_time: i64, close: f64| Kline {
        close_time: open_time + 59_999,
        ..bar(open_time, close)
    };
    for call in [
        "request.security(\"ETHUSDT\", \"15S\", noted())",
        "array.sum(request.security_lower_tf(\"ETHUSDT\", \"15S\", noted()))",
    ] {
        let mut provider = TestProvider::default();
        provider.candles.insert(
            SecurityKey {
                symbol: "ETHUSDT".to_owned(),
                interval: 15.0,
                depth: SeriesDepth::Chart,
            },
            vec![bar(60_000, 5.0), bar(75_000, 6.0)],
        );
        let program = compiler::compile(
            &format!(
                "//@version=6\nindicator(\"T\")\nnoted() =>\n    log.info(\"here\")\n    close\nplot({call})"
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
            Some(Box::new(provider)),
            None,
        );
        session.logs.enable();
        session
            .load_history(&[minute(0, 10.0), minute(60_000, 11.0)], None, None)
            .expect("runs");
        let events = session.logs.take().events;
        assert_eq!(events.len(), 2, "{call}");
        for event in events {
            let request = event.request.expect("written by the request");
            assert_eq!(request.symbol, "ETHUSDT", "{call}");
            assert_eq!(request.interval_seconds, 15.0, "{call}");
        }
    }
}
