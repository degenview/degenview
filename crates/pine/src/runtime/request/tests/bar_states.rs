//! `barstate.*`, `bar_index` and `timeframe.change` inside a request.

use super::*;

#[test]
fn bar_index_in_a_request_counts_from_zero() {
    // 4h candles complete on chart bars 3, 7 and 11.
    let values = plotted(
        "plot(request.security(syminfo.tickerid, \"240\", bar_index))",
        &hourly_chart(0, 12),
    );
    assert_eq!(values[3], Some(0.0));
    assert_eq!(values[7], Some(1.0));
    assert_eq!(values[11], Some(2.0));
}

#[test]
fn barstate_isfirst_in_a_request_is_true_on_its_first_bar_only() {
    let values = plotted(
        "plot(request.security(syminfo.tickerid, \"240\", barstate.isfirst ? 1.0 : 0.0))",
        &hourly_chart(0, 12),
    );
    assert_eq!(values[3], Some(1.0));
    assert_eq!(values[7], Some(0.0));
}

#[test]
fn timeframe_change_is_false_on_the_charts_first_bar() {
    let chart = hourly_chart(13, 16);
    let values = plotted("plot(timeframe.change(\"1D\") ? 1.0 : 0.0)", &chart);
    assert_eq!(values[0], Some(0.0), "hour 13 opens mid-day");
    assert_eq!(values[10], Some(0.0));
    assert_eq!(values[11], Some(1.0), "hour 24 opens a day");
}

#[test]
fn timeframe_change_in_a_request_is_false_on_the_series_first_bar() {
    // 4h candles open at hours 12, 16, 20 and 24 and complete on chart bars 2, 6, 10 and 14.
    let values = plotted(
        "plot(request.security(syminfo.tickerid, \"240\", timeframe.change(\"1D\") ? 1.0 : 0.0))",
        &hourly_chart(13, 16),
    );
    assert_eq!(values[2], Some(0.0), "the requested series' first candle");
    assert_eq!(values[10], Some(0.0), "20:00 is the same day as 16:00");
    assert_eq!(values[14], Some(1.0), "24:00 opens a day");
}

#[test]
fn barstate_islast_in_a_request_holds_for_the_candle_with_the_charts_last_bar() {
    let request = |bars: i64| {
        plotted(
            "plot(request.security(syminfo.tickerid, \"240\", barstate.islast ? 1.0 : 0.0))",
            &hourly_chart(0, bars),
        )
    };
    let values = request(12);
    assert_eq!(
        values[7],
        Some(0.0),
        "the candle at hours 4-7 is not the last"
    );
    assert_eq!(
        values[11],
        Some(1.0),
        "the candle at hours 8-11 holds the last bar"
    );
    // A last bar in the middle of a candle: the developing candle (lookahead on) is the last.
    let developing = plotted(
        "plot(request.security(syminfo.tickerid, \"240\", barstate.islast ? 1.0 : 0.0, lookahead = barmerge.lookahead_on))",
        &hourly_chart(0, 10),
    );
    assert_eq!(developing[5], Some(0.0));
    assert_eq!(developing[9], Some(1.0));
}

/// The request's bar states as one number: islast 1, isconfirmed 2, ishistory 4, isrealtime 8,
/// islastconfirmedhistory 16, isnew 32 (the masks TradingView probes R3 and R4 read).
const BAR_STATES: &str = "states() => (barstate.islast ? 1 : 0) + (barstate.isconfirmed ? 2 : 0) + (barstate.ishistory ? 4 : 0) + (barstate.isrealtime ? 8 : 0) + (barstate.islastconfirmedhistory ? 16 : 0) + (barstate.isnew ? 32 : 0)\n";

fn request_states(lookahead: &str) -> String {
    format!(
        "{BAR_STATES}plot(request.security(syminfo.tickerid, \"1D\", states(), lookahead = barmerge.{lookahead}))"
    )
}

#[test]
fn the_incomplete_final_candle_of_a_closed_history_is_history_and_not_confirmed() {
    // TradingView (probes R3-R5, 2026-11-23, XETR:SAP and BATS:AAPL 1D, request "1M"): the final
    // month reads islast 1, isconfirmed 0, ishistory 1, isrealtime 0 and not the last confirmed
    // one, from every chart bar inside it. Probes A and B (2026-11-21) read ishistory 0; that did
    // not reproduce.
    let flags = |name: &str| {
        plotted_as_history(
            &format!(
                "plot(request.security(syminfo.tickerid, \"1D\", barstate.{name} ? 1.0 : 0.0, lookahead = barmerge.lookahead_on))"
            ),
            &hourly_chart(0, 30),
        )[27]
    };
    assert_eq!(flags("islast"), Some(1.0));
    assert_eq!(flags("isconfirmed"), Some(0.0));
    assert_eq!(flags("ishistory"), Some(1.0));
    assert_eq!(flags("isrealtime"), Some(0.0));
    assert_eq!(flags("islastconfirmedhistory"), Some(0.0));
    assert_eq!(flags("isnew"), Some(1.0));
}

