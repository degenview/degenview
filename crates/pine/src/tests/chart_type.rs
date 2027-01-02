//! A script sees the chart it runs on: the real candles on every standard chart type, the
//! constructed bars on a price-based one. `chart.is_*`, series history, `request.security()` and
//! the `ticker.*` builders are checked end to end through the real compiler and session.

use crate::compiler::program::{SymbolInfo, VisualOutput};
use crate::compiler::{self, NoLibraries};
use crate::runtime::execution::ExecutionController;
use crate::runtime::session::Session;
use crate::runtime::support::{SecurityDataProvider, SecurityKey};
use crate::syntax::token::Limits;
use degenview_bars::ChartKind;
use degenview_bars::kind::{ConstructionSource, SizeMethod, SizeRule};
use degenview_bars::synthetic::ticker::{self, TickerModifier};
use degenview_bars::synthetic::{Construction, build_with};
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::Grid;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const HOUR: i64 = 3_600_000;

fn candle(index: usize, close: f64) -> Kline {
    Kline {
        open_time: index as i64 * HOUR,
        close_time: (index as i64 + 1) * HOUR - 1,
        open: close,
        high: close,
        low: close,
        close,
        volume: 1.0,
    }
}

fn candles(closes: &[f64]) -> Vec<Kline> {
    closes
        .iter()
        .enumerate()
        .map(|(index, close)| candle(index, *close))
        .collect()
}

fn traditional(amount: f64) -> SizeRule {
    SizeRule {
        method: SizeMethod::Traditional,
        amount,
        ..SizeRule::default()
    }
}

fn renko(size: f64) -> Construction {
    Construction::Renko {
        size: traditional(size),
        source: ConstructionSource::Close,
        wicks: false,
    }
}

struct Provider(HashMap<String, Vec<Kline>>);

impl SecurityDataProvider for Provider {
    fn candles(&self, key: &SecurityKey) -> Option<Vec<Kline>> {
        self.0.get(&key.symbol).cloned()
    }
}

/// The provider a chart has: a symbol's real candles, and any `ticker.*` of it built the way the
/// app's provider builds it.
struct Market(Vec<Kline>);

impl SecurityDataProvider for Market {
    fn candles(&self, key: &SecurityKey) -> Option<Vec<Kline>> {
        let (_, modifier) = ticker::split(&key.symbol);
        Some(match modifier {
            Some(modifier) => ticker::apply(&modifier, &self.0, i64::MAX / 2),
            None => self.0.clone(),
        })
    }
}

fn run(
    source: &str,
    bars: &[Kline],
    chart: ChartKind,
    provider: Option<Box<dyn SecurityDataProvider>>,
) -> VisualOutput {
    let program = compiler::compile(source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let symbol = SymbolInfo {
        ticker: "BTCUSDT".to_owned(),
        ticker_id: "BINANCE:BTCUSDT".to_owned(),
        chart,
        ..SymbolInfo::default()
    };
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        symbol,
        provider,
        None,
    );
    session.fixed_bar_seconds = Some(3_600.0);
    session
        .load_history(bars, None, None)
        .expect("history runs");
    session.output()
}

fn last(output: &VisualOutput, plot: usize) -> Option<f64> {
    output.plots[plot].values.last().copied().flatten()
}

#[test]
fn chart_is_reports_the_kind_and_only_that_kind() {
    let source = "//@version=6\nindicator(\"T\")\n\
        plot(chart.is_standard ? 1 : 0)\nplot(chart.is_heikinashi ? 1 : 0)\n\
        plot(chart.is_renko ? 1 : 0)\nplot(chart.is_kagi ? 1 : 0)\n\
        plot(chart.is_linebreak ? 1 : 0)\nplot(chart.is_pnf ? 1 : 0)\nplot(chart.is_range ? 1 : 0)";
    let bars = candles(&[1.0, 2.0]);
    let kinds = [
        ChartKind::Standard,
        ChartKind::HeikinAshi,
        ChartKind::Renko,
        ChartKind::Kagi,
        ChartKind::LineBreak,
        ChartKind::PointAndFigure,
        ChartKind::Range,
    ];
    for (position, kind) in kinds.into_iter().enumerate() {
        let output = run(source, &bars, kind, None);
        for plot in 0..kinds.len() {
            let expected = if plot == position { 1.0 } else { 0.0 };
            assert_eq!(last(&output, plot), Some(expected), "{kind:?} plot {plot}");
        }
    }
}

