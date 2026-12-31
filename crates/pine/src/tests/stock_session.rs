//! A stock's higher timeframes follow its session, as TradingView cuts them (`NASDAQ:AAPL`,
//! 2026-11-25): a 4h candle is 09:30 to 13:30 and 13:30 to 16:00 New York, and a day, week or
//! month closes at the 16:00 of its last session, not at midnight. A request closes the chart bar
//! that ends where its candle does, so `gaps_on` shows the bucket's bars.

use crate::compiler::NoLibraries;
use crate::compiler::program::SymbolInfo;
use crate::runtime::execution::ExecutionController;
use crate::runtime::support::{SecurityDataProvider, SecurityKey};
use crate::syntax::token::Limits;
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::market::session;
use degenview_market_core::{Kline, Timeframe};
use std::collections::HashMap;

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
/// 17 Nov 2026 00:00 UTC, a Tuesday with two ordinary sessions after it (Thanksgiving is on the
/// 26th); standard time, so the session is 14:30 to 21:00 UTC.
const TUESDAY: i64 = 1_794_873_600_000;

fn open(day: i64) -> i64 {
    TUESDAY + day * DAY + 14 * HOUR + 30 * MINUTE
}

fn candle(open_time: i64, length: i64) -> Kline {
    Kline {
        open_time,
        close_time: open_time + length - 1,
        open: 1.0,
        high: 1.0,
        low: 1.0,
        close: 1.0,
        volume: 1.0,
    }
}

/// The candles of `length` of `days` sessions of 09:30 to 16:00, the last one of a session cut at
/// the close.
fn sessions(days: i64, length: i64) -> Vec<Kline> {
    let mut candles = Vec::new();
    for day in 0..days {
        let mut start = open(day);
        let close = open(day) + 390 * MINUTE;
        while start < close {
            let end = (start + length).min(close);
            candles.push(candle(start, end - start));
            start = end;
        }
    }
    candles
}

fn stock() -> SymbolInfo {
    SymbolInfo {
        ticker: "AAPL".to_owned(),
        ticker_id: "NASDAQ:AAPL".to_owned(),
        kind: "stock".to_owned(),
        grid: Grid::UsEquities,
        ..SymbolInfo::default()
    }
}

/// What `source` plots on each of `bars` of `seconds`, read after the sessions are over.
fn plotted(
    symbol: SymbolInfo,
    source: &str,
    bars: &[Kline],
    seconds: f64,
    provider: Option<Box<dyn SecurityDataProvider>>,
) -> Vec<Option<f64>> {
    let now = bars.last().expect("bars").close_time + 12 * HOUR;
    plotted_at(symbol, source, bars, seconds, provider, now)
}

/// The same, read at `now`: a last bar that closes after it is the live one.
fn plotted_at(
    symbol: SymbolInfo,
    source: &str,
    bars: &[Kline],
    seconds: f64,
    provider: Option<Box<dyn SecurityDataProvider>>,
    now: i64,
) -> Vec<Option<f64>> {
    let mut chart = ExecutionController::new(
        source,
        HashMap::new(),
        symbol,
        None,
        Limits::default(),
        &NoLibraries,
        provider,
        None,
    )
    .expect("compiles")
    .with_bar_seconds(seconds);
    let update = chart.update(bars, None, now);
    assert!(update.error.is_none(), "{:?}", update.error);
    update.output.plots[0].values.clone()
}

fn indices(values: &[Option<f64>]) -> Vec<usize> {
    values
        .iter()
        .enumerate()
        .filter_map(|(index, value)| value.map(|_| index))
        .collect()
}

#[test]
fn a_four_hour_candle_of_a_stock_closes_at_half_past_one_and_at_the_close() {
    let bars = sessions(1, 30 * MINUTE);
    assert_eq!(bars.len(), 13);
    let source = "//@version=6\nindicator(\"T\")\n\
        plot(request.security(syminfo.tickerid, \"240\", time, gaps = barmerge.gaps_on))";
    let values = plotted(stock(), source, &bars, 1_800.0, None);
    // The 13:00 bar ends at 13:30 and the 15:30 one at 16:00; each carries its candle's open.
    assert_eq!(indices(&values), [7, 12]);
    assert_eq!(values[7], Some(open(0) as f64));
    assert_eq!(values[12], Some((open(0) + 4 * HOUR) as f64));
}