/// `source` over `history` loaded as one run with a live bar to follow, then the live bar's
/// first tick and a second one.
fn plotted_with_a_live_bar(source: &str, history: &[Kline], live: Kline) -> Vec<Option<f64>> {
    let body = format!("//@version=6\nindicator(\"T\")\n{source}");
    let program = compiler::compile(&body, Limits::default(), &NoLibraries);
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
        .load_history(history, Some(&live), Some(3600.0))
        .expect("history");
    for is_new in [true, false] {
        session
            .execute(
                BarEvent {
                    candle: live.clone(),
                    phase: BarPhase::RealtimeTick { is_new },
                },
                true,
                None,
            )
            .expect("tick");
    }
    session.output().plots[0].values.clone()
}

#[test]
fn a_request_with_a_live_bar_reads_history_inside_the_candle_and_realtime_on_the_live_bar() {
    // TradingView (probe R3, BTCUSDT 4h, request "D" lookahead_on, 2026-11-23): history bars
    // inside the candle the live bar is in read islast 1, ishistory 1, isnew 1 (37); the live bar
    // reads islast 1, isrealtime 1 (9); a completed candle reads 54.
    let values = plotted_with_a_live_bar(
        &request_states("lookahead_on"),
        &hourly_chart(0, 29),
        bar(29 * 3_600_000, 30.0),
    );
    assert_eq!(values[5], Some(54.0));
    assert_eq!(values[26], Some(37.0));
    assert_eq!(values[28], Some(37.0));
    assert_eq!(values[29], Some(9.0), "the live bar after its second tick");
}

#[test]
fn a_request_on_history_is_history_even_for_a_developing_candle() {
    let states = |state: &str| {
        plotted(
            &format!(
                "plot(request.security(syminfo.tickerid, \"240\", {state} ? 1.0 : 0.0, lookahead = barmerge.lookahead_on))"
            ),
            &hourly_chart(0, 8),
        )
    };
    assert_eq!(states("barstate.ishistory")[5], Some(1.0));
    assert_eq!(states("barstate.isrealtime")[5], Some(0.0));
}

#[test]
fn a_request_on_a_live_tick_is_realtime() {
    let request = |state: &str| {
        plotted_after_each_tick(&format!(
            "plot(request.security(\"ETHUSDT\", \"1\", {state} ? 1.0 : 0.0))"
        ))
    };
    assert_eq!(request("barstate.isrealtime"), [Some(1.0), Some(1.0)]);
    assert_eq!(request("barstate.ishistory"), [Some(0.0), Some(0.0)]);
}

/// The first plot of `source` after `history` ran as history and `live` closed in real time.
fn plotted_live_close(
    source: &str,
    provider: TestProvider,
    history: &[Kline],
    live: Kline,
) -> Vec<Option<f64>> {
    let body = format!("//@version=6\nindicator(\"T\")\n{source}");
    let program = compiler::compile(&body, Limits::default(), &NoLibraries);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        Some(Box::new(provider)),
        None,
    );
    let bars = history
        .iter()
        .map(|bar| (bar.clone(), BarPhase::Historical))
        .chain([(live, BarPhase::RealtimeClose { is_new: true })]);
    let count = history.len() + 1;
    for (index, (candle, phase)) in bars.enumerate() {
        let _ = session.execute(BarEvent { candle, phase }, index + 1 == count, None);
    }
    session.output().plots[0].values.clone()
}

/// The first plot of `source` after each tick of the live bar `live`, which follows `history`.
fn plotted_per_live_tick(
    source: &str,
    history: &[Kline],
    live: Kline,
    ticks: &[bool],
) -> Vec<Option<f64>> {
    let body = format!("//@version=6\nindicator(\"T\")\n{source}");
    let program = compiler::compile(&body, Limits::default(), &NoLibraries);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        Some(Box::new(TestProvider::default())),
        None,
    );
    for candle in history {
        let _ = session.execute(
            BarEvent {
                candle: candle.clone(),
                phase: BarPhase::Historical,
            },
            false,
            None,
        );
    }
    ticks
        .iter()
        .map(|&is_new| {
            let _ = session.execute(
                BarEvent {
                    candle: live.clone(),
                    phase: BarPhase::RealtimeTick { is_new },
                },
                true,
                None,
            );
            session.output().plots[0].values.last().copied().flatten()
        })
        .collect()
}

