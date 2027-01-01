//! Requests on monthly charts, whose bars have no fixed length.

use super::*;

/// The first plot of `source` over `chart` as the app runs a monthly chart: one history load with
/// the chart's length fixed at Pine's 30-day month.
fn plotted_on_a_monthly_chart(source: &str, chart: &[Kline]) -> Vec<Option<f64>> {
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
    session.fixed_bar_seconds = Some(2_592_000.0);
    session.load_history(chart, None, None).expect("runs");
    session.output().plots[0].values.clone()
}

#[test]
fn a_monthly_request_on_a_monthly_chart_is_its_own_timeframe_whatever_the_last_months_length() {
    // The chart's length is read off its bars when the app does not state it: October to
    // November is 31 days, but a month is Pine's 30 and "M" is no finer than the chart
    // (real window, BTCUSDT 1M: the request was served from finer candles).
    let chart = monthly_chart(2026, 9, 3);
    let closes = plotted_as_history(
        "plot(request.security(syminfo.tickerid, \"M\", close))",
        &chart,
    );
    assert_eq!(closes, [Some(1.0), Some(2.0), Some(3.0)]);
    let length = plotted_as_history("plot(timeframe.in_seconds())", &chart);
    assert_eq!(length.last(), Some(&Some(2_592_000.0)));
}

#[test]
fn a_monthly_chart_completes_a_quarter_and_a_year_on_their_last_month() {
    // TradingView (probe R5, BTCUSDT 1M): the 3M and 12M candles arrive on the chart bar that
    // closes them. A 31-day month is longer than the chart's 30 days, so the bar's end, not its
    // open plus 30 days, says it closes the bucket.
    let quarter = plotted_on_a_monthly_chart(
        "plot(request.security(syminfo.tickerid, \"3M\", bar_index))",
        &monthly_chart(2023, 10, 6),
    );
    // Oct-Dec 2023 is candle 0, Jan-Mar 2024 candle 1: each is read from its last month on.
    assert_eq!(quarter[1], None, "Nov: the quarter is still open");
    assert_eq!(quarter[2], Some(0.0), "Dec closes Q4");
    assert_eq!(quarter[4], Some(0.0), "Feb still reads Q4");
    assert_eq!(quarter[5], Some(1.0), "Mar closes Q1");
    let year = plotted_on_a_monthly_chart(
        "plot(request.security(syminfo.tickerid, \"12M\", bar_index))",
        &monthly_chart(2022, 1, 24),
    );
    assert_eq!(year[10], None, "Nov 2022: the year is still open");
    assert_eq!(year[11], Some(0.0), "Dec 2022 closes 2022");
    assert_eq!(year[22], Some(0.0), "Nov 2023 still reads 2022");
    assert_eq!(year[23], Some(1.0), "Dec 2023 closes 2023");
}

#[test]
fn a_live_months_real_open_says_which_quarter_is_the_last() {
    // October 2023 to March 2024 as history, April's live bar after it. The chart's length is
    // Pine's 30 days, so "March 1 + 30 days" (how the live bar's open was once estimated) lies
    // inside March and made January-March the last quarter. April-June is.
    let live = Kline {
        open_time: month_start(2024, 4),
        close_time: month_start(2024, 5),
        ..bar(0, 10.0)
    };
    let plots = loaded(
        "plot(request.security(syminfo.tickerid, \"3M\", barstate.islast ? 1.0 : 0.0))\n\
         plot(request.security(syminfo.tickerid, \"3M\", barstate.islast ? 1.0 : 0.0, lookahead = barmerge.lookahead_on))\n\
         plot(last_bar_time)",
        TestProvider::default(),
        &monthly_chart(2023, 10, 6),
        2_592_000.0,
        Some((live, month_start(2024, 4) + 10 * 86_400_000)),
    );
    assert_eq!(
        plots[0][5],
        Some(0.0),
        "March closes Q1, which is not the last"
    );
    assert_eq!(
        plots[1][6],
        Some(1.0),
        "on the live bar April-June is the last"
    );
    let april = month_start(2024, 4) as f64;
    assert_eq!(
        plots[2][3],
        Some(april),
        "the live bar's open, from the first bar on"
    );
}

#[test]
fn a_monthly_bar_closes_when_the_next_one_opens() {
    // TradingView (BTCUSDT 1M): `time_close` of October's bar is November 1, not October 31.
    let closes = plotted_on_a_monthly_chart("plot(time_close)", &monthly_chart(2026, 9, 3));
    let at = |month: i64| Some(month_start(2026, month) as f64);
    assert_eq!(closes, [at(10), at(11), at(12)]);
}

#[test]
fn a_monthly_bar_reads_the_candles_of_its_own_month() {
    // TradingView, probe R5: a monthly bar is a nominal 30 days, and October's last day still
    // belongs to it.
    let chart = monthly_chart(2026, 9, 3);
    let day = 86_400_000;
    let first = chart[0].open_time;
    let provider = finer_candles(86_400.0, first, chart[2].open_time + 29 * day);
    let plots = loaded(
        "plot(request.security(syminfo.tickerid, \"1D\", time))",
        provider,
        &chart,
        2_592_000.0,
        None,
    );
    let last_day = |month: usize| Some((chart[month + 1].open_time - day) as f64);
    assert_eq!(plots[0][0], last_day(0));
    assert_eq!(plots[0][1], last_day(1), "31 days in October");
}