#[test]
fn the_same_bars_on_the_utc_grid_close_where_midnight_cuts_them() {
    // Not a stock: the 4h candles are 12:00 to 16:00 and 16:00 to 20:00 UTC, so the bars of the
    // 09:30 session close them at 15:30 UTC (11:00 New York) and at 19:30 UTC.
    let bars = sessions(1, 30 * MINUTE);
    let source = "//@version=6\nindicator(\"T\")\n\
        plot(request.security(syminfo.tickerid, \"240\", time, gaps = barmerge.gaps_on))";
    let crypto = SymbolInfo {
        grid: Grid::Utc,
        ..stock()
    };
    let values = plotted(crypto, source, &bars, 1_800.0, None);
    assert_eq!(indices(&values), [2, 10]);
}

#[test]
fn a_stocks_day_closes_with_its_last_bar_and_not_at_midnight() {
    // Hourly bars of two sessions: 09:30, 10:30 ... 15:30 (half an hour long).
    let bars = sessions(2, HOUR);
    assert_eq!(bars.len(), 14);
    let source = "//@version=6\nindicator(\"T\")\n\
        plot(request.security(syminfo.tickerid, \"D\", time, gaps = barmerge.gaps_on))";
    let values = plotted(stock(), source, &bars, 3_600.0, None);
    // The session's last bar carries the day, the 16:00 TradingView closes it at.
    assert_eq!(indices(&values), [6, 13]);
}

/// Candles of `OTHER`, a stock: 4h candles cut on the session.
struct Other(Vec<Kline>);

impl SecurityDataProvider for Other {
    fn candles(&self, key: &SecurityKey) -> Option<Vec<Kline>> {
        (key.interval == 14_400.0).then(|| self.0.clone())
    }

    fn grid(&self, _: &str) -> Grid {
        Grid::UsEquities
    }
}

#[test]
fn another_symbols_series_is_cut_on_its_own_grid_not_the_charts() {
    // The chart is a crypto market on 30 minute bars; OTHER's 4h candles are 09:30 to 13:30 and
    // 13:30 to 16:00 New York, so they end at 18:30 and 21:00 UTC.
    let candles = vec![
        candle(open(0), 4 * HOUR),
        candle(open(0) + 4 * HOUR, 150 * MINUTE),
    ];
    let bars = sessions(1, 30 * MINUTE);
    let source = "//@version=6\nindicator(\"T\")\n\
        plot(request.security(\"OTHER\", \"240\", time, gaps = barmerge.gaps_on))";
    let chart = SymbolInfo {
        grid: Grid::Utc,
        ..stock()
    };
    let values = plotted(
        chart,
        source,
        &bars,
        1_800.0,
        Some(Box::new(Other(candles))),
    );
    assert_eq!(indices(&values), [7, 12]);
    assert_eq!(values[7], Some(open(0) as f64));
}

#[test]
fn the_live_bar_that_ends_at_the_close_carries_the_developing_four_hour_candle() {
    // 15:40 New York: the 15:30 bar is live and ends at 16:00 with the second 4h candle, so it has
    // that candle's value, as the 13:00 bar had the first's when it closed.
    let bars = sessions(1, 30 * MINUTE);
    let now = open(0) + 6 * HOUR + 10 * MINUTE;
    let source = "//@version=6\nindicator(\"T\")\n\
        plot(request.security(syminfo.tickerid, \"240\", time, gaps = barmerge.gaps_on))";
    let values = plotted_at(stock(), source, &bars, 1_800.0, None, now);
    assert_eq!(indices(&values), [7, 12]);
    assert_eq!(values[12], Some((open(0) + 4 * HOUR) as f64));
    // A bar that opened at 14:30 and is still forming does not end a candle: nothing yet.
    let now = open(0) + 5 * HOUR + 10 * MINUTE;
    let forming = &bars[..11];
    let mut live = forming.to_vec();
    live[10].close_time = open(0) + 5 * HOUR + 30 * MINUTE - 1;
    let values = plotted_at(stock(), source, &live, 1_800.0, None, now);
    assert_eq!(indices(&values), [7]);
}