#[test]
fn history_and_indexes_run_over_the_constructed_bars() {
    // Real closes 10, 12.5, 11, 9 make four bricks of 1: 11, 12, 10, 9.
    let real = candles(&[10.0, 12.5, 11.0, 9.0]);
    let bricks = build_with(renko(1.0), &real, i64::MAX / 2).klines();
    assert_eq!(bricks.len(), 4);
    let source = "//@version=6\nindicator(\"T\")\n\
        plot(bar_index)\nplot(close[1])\nplot(ta.sma(close, 2))";
    let on_renko = run(source, &bricks, ChartKind::Renko, None);
    assert_eq!(last(&on_renko, 0), Some(3.0));
    assert_eq!(last(&on_renko, 1), Some(10.0), "the brick before the last");
    assert_eq!(last(&on_renko, 2), Some(9.5), "(10 + 9) / 2 over bricks");
    // The same script on the real candles: three candles back is nothing like the bricks.
    let on_candles = run(source, &real, ChartKind::Standard, None);
    assert_eq!(last(&on_candles, 1), Some(11.0));
    assert_eq!(last(&on_candles, 2), Some(10.0));
}

#[test]
fn a_standard_ticker_on_a_price_based_chart_reads_the_market_not_the_chart() {
    let real = candles(&[10.0, 12.5, 11.0, 9.0]);
    let bricks = build_with(renko(1.0), &real, i64::MAX / 2).klines();
    let source = "//@version=6\nindicator(\"T\")\n\
        plot(close)\nplot(request.security(syminfo.tickerid, timeframe.period, close))";
    let provider = Provider(HashMap::from([(
        "BINANCE:BTCUSDT".to_owned(),
        real.clone(),
    )]));
    let output = run(source, &bricks, ChartKind::Renko, Some(Box::new(provider)));
    assert_eq!(last(&output, 0), Some(9.0), "the brick's close");
    assert_eq!(last(&output, 1), Some(9.0), "the market's close");
    // Where they differ: ask at the second bar, whose brick closes at 12 and candle at 12.5.
    let first_two = &bricks[..2];
    let provider = Provider(HashMap::from([("BINANCE:BTCUSDT".to_owned(), real)]));
    let output = run(
        source,
        first_two,
        ChartKind::Renko,
        Some(Box::new(provider)),
    );
    assert_eq!(last(&output, 0), Some(12.0));
    assert_eq!(
        last(&output, 1),
        Some(12.5),
        "the market's candle, not the brick"
    );
}

#[test]
fn ticker_builders_return_modified_tickers_the_security_feed_serves() {
    let real = candles(&[10.0, 12.5, 11.0, 9.0]);
    let source = "//@version=6\nindicator(\"T\")\n\
        ha = ticker.heikinashi(syminfo.tickerid)\n\
        rk = ticker.renko(syminfo.tickerid, \"Traditional\", 1)\n\
        plot(request.security(ha, timeframe.period, close))\n\
        plot(request.security(rk, timeframe.period, close))\n\
        plot(request.security(syminfo.tickerid, timeframe.period, close))";
    let output = run(
        source,
        &real,
        ChartKind::Standard,
        Some(Box::new(Market(real.clone()))),
    );
    // Heikin Ashi close of a flat candle is its own value; the last candle is 9.
    assert_eq!(last(&output, 0), Some(9.0));
    // The last brick of a 1-box Renko over these closes closes at 9.
    assert_eq!(last(&output, 1), Some(9.0));
    assert_eq!(last(&output, 2), Some(9.0));
    // Bricks are not candles: the series differ in length, which the plain ticker does not show.
    let bricks = ticker::apply(
        &TickerModifier::Renko {
            size: traditional(1.0),
            wicks: false,
            source: ConstructionSource::Close,
        },
        &real,
        i64::MAX / 2,
    );
    assert_eq!(bricks.len(), 4);
}

#[test]
fn a_ticker_builder_given_nonsense_returns_na_rather_than_the_plain_symbol() {
    let real = candles(&[10.0, 11.0]);
    let source = "//@version=6\nindicator(\"T\")\n\
        bad = ticker.renko(syminfo.tickerid, \"Nope\", 1)\n\
        plot(na(bad) ? 1 : 0)";
    let output = run(
        source,
        &real,
        ChartKind::Standard,
        Some(Box::new(Market(real.clone()))),
    );
    assert_eq!(last(&output, 0), Some(1.0));
}

