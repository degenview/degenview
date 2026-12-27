//! The report's comparisons: the Sharpe ratio and what buying and holding would have done. Both
//! follow TradingView's Strategy Tester, measured on its chart.

use super::{OpenTrade, StrategySettings, Trade};
use degenview_market_core::calendar::civil_from_days;
use degenview_market_core::market::bucket::Grid;

/// `(time, price)` of the first entry the strategy made.
pub(super) fn first_entry<'a>(
    closed: impl IntoIterator<Item = &'a Trade>,
    open: &[OpenTrade],
) -> Option<(i64, f64)> {
    let closed = closed.into_iter().map(|t| (t.entry_time, t.entry_price));
    let open = open.iter().map(|t| (t.entry_time, t.entry_price));
    closed.chain(open).min_by_key(|&(time, _)| time)
}

/// The month `time` trades in, counted so that the next month is one more.
fn month(grid: Grid, time: i64) -> i64 {
    let (year, month, _) = civil_from_days(grid.trading_day(time));
    year * 12 + month
}

/// The mean monthly return above the risk-free rate over the standard deviation of the monthly
/// returns (the whole population's), not annualised.
///
/// A month's equity counts closed trades only; a position still open adds its profit to the last
/// month. The months run from the first entry's to the last trade's (to the last bar's while a
/// position is open). The first is the one the others are measured from, unless a trade closed in
/// it, when its own return counts, from the initial capital.
pub(super) fn sharpe_ratio<'a>(
    settings: &StrategySettings,
    closed: impl IntoIterator<Item = &'a Trade>,
    first_entry: Option<i64>,
    open: Option<(i64, f64)>,
    grid: Grid,
) -> Option<f64> {
    let first = month(grid, first_entry?);
    let exits: Vec<(i64, f64)> = closed
        .into_iter()
        .map(|trade| (month(grid, trade.exit_time), trade.profit))
        .collect();
    let last = match open {
        Some((time, _)) => month(grid, time),
        None => exits.iter().map(|&(month, _)| month).max()?,
    };
    // Trades close in the order of their bars, so one pass over them follows the months.
    let mut exits_left = exits.iter().peekable();
    let mut equity = settings.initial_capital;
    let mut previous = settings.initial_capital;
    let mut returns = Vec::new();
    for current in first..=last {
        let mut closed_here = false;
        while let Some(&(_, profit)) = exits_left.next_if(|(month, _)| *month <= current) {
            equity += profit;
            closed_here = true;
        }
        let marked = match open {
            Some((_, profit)) if current == last => equity + profit,
            _ => equity,
        };
        if current > first || closed_here {
            if previous <= 0.0 {
                return None;
            }
            returns.push(marked / previous - 1.0);
        }
        previous = marked;
    }
    if returns.len() < 2 {
        return None;
    }
    let count = returns.len() as f64;
    let mean = returns.iter().sum::<f64>() / count;
    let deviation = (returns.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / count).sqrt();
    (deviation > 0.0).then(|| (mean - settings.risk_free_rate / 100.0 / 12.0) / deviation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::calendar::days_from_civil;

    fn at(year: i64, month: i64, day: i64) -> i64 {
        days_from_civil(year, month, day) * 86_400_000
    }

    fn closed(entry: i64, exit: i64, profit: f64) -> Trade {
        Trade {
            entry_time: entry,
            exit_time: exit,
            profit,
            ..Trade::default()
        }
    }

    fn settings(initial_capital: f64) -> StrategySettings {
        StrategySettings {
            initial_capital,
            ..StrategySettings::default()
        }
    }

    /// TradingView's own run (BINANCE:BTCUSDT daily, 100% of equity, 10 000 capital): three closed
    /// trades and one still open, whose Sharpe ratio its report gave as below.
    #[test]
    fn the_sharpe_ratio_matches_tradingviews() {
        let trades = [
            closed(at(2025, 3, 16), at(2025, 6, 11), 3_074.966_3),
            closed(at(2025, 7, 21), at(2025, 11, 6), -1_491.730_7),
            closed(at(2026, 2, 11), at(2026, 4, 2), -122.385_6),
        ];
        let sharpe = sharpe_ratio(
            &settings(10_000.0),
            &trades,
            Some(at(2025, 3, 16)),
            Some((at(2026, 12, 27), -4_025.151_152_8)),
            Grid::Utc,
        );
        assert!((sharpe.unwrap() + 0.092_600_276).abs() < 1e-6, "{sharpe:?}");
    }

    /// TradingView again: with nothing open the months stop at the last exit, and an entry month a
    /// trade closed in counts from the initial capital (20 months, its report said by its figure).
    #[test]
    fn a_trade_closed_in_the_first_month_counts_and_a_flat_end_does_not() {
        let trades = [
            closed(at(2025, 3, 6), at(2025, 3, 26), -354.599_9),
            closed(at(2026, 9, 11), at(2026, 10, 11), 808.679_5),
        ];
        let settings = StrategySettings {
            risk_free_rate: 0.0,
            ..settings(10_000.0)
        };
        let sharpe = sharpe_ratio(&settings, &trades, Some(at(2025, 3, 6)), None, Grid::Utc);
        assert!((sharpe.unwrap() - 0.119_689_7).abs() < 1e-5, "{sharpe:?}");
    }

    #[test]
    fn a_run_within_one_month_has_no_sharpe_ratio() {
        let trades = [closed(at(2025, 3, 6), at(2025, 3, 26), 10.0)];
        let sharpe = sharpe_ratio(
            &settings(10_000.0),
            &trades,
            Some(at(2025, 3, 6)),
            None,
            Grid::Utc,
        );
        assert_eq!(sharpe, None);
    }

    #[test]
    fn buying_and_holding_starts_at_the_earliest_entry() {
        let trades = [Trade {
            entry_time: 20,
            entry_price: 200.0,
            ..Trade::default()
        }];
        let open = [OpenTrade {
            entry_time: 10,
            entry_price: 100.0,
            ..OpenTrade::default()
        }];
        assert_eq!(first_entry(&trades, &open), Some((10, 100.0)));
        assert_eq!(first_entry([], &[]), None);
    }
}