#[test]
fn a_scripts_four_hour_candle_is_the_charts_own_four_hour_candle() {
    // Two sessions of 30 minute candles with prices that differ bar to bar: what a request reads at
    // the bar that closes a 4h candle is the candle `Grid::fold` builds for a 4h chart.
    let mut bars = sessions(2, 30 * MINUTE);
    for (index, bar) in bars.iter_mut().enumerate() {
        let base = 100.0 + index as f64;
        bar.open = base;
        bar.high = base + 3.0 + (index % 4) as f64;
        bar.low = base - 2.0 - (index % 3) as f64;
        bar.close = base + 1.0;
        bar.volume = 10.0 + index as f64;
    }
    let candles = Grid::UsEquities.fold(
        &bars,
        degenview_market_core::Timeframe::new(4, degenview_market_core::TimeUnit::Hour).unwrap(),
        false,
    );
    assert_eq!(candles.len(), 4, "two sessions of two candles");
    for (field, read) in [
        ("open", (|k: &Kline| k.open) as fn(&Kline) -> f64),
        ("high", |k| k.high),
        ("low", |k| k.low),
        ("close", |k| k.close),
        ("volume", |k| k.volume),
    ] {
        let source = format!(
            "//@version=6\nindicator(\"T\")\n\
             plot(request.security(syminfo.tickerid, \"240\", {field}, gaps = barmerge.gaps_on))"
        );
        let values = plotted(stock(), &source, &bars, 1_800.0, None);
        let read_by_the_script: Vec<f64> = values.iter().flatten().copied().collect();
        let built_by_the_chart: Vec<f64> = candles.iter().map(read).collect();
        assert_eq!(read_by_the_script, built_by_the_chart, "{field}");
    }
}

/// Where a requested series' history ends is as far as its own market's data had got, whatever
/// market the chart is of: a 15 minute candle that closed ten minutes ago is complete for a market
/// on time and still filling for one published a quarter hour late.
#[test]
fn a_requested_series_history_ends_where_its_own_data_does() {
    // 25 minutes of one minute bars, the last still filling; OTHER's candle ended at 09:45.
    let bars: Vec<Kline> = (0..25)
        .map(|minute| candle(open(0) + minute * MINUTE, MINUTE))
        .collect();
    let source = "//@version=6\nindicator(\"T\")\n\
        plot(request.security(\"OTHER\", \"15\", barstate.isconfirmed ? 1 : 0, \
        lookahead = barmerge.lookahead_on))";
    let confirmed = |chart_delay: i64, other_delay: i64| {
        let symbol = SymbolInfo {
            data_delay_ms: chart_delay,
            ..stock()
        };
        let provider = Quarter(vec![candle(open(0), 15 * MINUTE)], other_delay);
        // The clock when the chart's data has reached 09:54:30.
        let now = open(0) + 24 * MINUTE + 30_000 + chart_delay;
        plotted_at(symbol, source, &bars, 60.0, Some(Box::new(provider)), now)[0]
    };
    let late = 15 * MINUTE;
    assert_eq!(confirmed(0, 0), Some(1.0));
    assert_eq!(confirmed(late, late), Some(1.0));
    assert_eq!(confirmed(late, 0), Some(1.0));
    // At 09:54:30 by the clock its data has only reached 09:39:30.
    assert_eq!(confirmed(0, late), Some(0.0));
}