#[test]
fn the_controller_keeps_the_source_bar_length_for_constructed_bars() {
    let real = candles(&[10.0, 13.5]);
    let bricks = build_with(renko(1.0), &real, i64::MAX / 2).klines();
    // Two bricks made by one candle are a millisecond apart: their times say nothing of the
    // timeframe.
    assert_eq!(bricks.len(), 3);
    assert_eq!(bricks[2].open_time - bricks[1].open_time, 1);
    let mut controller = ExecutionController::new(
        "//@version=6\nindicator(\"T\")\nplot(timeframe.in_seconds())",
        HashMap::new(),
        SymbolInfo {
            chart: ChartKind::Renko,
            ..SymbolInfo::default()
        },
        None,
        Limits::default(),
        &NoLibraries,
        None,
        None,
    )
    .expect("compiles")
    .with_bar_seconds(3_600.0);
    let update = controller.update(&bricks, None, i64::MAX / 2);
    assert_eq!(update.output.plots[0].values.last(), Some(&Some(3_600.0)));
}

/// A daily candle of a stock: stamped at midnight UTC, and trading in the New York session.
fn day(month: i64, day: i64, close: f64) -> Kline {
    let open_time = crate::time::calendar::make(2026, month, day, 0, 0, 0, 0).expect("a date");
    Kline {
        open_time,
        close_time: open_time + 24 * HOUR - 1,
        ..candle(0, close)
    }
}

/// Bricks of 1 from daily candles: two on 2 July, one on 9 July and one on 2 December.
fn stock_days() -> Vec<Kline> {
    vec![
        day(7, 1, 10.0),
        day(7, 2, 12.0),
        day(7, 8, 12.5),
        day(7, 9, 13.0),
        day(12, 2, 14.0),
    ]
}

/// When those bricks open: with the session, 13:30 UTC in summer and 14:30 in winter, and the
/// second brick of a day a millisecond later (TradingView, `NASDAQ:AAPL` 1D, 2026-12-24).
fn brick_opens() -> [i64; 4] {
    let at = |month, day, hour| {
        crate::time::calendar::make(2026, month, day, hour, 30, 0, 0).expect("a date")
    };
    [at(7, 2, 13), at(7, 2, 13) + 1, at(7, 9, 13), at(12, 2, 14)]
}

fn stock_renko(source: &str) -> ExecutionController {
    cancellable_stock_renko(source, None)
}

fn cancellable_stock_renko(
    source: &str,
    cancellation: Option<Arc<AtomicBool>>,
) -> ExecutionController {
    ExecutionController::new(
        source,
        HashMap::new(),
        SymbolInfo {
            ticker: "AAPL".to_owned(),
            ticker_id: "NASDAQ:AAPL".to_owned(),
            kind: "stock".to_owned(),
            grid: Grid::UsEquities,
            chart: ChartKind::Renko,
            ..SymbolInfo::default()
        },
        None,
        Limits::default(),
        &NoLibraries,
        Some(Box::new(Market(stock_days()))),
        cancellation,
    )
    .expect("compiles")
    .with_bar_seconds(86_400.0)
}

fn times(values: &[Option<f64>]) -> Vec<Option<i64>> {
    values
        .iter()
        .map(|value| value.map(|time| time as i64))
        .collect()
}

#[test]
fn a_stocks_bricks_open_with_their_session_and_close_as_the_next_opens() {
    let source = "//@version=6\nindicator(\"T\")\n\
        plot(time)\nplot(time_close)\nplot(time_close(\"\"))\nplot(time[1])\nplot(time_close[1])\n\
        plot(last_bar_time)\n\
        plot(request.security(syminfo.tickerid, timeframe.period, last_bar_time))\n\
        label.new(time, close, \"\", xloc.bar_time)";
    let opens = brick_opens();
    let closes = [
        Some(opens[1] - 1),
        Some(opens[2] - 1),
        Some(opens[3] - 1),
        None,
    ];
    let candles = stock_days();
    let formed = candles.last().expect("candles").close_time + 1;
    // The last candle closed, and still forming.
    for now in [formed, formed - HOUR] {
        let bricks = build_with(renko(1.0), &candles, now).klines();
        assert_eq!(bricks.len(), 4);
        let update = stock_renko(source).update(&bricks, None, now);
        assert!(update.error.is_none(), "{:?}", update.error);
        let plot = |index: usize| times(&update.output.plots[index].values);
        assert_eq!(plot(0), opens.map(Some));
        assert_eq!(plot(1), closes);
        assert_eq!(plot(2), closes);
        assert_eq!(
            plot(3),
            [None, Some(opens[0]), Some(opens[1]), Some(opens[2])]
        );
        assert_eq!(plot(4), [None, closes[0], closes[1], closes[2]]);
        // The chart's newest brick, from the chart and from inside a request.
        assert_eq!(plot(5).last(), Some(&Some(opens[3])));
        assert_eq!(plot(6).last(), Some(&Some(opens[3])));
        // Each label is on the brick that drew it.
        let places: Vec<i64> = update.output.labels.iter().map(|label| label.x).collect();
        assert_eq!(places, [0, 1, 2, 3]);
    }
}