#[test]
fn barstate_isnew_in_a_request_is_true_on_history_and_on_the_first_tick_of_a_candle_it_opens() {
    let source = "plot(request.security(syminfo.tickerid, \"240\", barstate.isnew ? 1.0 : 0.0))";
    let history = plotted(source, &hourly_chart(0, 12));
    assert_eq!(&history[3], &Some(1.0));
    assert_eq!(&history[7], &Some(1.0));
    assert_eq!(&history[11], &Some(1.0));
    // The live bar at hour 4 opens the 4h candle at hour 4: new on its first tick only.
    let opening = plotted_per_live_tick(
        source,
        &hourly_chart(0, 4),
        bar(4 * 3_600_000, 5.0),
        &[true, false, false],
    );
    assert_eq!(opening, [Some(1.0), Some(0.0), Some(0.0)]);
}

#[test]
fn barstate_isnew_in_a_request_is_false_on_a_chart_bar_inside_a_candle_that_opened_earlier() {
    // The live bar at hour 5 sits inside the 4h candle that opened at hour 4.
    let values = plotted_per_live_tick(
        "plot(request.security(syminfo.tickerid, \"240\", barstate.isnew ? 1.0 : 0.0))",
        &hourly_chart(0, 5),
        bar(5 * 3_600_000, 6.0),
        &[true, false],
    );
    assert_eq!(values, [Some(0.0), Some(0.0)]);
}

#[test]
fn a_request_first_reached_on_a_live_close_replays_older_candles_as_history() {
    // ETHUSDT's hourly candles 0-3 all end by the live chart bar's close, and the request is
    // first reached on it: only the candle that opens with the chart bar is realtime.
    let candles = hourly_chart(0, 4);
    let mut provider = TestProvider::default();
    provider.candles.insert(
        SecurityKey {
            symbol: "ETHUSDT".to_owned(),
            interval: 3600.0,
            depth: SeriesDepth::Chart,
        },
        candles.clone(),
    );
    let values = plotted_live_close(
        "plot(barstate.isrealtime ? request.security(\"ETHUSDT\", \"60\", ta.cum(barstate.isrealtime ? 1.0 : 0.0)) : na)",
        provider,
        &candles[..3],
        candles[3].clone(),
    );
    assert_eq!(values.last(), Some(&Some(1.0)));
}

#[test]
fn a_candle_completed_late_on_a_live_bar_is_history() {
    // The chart has no 03:00 bar, so the 00:00 4h candle is completed when the live 04:00 bar
    // arrives; it is history, and only the developing 04:00 candle is realtime.
    let history: Vec<Kline> = [0, 1, 2]
        .into_iter()
        .map(|hour| bar(hour * 3_600_000, 1.0 + hour as f64))
        .collect();
    let values = plotted_live_close(
        "plot(request.security(syminfo.tickerid, \"240\", ta.cum(barstate.isrealtime ? 1.0 : 0.0)))",
        TestProvider::default(),
        &history,
        bar(4 * 3_600_000, 5.0),
    );
    assert_eq!(values.last(), Some(&Some(1.0)));
}

#[test]
fn barstate_islast_in_a_request_holds_when_the_chart_bar_length_does_not_divide_the_day() {
    // 5h bars: the one at 20:00 ends at midnight, where the 5h candle is cut.
    let chart: Vec<Kline> = [0, 5, 10, 15, 20]
        .into_iter()
        .map(|hour| bar(hour * 3_600_000, 1.0 + hour as f64))
        .collect();
    for state in ["barstate.islast", "barstate.islastconfirmedhistory"] {
        let values = plotted(
            &format!("plot(request.security(syminfo.tickerid, \"300\", {state} ? 1.0 : 0.0))"),
            &chart,
        );
        assert_eq!(values[3], Some(0.0), "{state} on the 15:00 candle");
        assert_eq!(values[4], Some(1.0), "{state} on the 20:00 candle");
    }
}