/// The history a late market's script was loaded with ends where its data does, not where the
/// clock is: a 15 minute candle it was still inside of is not confirmed. A market on time had
/// finished it by then.
#[test]
fn a_late_markets_history_ends_where_its_data_does() {
    let bars: Vec<Kline> = (0..5)
        .map(|minute| candle(open(0) + minute * MINUTE, MINUTE))
        .collect();
    // The data has reached half way into the fifth minute; the clock is a quarter hour past it.
    let now = open(0) + 4 * MINUTE + 30_000 + 15 * MINUTE;
    let source = "//@version=6\nindicator(\"T\")\n\
        plot(request.security(\"OTHER\", \"15\", barstate.isconfirmed ? 1 : 0, \
        lookahead = barmerge.lookahead_on))";
    let first = |other_delay: i64| {
        let symbol = SymbolInfo {
            data_delay_ms: 15 * MINUTE,
            ..stock()
        };
        let provider = Quarter(vec![candle(open(0), 15 * MINUTE)], other_delay);
        plotted_at(symbol, source, &bars, 60.0, Some(Box::new(provider)), now)[..4].to_vec()
    };
    assert_eq!(first(15 * MINUTE), vec![Some(0.0); 4]);
    assert_eq!(first(0), vec![Some(1.0); 4]);
}

/// Candles of `OTHER`, 15 minute ones, published the second field late.
struct Quarter(Vec<Kline>, i64);

impl SecurityDataProvider for Quarter {
    fn candles(&self, key: &SecurityKey) -> Option<Vec<Kline>> {
        (key.interval == 900.0).then(|| self.0.clone())
    }

    fn grid(&self, _: &str) -> Grid {
        Grid::UsEquities
    }

    fn data_delay_ms(&self, _: &str) -> i64 {
        self.1
    }
}

/// One day of 04:00 to 20:00 New York in hours, from Tuesday.
fn extended_day() -> Vec<Kline> {
    (0..16)
        .map(|hour| candle(TUESDAY + 9 * HOUR + hour * HOUR, HOUR))
        .collect()
}

fn extended_stock() -> SymbolInfo {
    SymbolInfo {
        ticker_id: "NASDAQ:AAPL@extended".to_owned(),
        grid: Grid::UsExtended,
        ..stock()
    }
}

#[test]
fn an_extended_chart_says_so_and_its_day_runs_from_the_pre_market_to_the_post() {
    let marked = |condition: &str| {
        let source = format!("//@version=6\nindicator(\"T\")\nplot({condition} ? 1 : na)");
        indices(&plotted(
            extended_stock(),
            &source,
            &extended_day(),
            3_600.0,
            None,
        ))
    };
    assert_eq!(marked("syminfo.session == session.extended").len(), 16);
    assert_eq!(marked("session.isfirstbar"), [0]);
    assert_eq!(marked("session.islastbar"), [15]);
    // The bar that opens at 09:00 is still the pre market's.
    assert_eq!(marked("session.ispremarket"), [0, 1, 2, 3, 4, 5]);
    assert_eq!(marked("session.ispostmarket"), [12, 13, 14, 15]);
}

