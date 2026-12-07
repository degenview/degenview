//! A strategy's trading day on a currency pair or a dealer's metal rolls over at 17:00 New York
//! (TradingView, `OANDA:EURUSD` and `OANDA:XAUUSD` on 60 minutes, 2026-12-13): with
//! `strategy.risk.max_intraday_filled_orders(2)` and an entry on every bar, the two orders of a
//! day fill on the bars after its first two, at 18:00 and 19:00 New York on the pair, 19:00 and
//! 20:00 on the metal (whose day holds no bar before 18:00). Sunday evening opens Monday's day;
//! Friday after 17:00 holds none.

use crate::pine::compiler::NoLibraries;
use crate::pine::compiler::program::SymbolInfo;
use crate::pine::runtime::execution::ExecutionController;
use crate::pine::syntax::token::Limits;
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::Grid;
use std::collections::HashMap;

const HOUR: i64 = 3_600_000;

/// 6 December 2026 (a Sunday) 17:00 New York, in UTC milliseconds.
fn sunday_evening() -> i64 {
    crate::pine::time::calendar::make(2026, 12, 6, 22, 0, 0, 0).expect("a date")
}

/// The hourly bars of the week from that Sunday on, where `grid` trades.
fn week(grid: Grid) -> Vec<Kline> {
    (0..6 * 24)
        .map(|hour| sunday_evening() + hour * HOUR)
        .filter(|open| grid.trades_at(*open))
        .map(|open| Kline {
            open_time: open,
            close_time: open + HOUR - 1,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: 1.0,
        })
        .collect()
}

/// The New York day of the month and hour each of the first eight closed trades was entered at.
fn entries(symbol: SymbolInfo, grid: Grid) -> Vec<(i64, i64)> {
    let reads: String = (0..8)
        .map(|index| {
            format!(
                "plot(barstate.islast and n > {index} ? dayofmonth(strategy.closedtrades.entry_time({index}), \"America/New_York\") : na)\n\
                 plot(barstate.islast and n > {index} ? hour(strategy.closedtrades.entry_time({index}), \"America/New_York\") : na)\n"
            )
        })
        .collect();
    let source = format!(
        "//@version=6\nstrategy(\"P\", pyramiding = 100)\n\
         strategy.risk.max_intraday_filled_orders(2)\n\
         strategy.entry(\"L\" + str.tostring(bar_index), strategy.long)\n\
         n = strategy.closedtrades\n{reads}"
    );
    let mut chart = ExecutionController::new(
        &source,
        HashMap::new(),
        symbol,
        None,
        Limits::default(),
        &NoLibraries,
        None,
        None,
    )
    .expect("compiles")
    .with_bar_seconds(3_600.0);
    let bars = week(grid);
    let update = chart.update(&bars, None, bars.last().expect("bars").close_time + 1);
    assert!(update.error.is_none(), "{:?}", update.error);
    let last = |index: usize| {
        update.output.plots[index]
            .values
            .last()
            .copied()
            .flatten()
            .map(|value| value as i64)
    };
    (0..8)
        .map(|trade| {
            (
                last(2 * trade).expect("a day"),
                last(2 * trade + 1).expect("an hour"),
            )
        })
        .collect()
}

#[test]
fn a_pairs_strategy_days_roll_over_at_five_new_york_time() {
    let pair = SymbolInfo {
        kind: "forex".to_owned(),
        grid: Grid::Forex,
        trading_day_hours: Some(Grid::Forex),
        ..SymbolInfo::of_ticker_id("OANDA:EUR_USD")
    };
    assert_eq!(
        entries(pair, Grid::Forex),
        [
            (6, 18),
            (6, 19),
            (7, 18),
            (7, 19),
            (8, 18),
            (8, 19),
            (9, 18),
            (9, 19)
        ]
    );
}

#[test]
fn a_metals_strategy_days_hold_no_bar_before_six() {
    let gold = SymbolInfo {
        kind: "cfd".to_owned(),
        grid: Grid::Globex,
        trading_day_hours: Some(Grid::Globex),
        ..SymbolInfo::of_ticker_id("OANDA:XAU_USD")
    };
    assert_eq!(
        entries(gold, Grid::Globex),
        [
            (6, 19),
            (6, 20),
            (7, 19),
            (7, 20),
            (8, 19),
            (8, 20),
            (9, 19),
            (9, 20)
        ]
    );
}
