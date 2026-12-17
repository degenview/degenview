//! Strategy reports to draw in tests: trades three bars apart on 10,000 of capital.

use degenview_pine::strategy::risk::RiskFigures;
use degenview_pine::strategy::{StrategyReport, Trade};

pub(crate) fn trade(id: usize, long: bool, profit: f64) -> Trade {
    Trade {
        id,
        entry_id: "Long".into(),
        exit_id: "Exit".into(),
        is_long: long,
        quantity: 1.0,
        entry_bar: id * 3,
        entry_time: 0,
        entry_price: 100.0 + id as f64,
        exit_bar: id * 3 + 2,
        exit_time: 0,
        exit_price: 101.0 + id as f64,
        commission: 0.0,
        profit,
        ..Trade::default()
    }
}

pub(crate) fn strategy(trades: usize) -> StrategyReport {
    strategy_of((1..=trades).map(|id| if id % 3 == 0 { -40.0 } else { 65.0 }))
}

/// A strategy that closed a trade for each of `profits`, three bars apart, on 10,000 of capital,
/// its equity the closed profits plus a little open-trade drift.
pub(crate) fn strategy_of(profits: impl Iterator<Item = f64>) -> StrategyReport {
    let trades: Vec<Trade> = profits
        .enumerate()
        .map(|(index, profit)| trade(index + 1, index % 2 == 1, profit))
        .collect();
    let capital = 10_000.0;
    // A handful of trades stands for a run of a few days, too short for the yearly figures.
    let long = trades.len() >= 10;
    let bars = trades.len() * 3 + 6;
    let equity = (0..bars)
        .map(|bar| {
            let closed: f64 = trades
                .iter()
                .filter(|trade| trade.exit_bar <= bar)
                .map(|trade| trade.profit)
                .sum();
            capital + closed + (bar as f64 * 0.9).sin() * 12.0
        })
        .collect();
    StrategyReport {
        settings: degenview_pine::strategy::StrategySettings {
            initial_capital: capital,
            ..Default::default()
        },
        trades,
        open_trades: Vec::new(),
        equity,
        open_profit: 0.0,
        sharpe_ratio: long.then_some(0.31),
        buy_and_hold_return: long.then_some(0.054),
        risk: RiskFigures {
            sortino_ratio: long.then_some(0.52),
            annual_return: long.then_some(0.384),
            annual_volatility: long.then_some(0.062),
            omega_ratio: long.then_some(1.74),
            too_short: !long,
        },
        chart: crate::model::ChartKind::Standard,
    }
}