#[test]
fn the_ticker_functions_set_and_clear_the_session() {
    let holds = |condition: &str| {
        let source = format!("//@version=6\nindicator(\"T\")\nplot({condition} ? 1 : na)");
        indices(&plotted(
            extended_stock(),
            &source,
            &extended_day()[..1],
            3_600.0,
            None,
        )) == [0]
    };
    assert!(holds(
        r#"ticker.new("NASDAQ", "AAPL", session.extended) == syminfo.tickerid"#
    ));
    assert!(holds(r#"ticker.new("NASDAQ", "AAPL") == syminfo.tickerid"#));
    assert!(holds(
        r#"ticker.new("NASDAQ", "AAPL", session.regular) == "NASDAQ:AAPL""#
    ));
    assert!(holds(
        r#"ticker.modify(syminfo.tickerid, session.regular) == "NASDAQ:AAPL""#
    ));
    assert!(holds(
        r#"ticker.modify("NASDAQ:AAPL", session = session.extended) == syminfo.tickerid"#
    ));
    assert!(holds(
        r#"ticker.standard(syminfo.tickerid) == "NASDAQ:AAPL""#
    ));
    assert!(holds(
        r#"ticker.inherit(syminfo.tickerid, "NASDAQ:MSFT") == "NASDAQ:MSFT@extended""#
    ));
    // The session stays in front of a chart construction.
    assert!(holds(
        r#"ticker.modify(ticker.heikinashi("NASDAQ:AAPL"), session.extended) == "NASDAQ:AAPL@extended@heikinashi""#
    ));
}

#[test]
fn the_symbol_functions_take_a_symbol_apart() {
    let holds = |version: u8, condition: &str| {
        let source = format!("//@version={version}\nindicator(\"T\")\nplot({condition} ? 1 : na)");
        indices(&plotted(
            extended_stock(),
            &source,
            &extended_day()[..1],
            3_600.0,
            None,
        )) == [0]
    };
    for condition in [
        r#"syminfo.prefix("NASDAQ:AAPL") == "NASDAQ""#,
        r#"syminfo.ticker("NASDAQ:AAPL") == "AAPL""#,
        r#"syminfo.prefix(symbol = "NYSE:IBM") + syminfo.ticker(symbol = "NYSE:IBM") == "NYSEIBM""#,
        // Of the chart's own id they are the variables of the same names, which still read.
        r#"syminfo.prefix == "NASDAQ" and syminfo.prefix(syminfo.tickerid) == syminfo.prefix"#,
        r#"syminfo.ticker == "AAPL" and syminfo.ticker(syminfo.tickerid) == syminfo.ticker"#,
        // What a builder attached is no part of the ticker.
        r#"syminfo.ticker(ticker.new("NYSE", "IBM", session.extended)) == "IBM""#,
        r#"syminfo.prefix(ticker.modify("NYSE:IBM", session.extended)) == "NYSE""#,
        r#"syminfo.ticker(ticker.modify(ticker.heikinashi("NYSE:IBM"), session.extended)) == "IBM""#,
        r#"na(syminfo.prefix("AAPL")) and syminfo.ticker("AAPL") == "AAPL""#,
        r#"na(syminfo.prefix("")) and syminfo.ticker("") == """#,
        r#"na(syminfo.prefix(na)) and na(syminfo.ticker(na))"#,
        // A spread's parts join to the spread again.
        r#"syminfo.prefix("NASDAQ:AAPL/NYSE:IBM") == "NASDAQ""#,
        r#"syminfo.ticker("NASDAQ:AAPL/NYSE:IBM") == "AAPL/NYSE:IBM""#,
        r#"request.security(syminfo.tickerid, "60", syminfo.ticker("NYSE:IBM")) == "IBM""#,
    ] {
        for version in [5, 6] {
            assert!(holds(version, condition), "v{version}: {condition}");
        }
    }
}

/// A regular day's candle, whose high is not one of the extended chart's.
struct Daily;

impl SecurityDataProvider for Daily {
    fn candles(&self, key: &SecurityKey) -> Option<Vec<Kline>> {
        (key.interval == 86_400.0 && key.symbol == "NASDAQ:AAPL").then(|| {
            vec![Kline {
                high: 7.0,
                ..candle(open(0), 390 * MINUTE)
            }]
        })
    }

    fn grid(&self, _: &str) -> Grid {
        Grid::UsEquities
    }
}

/// A pre market spike on an extended chart is not the day's high.
#[test]
fn a_day_asked_of_an_extended_chart_is_the_regular_sessions() {
    let mut bars = extended_day();
    bars[1].high = 99.0;
    let source = "//@version=6\nindicator(\"T\")\n\
        plot(request.security(syminfo.tickerid, \"D\", high, lookahead = barmerge.lookahead_on))";
    let read = plotted(
        extended_stock(),
        source,
        &bars,
        3_600.0,
        Some(Box::new(Daily)),
    );
    assert_eq!(read.last(), Some(&Some(7.0)));
    assert!(!read.contains(&Some(99.0)));
}

/// The three words `syminfo.session` reads outside the regular session.
#[test]
fn a_24_hour_chart_is_neither_regular_nor_extended() {
    for (grid, word) in [(Grid::Us24h, "24h"), (Grid::Us23h, "23h")] {
        let symbol = SymbolInfo {
            grid,
            ..extended_stock()
        };
        let source = format!(
            "//@version=6\nindicator(\"T\")\nplot(syminfo.session == \"{word}\" and \
             ticker.new(\"NASDAQ\", \"AAPL\") == \"NASDAQ:AAPL\" ? 1 : na)"
        );
        let read = plotted(symbol, &source, &extended_day()[..1], 3_600.0, None);
        assert_eq!(indices(&read), [0], "{word}");
    }
}

/// An extended day ends at 20:00 New York, which in winter is past midnight UTC: the evening is
/// still that day's, and the next begins with its pre market.
#[test]
fn a_new_day_on_an_extended_chart_starts_with_the_pre_market() {
    let mut bars = extended_day();
    bars.extend(extended_day().into_iter().map(|bar| Kline {
        open_time: bar.open_time + DAY,
        close_time: bar.close_time + DAY,
        ..bar
    }));
    let marked = |condition: &str| {
        let source = format!("//@version=6\nindicator(\"T\")\nplot({condition} ? 1 : na)");
        indices(&plotted(extended_stock(), &source, &bars, 3_600.0, None))
    };
    assert_eq!(marked("timeframe.change(\"D\")"), [16]);
    assert_eq!(
        marked("ta.change(time_tradingday) != 0 and not na(time_tradingday[1])"),
        [16]
    );
    // The default anchor: the average restarts where the day does.
    assert_eq!(marked("ta.vwap(bar_index) == bar_index"), [0, 16]);
    assert_eq!(marked("ta.vwap == hlc3"), (0..32).collect::<Vec<_>>());
}

#[test]
fn a_time_ahead_of_a_week_that_opened_late_counts_from_the_candle() {
    // The week of Labor Day, stamped Monday 7 Sep and opening Tuesday; the next opens Monday the
    // 14th, so Tuesday the 15th is first reached by the week of the 21st.
    const LABOR_DAY: i64 = TUESDAY - 71 * DAY;
    let weeks = [LABOR_DAY - 7 * DAY, LABOR_DAY].map(|stamp| candle(stamp, 7 * DAY));
    let source = format!(
        "//@version=6\nindicator(\"T\")\nif barstate.islast\n    label.new({}, close, \"\", xloc.bar_time)",
        LABOR_DAY + 8 * DAY + 10 * HOUR
    );
    let mut chart = ExecutionController::new(
        &source,
        HashMap::new(),
        stock(),
        None,
        Limits::default(),
        &NoLibraries,
        None,
        None,
    )
    .expect("compiles")
    .with_bar_seconds(7.0 * 86_400.0);
    let update = chart.update(&weeks, None, LABOR_DAY + 7 * DAY);
    assert!(update.error.is_none(), "{:?}", update.error);
    assert_eq!(update.output.labels[0].x, 3);
}

/// What a run hands to those who show it: its trades and messages are dated at the time the script
/// reads, a message is still found by the bar's stamp, and the calendar says how to name the bar.
#[test]
fn trades_and_messages_are_dated_as_the_script_reads_their_bars() {
    const NEW_YORK: i64 = 5 * HOUR;
    // The Labor Day week, stamped Monday 7 Sep in summer time, opens on Tuesday.
    const AUGUST: i64 = TUESDAY - 78 * DAY;
    let crypto = SymbolInfo {
        kind: "crypto".to_owned(),
        grid: Grid::Utc,
        ..stock()
    };
    let days = [0, 1, 2].map(|day| TUESDAY + day * DAY);
    let weeks = [0, 7, 14].map(|day| AUGUST + day * DAY + 4 * HOUR);
    let half_hours = [0, 1, 2].map(|bar| open(0) + bar * 30 * MINUTE);
    let opens = [open(0), open(1), open(2)];
    let week_opens = [0, 8, 14].map(|day| AUGUST + day * DAY + 13 * HOUR + 30 * MINUTE);
    let date = |ms: i64| ms.div_euclid(DAY);
    let cases = [
        (stock(), Timeframe::DAY_1, days, opens, Some(date(opens[1]))),
        (
            stock(),
            Timeframe::DAY_1,
            days.map(|day| day + NEW_YORK),
            opens,
            Some(date(opens[1])),
        ),
        (
            stock(),
            Timeframe::WEEK_1,
            weeks,
            week_opens,
            Some(date(week_opens[1])),
        ),
        (stock(), Timeframe::MINUTE_30, half_hours, half_hours, None),
        (crypto, Timeframe::DAY_1, days, days, None),
    ];
    let source = "//@version=6\nstrategy(\"T\")\n\
        if bar_index == 0\n    strategy.entry(\"L\", strategy.long)\n\
        if bar_index == 1\n    strategy.close(\"L\")\n\
        log.info(\"bar\")";
    for (symbol, timeframe, stamps, times, second_date) in cases {
        let bars = stamps.map(|stamp| candle(stamp, timeframe.nominal_ms()));
        let mut chart = ExecutionController::new(
            source,
            HashMap::new(),
            symbol,
            None,
            Limits::default(),
            &NoLibraries,
            None,
            None,
        )
        .expect("compiles")
        .with_timeframe(timeframe)
        .with_logs();
        let update = chart.update(&bars, None, bars[2].close_time + 12 * HOUR);
        assert!(update.error.is_none(), "{:?}", update.error);

        let trades = update.output.strategy.expect("a strategy").trades;
        assert_eq!(trades.len(), 1);
        assert_eq!([trades[0].entry_time, trades[0].exit_time], times[1..]);
        let events = &update.logs.events;
        let written: Vec<i64> = events.iter().map(|event| event.time_ms).collect();
        let found: Vec<i64> = events.iter().map(|event| event.bar_time_ms).collect();
        assert_eq!(written, times);
        assert_eq!(found, stamps);
        let calendar = update.output.calendar.expect("bars of a market");
        assert_eq!(calendar.trading_date(stamps[1]), second_date);
    }
}

#[test]
fn a_message_inside_a_request_is_stamped_with_the_requested_days_open() {
    let source = "//@version=6\nindicator(\"T\")\nf() =>\n    log.info(\"day\")\n    close\n\
        plot(request.security(syminfo.tickerid, \"1D\", f()))";
    let bars = sessions(2, 30 * MINUTE);
    let mut chart = ExecutionController::new(
        source,
        HashMap::new(),
        stock(),
        None,
        Limits::default(),
        &NoLibraries,
        None,
        None,
    )
    .expect("compiles")
    .with_timeframe(Timeframe::MINUTE_30)
    .with_logs();
    let update = chart.update(&bars, None, open(1) + 12 * HOUR);
    assert!(update.error.is_none(), "{:?}", update.error);
    let event = update.logs.events.first().expect("a message");
    assert_eq!(event.time_ms, open(0));
    assert_eq!(event.bar_time_ms.div_euclid(DAY), TUESDAY.div_euclid(DAY));
}

/// A provider stamps a stock's day at a UTC or a New York midnight; it trades the same hours.
#[test]
fn a_stocks_yearly_growth_does_not_depend_on_where_its_day_is_stamped() {
    let source = "//@version=6\nstrategy(\"s\")\nif bar_index == 0\n    \
                  strategy.entry(\"L\", strategy.long, qty=1000)\n";
    let yearly = |stamp: fn(i64) -> i64| {
        // The weekdays from 16 February 2027 for over five weeks: no holiday, one clock change.
        let bars: Vec<Kline> = (91..129)
            .filter(|offset| (offset + 1) % 7 < 5)
            .zip(0..)
            .map(|(offset, index)| {
                let day = TUESDAY / DAY + offset;
                let price = 100.0 + f64::from(index);
                Kline {
                    open: price,
                    high: price,
                    low: price,
                    close: price,
                    close_time: stamp(day + 1) - 1,
                    ..candle(stamp(day), DAY)
                }
            })
            .collect();
        let mut chart = ExecutionController::new(
            source,
            HashMap::new(),
            stock(),
            None,
            Limits::default(),
            &NoLibraries,
            None,
            None,
        )
        .expect("compiles")
        .with_bar_seconds(86_400.0);
        let now = bars.last().expect("bars").close_time + 12 * HOUR;
        let update = chart.update(&bars, None, now);
        assert!(update.error.is_none(), "{:?}", update.error);
        let report = update.output.strategy.expect("a strategy");
        report.risk.annual_return.expect("over thirty days")
    };
    assert_eq!(yearly(|day| day * DAY), yearly(session::midnight_ms));
}