#[test]
fn the_last_confirmed_history_candle_of_a_request_is_the_last_one_that_closed_with_the_history() {
    // TradingView (probe P12, 2026-11-21): on the chart's last history bar, `"1D"` returns the
    // last completed day, and that day is the request's last confirmed history bar.
    let lch = |expression: &str, bars: i64| {
        plotted_as_history(
            &format!(
                "plot(request.security(syminfo.tickerid, \"{expression}\", barstate.islastconfirmedhistory ? 1.0 : 0.0))"
            ),
            &hourly_chart(0, bars),
        )
    };
    // Hours 0-29: day 0 closed at hour 24, day 1 is still running when the history ends.
    let days = lch("1D", 30);
    assert_eq!(days[22], None, "no day has closed yet");
    assert_eq!(days[23], Some(1.0), "day 0 closes with the chart's hour 23");
    assert_eq!(
        days[29],
        Some(1.0),
        "and is still what the last history bar reads"
    );
    // Hours 0-11: the 4h candle 8-12 ends with the history, the one before it does not.
    let hours = lch("240", 12);
    assert_eq!(hours[7], Some(0.0));
    assert_eq!(hours[11], Some(1.0));
}

#[test]
fn a_developing_candle_on_history_is_confirmed_when_it_closes_by_the_end_of_the_history() {
    // TradingView (probe R1, 4h BTCUSDT, `"D"` with lookahead on): every historical chart bar
    // reads 1, the developing day included; the final incomplete bucket reads 0 (probes A, B).
    let states = |lookahead: &str| {
        plotted_as_history(
            &format!(
                "plot(request.security(syminfo.tickerid, \"1D\", barstate.isconfirmed ? 1.0 : 0.0{lookahead}))"
            ),
            &hourly_chart(0, 30),
        )
    };
    // Hours 0-29: day 0 closes at hour 24, day 1 is still open when the history ends.
    let developing = states(", lookahead = barmerge.lookahead_on");
    assert_eq!(
        developing[5],
        Some(1.0),
        "day 0 develops, and closes inside the history"
    );
    assert_eq!(developing[23], Some(1.0));
    assert_eq!(
        developing[24],
        Some(0.0),
        "day 1 is still open when the history ends"
    );
    assert_eq!(developing[29], Some(0.0));
    let completed = states("");
    assert_eq!(completed[29], Some(1.0), "the last completed day");
}

#[test]
fn a_candle_developing_in_real_time_is_not_confirmed() {
    // The history ends at hour 5; the live bar sits inside the 4h candle of hours 4-8.
    let source = "//@version=6\nindicator(\"T\")\nplot(request.security(syminfo.tickerid, \"240\", barstate.isconfirmed ? 1.0 : 0.0, lookahead = barmerge.lookahead_on))";
    let program = compiler::compile(source, Limits::default(), &NoLibraries);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        Some(Box::new(TestProvider::default())),
        None,
    );
    session
        .load_history(
            &hourly_chart(0, 5),
            hourly_chart(5, 1).first(),
            Some(3600.0),
        )
        .expect("runs");
    let _ = session.execute(
        BarEvent {
            candle: bar(5 * 3_600_000, 6.0),
            phase: BarPhase::RealtimeTick { is_new: true },
        },
        true,
        None,
    );
    let values = &session.output().plots[0].values;
    assert_eq!(values.last(), Some(&Some(0.0)));
}

#[test]
fn the_last_candle_of_a_request_is_the_last_on_every_chart_bar_that_reads_it() {
    // TradingView, probes A, R3 and R4: a "D" request with lookahead_on reads the day still
    // forming with islast true on every chart bar of that day, not on the chart's last bar only.
    let chart = hourly_chart(0, 6);
    let plots = loaded(
        "plot(request.security(syminfo.tickerid, \"240\", barstate.islast ? 1.0 : 0.0, lookahead = barmerge.lookahead_on))",
        TestProvider::default(),
        &chart,
        3_600.0,
        None,
    );
    let flags: Vec<f64> = plots[0].iter().map(|value| value.unwrap()).collect();
    assert_eq!(flags, [0.0, 0.0, 0.0, 0.0, 1.0, 1.0]);
}

#[test]
fn timeframe_change_in_a_request_compares_with_the_request_sites_previous_bar() {
    // TradingView (probe R2, M1 and M2): the call keeps the bar it last ran on inside the
    // request too. It runs every third hour, so each run is compared with the one before:
    // 4-hour buckets open at hours 6, 9, 12, 18, 21 (day one) and 24, 30, 33, 36, 42, 45.
    let chart: Vec<Kline> = (0..48).map(|hour| bar(hour * 3_600_000, 1.0)).collect();
    let output = run(
        "//@version=6\nindicator(\"T\")\n\
         plot(ta.cum(request.security(syminfo.tickerid, \"60\", \
         hour % 3 == 0 ? (timeframe.change(\"240\") ? 1.0 : 0.0) : 0.0)))",
        TestProvider::default(),
        &chart,
    );
    assert_eq!(output.plots[0].values.last(), Some(&Some(11.0)));
}
