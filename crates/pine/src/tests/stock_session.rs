//! A stock's higher timeframes follow its session, as TradingView cuts them (`NASDAQ:AAPL`,
//! 2026-11-25): a 4h candle is 09:30 to 13:30 and 13:30 to 16:00 New York, and a day, week or
//! month closes at the 16:00 of its last session, not at midnight. A request closes the chart bar
//! that ends where its candle does, so `gaps_on` shows the bucket's bars.

use crate::compiler::NoLibraries;
use crate::compiler::program::SymbolInfo;
use crate::runtime::execution::ExecutionController;
use crate::runtime::support::{SecurityDataProvider, SecurityKey};
use crate::syntax::token::Limits;
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::Grid;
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

    fn symbol_info(&self, symbol: &str) -> SymbolInfo {
        SymbolInfo {
            grid: Grid::UsEquities,
            ..SymbolInfo::of_ticker_id(symbol)
        }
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

    fn symbol_info(&self, symbol: &str) -> SymbolInfo {
        SymbolInfo {
            grid: Grid::UsEquities,
            data_delay_ms: self.1,
            ..SymbolInfo::of_ticker_id(symbol)
        }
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

    fn symbol_info(&self, symbol: &str) -> SymbolInfo {
        SymbolInfo {
            grid: Grid::UsEquities,
            ..SymbolInfo::of_ticker_id(symbol)
        }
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

/// The UTC midnight of a date of 2026, as a provider stamps days, weeks and months.
fn midnight(month: i64, day: i64) -> i64 {
    crate::time::calendar::make(2026, month, day, 0, 0, 0, 0).expect("a date")
}

/// What `source` draws and plots on a stock chart of bars of `seconds` stamped `stamps`.
fn stamped_by_the_day(
    source: &str,
    stamps: &[i64],
    seconds: f64,
) -> crate::compiler::program::VisualOutput {
    let bars: Vec<Kline> = stamps
        .iter()
        .map(|&stamp| candle(stamp, (seconds * 1_000.0) as i64))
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
    .with_bar_seconds(seconds);
    let now = bars.last().expect("bars").close_time + 12 * HOUR;
    let update = chart.update(&bars, None, now);
    assert!(update.error.is_none(), "{:?}", update.error);
    update.output
}

fn last_values(output: &crate::compiler::program::VisualOutput) -> Vec<i64> {
    output
        .plots
        .iter()
        .map(|plot| plot.values.last().copied().flatten().expect("a value") as i64)
        .collect()
}

#[test]
fn a_stocks_daily_bar_reads_its_session_as_its_time() {
    // TradingView, `NASDAQ:AAPL` 1D: `time` is 09:30 and `time_close` 16:00, 13:00 on the day after
    // Thanksgiving. The week of 23 November closes with that half day.
    let source = "//@version=6\nindicator(\"T\")\n\
        plot(time)\nplot(time_close)\nplot(time_tradingday)\nplot(last_bar_time)\n\
        plot(time(\"D\"))\nplot(time(\"W\"))\nplot(time_close(\"W\"))\nplot(time[1])\n\
        plot(chart.point.now(close).time)\nplot(hour)\n\
        if barstate.islast\n\
        \x20   label.new(time, 1.0, \"own\", xloc.bar_time)\n\
        \x20   label.new(time[1], 1.0, \"previous\", xloc.bar_time)";
    // Wednesday 25 and Friday 27 November, standard time: 09:30 New York is 14:30 UTC.
    let output = stamped_by_the_day(source, &[midnight(11, 25), midnight(11, 27)], 86_400.0);
    let at = |date: i64, minutes: i64| midnight(11, date) + minutes * MINUTE;
    let friday = at(27, 14 * 60 + 30);
    assert_eq!(
        last_values(&output),
        [
            friday,
            friday + 210 * MINUTE,
            midnight(11, 27),
            friday,
            friday,
            // Monday 23 November opens the week.
            at(23, 14 * 60 + 30),
            friday + 210 * MINUTE,
            at(25, 14 * 60 + 30),
            friday,
            // Calendar parts are read in UTC.
            14,
        ]
    );
    let labels: Vec<_> = output.labels.iter().map(|label| label.x).collect();
    assert_eq!(labels, [1, 0]);
}

#[test]
fn a_stocks_weekly_bar_opens_on_its_first_trading_day() {
    // 19 January 2026 is Martin Luther King Day: TradingView's `time` is Tuesday 09:30, its
    // `time_tradingday` Friday.
    let monday = midnight(1, 19);
    let source = "//@version=6\nindicator(\"T\")\n\
        plot(time)\nplot(time_close)\nplot(time_tradingday)\nplot(dayofmonth)\n\
        if barstate.islast\n\
        \x20   label.new(time, 1.0, \"own\", xloc.bar_time)\n\
        \x20   label.new(time[1], 1.0, \"previous\", xloc.bar_time)";
    let output = stamped_by_the_day(source, &[midnight(1, 12), monday], 7.0 * 86_400.0);
    let at = |day: i64, minutes: i64| monday + day * DAY + minutes * MINUTE;
    assert_eq!(
        last_values(&output),
        [at(1, 14 * 60 + 30), at(4, 21 * 60), at(4, 0), 20]
    );
    let labels: Vec<_> = output.labels.iter().map(|label| label.x).collect();
    assert_eq!(labels, [1, 0]);
}

#[test]
fn a_stocks_trade_times_are_the_times_of_the_bars_the_trades_filled_on() {
    // Orders fill on the next bar: A on Tuesday, its close on Wednesday, B on Friday.
    let source = "//@version=6\nstrategy(\"S\")\n\
        if bar_index == 0\n\
        \x20   strategy.entry(\"A\", strategy.long)\n\
        if bar_index == 1\n\
        \x20   strategy.close(\"A\")\n\
        if bar_index == 2\n\
        \x20   strategy.entry(\"B\", strategy.long)\n\
        plot(strategy.closedtrades.entry_time(0))\n\
        plot(strategy.closedtrades.exit_time(0))\n\
        plot(strategy.opentrades.entry_time(0))";
    let stamps = [23, 24, 25, 27].map(|date| midnight(11, date));
    let output = stamped_by_the_day(source, &stamps, 86_400.0);
    let opens = |date: i64| midnight(11, date) + (14 * 60 + 30) * MINUTE;
    assert_eq!(last_values(&output), [opens(24), opens(25), opens(27)]);
}

#[test]
fn a_stocks_alert_says_the_session_open_and_is_keyed_by_the_stamp() {
    let source = "//@version=6\nindicator(\"T\")\n\
        alertcondition(true, \"t\", \"{{time}}\")\n\
        plot(close)";
    let stamps = [midnight(11, 25), midnight(11, 27)];
    let output = stamped_by_the_day(source, &stamps, 86_400.0);
    let alert = output.alerts.last().expect("an alert");
    assert_eq!(alert.message, "2026-11-27T14:30:00Z");
    assert_eq!(alert.time, stamps[1]);
}

/// A price-based chart builds several bars from one candle: each keeps its own time, and none is
/// read as the day's session.
#[test]
fn a_price_based_stock_charts_bars_keep_their_own_times() {
    let day = midnight(11, 25);
    let bars: Vec<Kline> = (0..3).map(|brick| candle(day + brick, 1)).collect();
    let source = "//@version=6\nindicator(\"T\")\n\
        plot(time)\nplot(time_tradingday)\nlabel.new(time, close, \"\", xloc.bar_time)";
    let symbol = SymbolInfo {
        chart: degenview_bars::ChartKind::Renko,
        ..stock()
    };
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
    .with_bar_seconds(86_400.0);
    let update = chart.update(&bars, None, day + 3 * DAY);
    assert!(update.error.is_none(), "{:?}", update.error);
    let times: Vec<_> = update.output.plots[0]
        .values
        .iter()
        .map(|v| v.map(|v| v as i64))
        .collect();
    assert_eq!(times, [Some(day), Some(day + 1), Some(day + 2)]);
    let places: Vec<_> = update.output.labels.iter().map(|label| label.x).collect();
    assert_eq!(places, [0, 1, 2]);
}

/// A `30D` bar holds thirty days of sessions, not the calendar month its length is stated as.
#[test]
fn a_stocks_thirty_day_bar_closes_with_its_own_sessions() {
    use degenview_market_core::market::bucket::Grid;
    use degenview_market_core::{TimeUnit, Timeframe};
    let thirty = Timeframe::new(30, TimeUnit::Day).expect("a timeframe");
    // A 30 day bucket that begins well into a month.
    let mut open = Grid::UsEquities.bucket_start_ms(thirty, midnight(1, 12));
    while degenview_market_core::calendar::civil_from_days(open / DAY).2 < 10 {
        open = Grid::UsEquities.next_bucket_start_ms(thirty, open);
    }
    let source = "//@version=6\nindicator(\"T\")\nplot(time_close)";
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
    .with_timeframe(thirty);
    let update = chart.update(&[candle(open, 30 * DAY)], None, open + 31 * DAY);
    assert!(update.error.is_none(), "{:?}", update.error);
    let close = update.output.plots[0].values[0].expect("a close") as i64;
    assert!(
        (open + 25 * DAY..open + 30 * DAY).contains(&close),
        "{} days after the open",
        (close - open) / DAY
    );
}

/// Daily candles, stamped by the day, of two other markets: `STOCK` and, on any other name, one
/// that trades round the clock.
struct Elsewhere(Vec<Kline>);

impl SecurityDataProvider for Elsewhere {
    fn candles(&self, _: &SecurityKey) -> Option<Vec<Kline>> {
        Some(self.0.clone())
    }

    fn symbol_info(&self, symbol: &str) -> SymbolInfo {
        SymbolInfo {
            grid: if symbol == "STOCK" {
                Grid::UsEquities
            } else {
                Grid::Utc
            },
            ..SymbolInfo::of_ticker_id(symbol)
        }
    }
}

/// What the last of two daily bars of `chart` reads of `symbol`'s daily series: `time`,
/// `time_close`, `time_tradingday`, `time("W")` and `time_close("W")`.
fn read_elsewhere(chart: SymbolInfo, symbol: &str) -> [i64; 5] {
    let day: Vec<Kline> = [25, 27]
        .map(|date| candle(midnight(11, date), DAY))
        .to_vec();
    let columns = [
        "time",
        "time_close",
        "time_tradingday",
        "time(\"W\")",
        "time_close(\"W\")",
    ];
    let source: String = std::iter::once("//@version=6\nindicator(\"T\")".to_owned())
        .chain(columns.iter().map(|column| {
            format!(
                "plot(request.security(\"{symbol}\", \"D\", {column}, lookahead = barmerge.lookahead_on))"
            )
        }))
        .collect::<Vec<_>>()
        .join("\n");
    let mut chart = ExecutionController::new(
        &source,
        HashMap::new(),
        chart,
        None,
        Limits::default(),
        &NoLibraries,
        Some(Box::new(Elsewhere(day.clone()))),
        None,
    )
    .expect("compiles")
    .with_bar_seconds(86_400.0);
    let now = day.last().expect("bars").close_time + 12 * HOUR;
    let update = chart.update(&day, None, now);
    assert!(update.error.is_none(), "{:?}", update.error);
    let values = last_values(&update.output);
    values.try_into().expect("five columns")
}

#[test]
fn a_stock_asked_for_from_a_round_the_clock_chart_reads_its_own_sessions() {
    let chart = SymbolInfo {
        ticker: "BTC".to_owned(),
        ticker_id: "BINANCE:BTC".to_owned(),
        grid: Grid::Utc,
        ..stock()
    };
    // Friday 27 November closes at 13:00 New York, and with it the week of Monday 23.
    let half_day_close = midnight(11, 27) + 18 * HOUR;
    assert_eq!(
        read_elsewhere(chart, "STOCK"),
        [
            midnight(11, 27) + 14 * HOUR + 30 * MINUTE,
            half_day_close,
            midnight(11, 27),
            midnight(11, 23) + 14 * HOUR + 30 * MINUTE,
            half_day_close,
        ]
    );
}

#[test]
fn a_round_the_clock_market_asked_for_from_a_stock_chart_keeps_its_own_times() {
    assert_eq!(
        read_elsewhere(stock(), "BTC"),
        [
            midnight(11, 27),
            midnight(11, 28),
            midnight(11, 27),
            midnight(11, 23),
            midnight(11, 30),
        ]
    );
}

/// The one request that runs the chart's own bars folds them by the day, as before: bricks are no
/// session's, so the day keeps its stamp.
#[test]
fn a_price_based_charts_own_bars_are_not_read_as_a_session_inside_a_request() {
    let day = midnight(11, 25);
    let bars: Vec<Kline> = (0..3).map(|brick| candle(day + brick, 1)).collect();
    let source = "//@version=6\nindicator(\"T\")\n\
        inside = request.security_lower_tf(syminfo.tickerid, timeframe.period, time)\n\
        plot(array.size(inside) > 0 ? array.get(inside, 0) : na)";
    let symbol = SymbolInfo {
        chart: degenview_bars::ChartKind::Renko,
        ..stock()
    };
    let values = plotted(symbol, source, &bars, 86_400.0, None);
    assert_eq!(values, [Some(day as f64); 3]);
}