#[test]
fn the_newest_brick_gets_its_close_when_the_next_one_opens() {
    let source = "//@version=6\nindicator(\"T\")\nplot(time_close)\nplot(time_close[1])";
    let candles = stock_days();
    let now = candles.last().expect("candles").close_time + 1;
    let bricks = build_with(renko(1.0), &candles, now).klines();
    let opens = brick_opens();
    let mut chart = stock_renko(source);
    let before = chart.update(&bricks[..3], None, now);
    assert_eq!(times(&before.output.plots[0].values)[2], None);
    let after = chart.update(&bricks, None, now);
    assert!(!after.rebuilt, "the brick is added to the run");
    assert_eq!(times(&after.output.plots[0].values)[3], None);
    assert_eq!(
        times(&after.output.plots[1].values)[3],
        Some(opens[3] - 1),
        "the brick before closed as this one opened"
    );
}

#[test]
fn a_catch_up_cut_short_gives_the_forming_brick_no_close() {
    let candles = stock_days();
    // The last candle, and so the last brick, is still forming.
    let now = candles.last().expect("candles").close_time + 1 - HOUR;
    let mut bricks = build_with(renko(1.0), &candles, now).klines();
    let cancel = Arc::new(AtomicBool::new(false));
    let mut chart = cancellable_stock_renko(
        "//@version=6\nindicator(\"T\")\nplot(time)\nplot(time_close)",
        Some(Arc::clone(&cancel)),
    );
    chart.update(&bricks[..2], None, now);
    // Cut short on the third brick, which the fourth would have closed.
    cancel.store(true, Ordering::Release);
    assert!(chart.update(&bricks, None, now).error.is_some());
    cancel.store(false, Ordering::Release);
    bricks[3].volume += 1.0;
    let update = chart.update(&bricks, None, now);
    assert!(!update.rebuilt, "a tick of the forming brick");
    let plot = |index: usize| times(&update.output.plots[index].values);
    assert_eq!(plot(0).last(), Some(&Some(brick_opens()[3])));
    assert_eq!(plot(1).last(), Some(&None));
}

#[test]
fn a_brick_of_a_market_without_sessions_opens_with_its_candle() {
    let real = candles(&[10.0, 12.5, 11.0, 9.0]);
    let bricks = build_with(renko(1.0), &real, i64::MAX / 2).klines();
    let source = "//@version=6\nindicator(\"T\")\nplot(time)\nplot(time_close)";
    let output = run(source, &bricks, ChartKind::Renko, None);
    // Two bricks from the second candle, none from the third and two from the last.
    assert_eq!(
        times(&output.plots[0].values),
        [
            Some(HOUR),
            Some(HOUR + 1),
            Some(3 * HOUR),
            Some(3 * HOUR + 1)
        ]
    );
    assert_eq!(
        times(&output.plots[1].values),
        [Some(HOUR), Some(3 * HOUR - 1), Some(3 * HOUR), None]
    );
}

#[test]
fn a_fill_on_a_brick_is_dated_by_its_time() {
    let source = "//@version=6\nstrategy(\"S\", overlay = true)\n\
        if bar_index == 0\n    strategy.entry(\"L\", strategy.long)\n\
        if bar_index == 2\n    strategy.close(\"L\")";
    let candles = stock_days();
    let now = candles.last().expect("candles").close_time + 1;
    let bricks = build_with(renko(1.0), &candles, now).klines();
    let update = stock_renko(source).update(&bricks, None, now);
    let report = update.output.strategy.expect("a strategy report");
    let opens = brick_opens();
    assert_eq!(report.trades.len(), 1);
    assert_eq!(report.trades[0].entry_time, opens[1]);
    assert_eq!(report.trades[0].exit_time, opens[3]);
}

#[test]
fn a_strategy_report_names_the_chart_its_fills_were_made_on() {
    let source = "//@version=6\nstrategy(\"S\", overlay = true)\n\
        if bar_index == 1\n    strategy.entry(\"L\", strategy.long)\n\
        if bar_index == 3\n    strategy.close(\"L\")";
    let real = candles(&[10.0, 12.5, 11.0, 9.0, 8.0]);
    let bricks = build_with(renko(1.0), &real, i64::MAX / 2).klines();
    let on_renko = run(source, &bricks, ChartKind::Renko, None);
    let report = on_renko.strategy.expect("a strategy report");
    assert_eq!(report.chart, ChartKind::Renko);
    // On the market's own candles there is nothing to caveat.
    let on_candles = run(source, &real, ChartKind::Standard, None);
    assert_eq!(
        on_candles.strategy.expect("report").chart,
        ChartKind::Standard
    );
}
