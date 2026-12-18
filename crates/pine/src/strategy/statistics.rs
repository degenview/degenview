//! What a finished backtest says beyond its headline figures: what it earned for the risk it took,
//! judged by the equity each trading day ended with, and what its trades were like.
//!
//! A year is as long as the data shows: the ratios are scaled by how many days a year traded, which
//! is every one for a coin and about 242 for China's futures, and by how many candles it has where
//! they are longer than a day. The return that comes without risk is taken as nothing.

use super::{StrategyReport, Trade};

/// The fewest trading days worth a yearly figure; below this it says nothing.
pub const MIN_DAYS: usize = 30;
const YEAR_DAYS: f64 = 365.0;

/// The equity a trading day ended with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DayEquity {
    /// Days since the epoch, of the date the day counts for.
    pub day: i64,
    pub equity: f64,
}

/// The trades of one direction.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SideStatistics {
    pub trades: usize,
    pub net_profit: f64,
    pub win_rate: Option<f64>,
    pub profit_factor: Option<f64>,
    /// The average winning trade as a multiple of the average losing one.
    pub win_loss_ratio: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Statistics {
    /// The return on the capital a year, not compounded.
    pub annual_return: Option<f64>,
    pub sharpe: Option<f64>,
    /// As `sharpe`, over the losing days' spread alone.
    pub sortino: Option<f64>,
    /// `annual_return` as a multiple of the deepest fall.
    pub calmar: Option<f64>,
    /// The most calendar days from a high to the next, or to the end where none came.
    pub longest_drawdown_days: Option<i64>,
    pub win_loss_ratio: Option<f64>,
    pub largest_win: Option<f64>,
    /// As a positive amount.
    pub largest_loss: Option<f64>,
    pub wins_in_a_row: usize,
    pub losses_in_a_row: usize,
    pub average_bars: Option<f64>,
    pub average_held_ms: Option<f64>,
    pub commission: f64,
    /// The commission as a fraction of what the winning trades made.
    pub commission_share: Option<f64>,
    pub long: SideStatistics,
    pub short: SideStatistics,
}

impl Statistics {
    pub fn of(report: &StrategyReport) -> Self {
        let trades = &report.trades;
        let all = side(trades.iter());
        let count = trades.len() as f64;
        let mean = |value: fn(&Trade) -> f64| {
            (!trades.is_empty()).then(|| trades.iter().map(value).sum::<f64>() / count)
        };
        let commission = trades.iter().map(|trade| trade.commission).sum();
        let gross_profit = report.gross_profit();
        let extreme = |sign: f64| {
            trades
                .iter()
                .map(|trade| trade.profit * sign)
                .filter(|amount| *amount > 0.0)
                .reduce(f64::max)
        };
        let annual_return = annual_return(report);
        let (sharpe, sortino) = ratios(report);
        let (_, deepest) = report.max_drawdown();
        Self {
            annual_return,
            sharpe,
            sortino,
            calmar: annual_return
                .filter(|_| deepest > 0.0)
                .map(|annual| annual / deepest),
            longest_drawdown_days: longest_drawdown(report),
            win_loss_ratio: all.win_loss_ratio,
            largest_win: extreme(1.0),
            largest_loss: extreme(-1.0),
            wins_in_a_row: in_a_row(trades, |profit| profit > 0.0),
            losses_in_a_row: in_a_row(trades, |profit| profit < 0.0),
            average_bars: mean(|trade| trade.exit_bar.saturating_sub(trade.entry_bar) as f64),
            average_held_ms: mean(|trade| (trade.exit_time - trade.entry_time) as f64),
            commission,
            commission_share: (gross_profit > 0.0).then(|| commission / gross_profit),
            long: side(trades.iter().filter(|trade| trade.is_long)),
            short: side(trades.iter().filter(|trade| !trade.is_long)),
        }
    }
}

fn side<'a>(trades: impl Iterator<Item = &'a Trade>) -> SideStatistics {
    let (mut count, mut wins, mut losses) = (0_usize, 0_usize, 0_usize);
    let (mut won, mut lost) = (0.0, 0.0);
    for trade in trades {
        count += 1;
        if trade.profit > 0.0 {
            wins += 1;
            won += trade.profit;
        } else if trade.profit < 0.0 {
            losses += 1;
            lost -= trade.profit;
        }
    }
    SideStatistics {
        trades: count,
        net_profit: won - lost,
        win_rate: (count > 0).then(|| wins as f64 / count as f64),
        profit_factor: (losses > 0).then(|| won / lost),
        win_loss_ratio: (wins > 0 && losses > 0)
            .then(|| (won / wins as f64) / (lost / losses as f64)),
    }
}

/// The longest run of trades whose profit is as `wanted`; one that made nothing ends a run.
fn in_a_row(trades: &[Trade], wanted: fn(f64) -> bool) -> usize {
    trades
        .split(|trade| !wanted(trade.profit))
        .map(<[Trade]>::len)
        .max()
        .unwrap_or(0)
}

/// How many years the days span, for a run of at least [`MIN_DAYS`].
fn years(days: &[DayEquity]) -> Option<f64> {
    let (first, last) = (days.first()?, days.last()?);
    (days.len() >= MIN_DAYS).then(|| (last.day - first.day + 1) as f64 / YEAR_DAYS)
}

fn annual_return(report: &StrategyReport) -> Option<f64> {
    years(&report.days).map(|years| report.return_fraction() / years)
}

/// The Sharpe and the Sortino ratio. None where the equity did not stay above nothing, as a return
/// on it has no meaning, or never moved.
fn ratios(report: &StrategyReport) -> (Option<f64>, Option<f64>) {
    let Some(years) = years(&report.days) else {
        return (None, None);
    };
    let mut before = report.settings.initial_capital;
    let mut returns = Vec::with_capacity(report.days.len());
    for day in &report.days {
        if before <= 0.0 {
            return (None, None);
        }
        returns.push(day.equity / before - 1.0);
        before = day.equity;
    }
    let count = returns.len() as f64;
    let mean = returns.iter().sum::<f64>() / count;
    let spread = returns.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / (count - 1.0);
    let downside = returns.iter().map(|r| r.min(0.0).powi(2)).sum::<f64>() / count;
    let per_year = count / years;
    let ratio = |variance: f64| (variance > 0.0).then(|| mean / variance.sqrt() * per_year.sqrt());
    (ratio(spread), ratio(downside))
}

fn longest_drawdown(report: &StrategyReport) -> Option<i64> {
    let mut high = report.settings.initial_capital;
    let mut high_day = report.days.first()?.day;
    let (mut longest, mut fell) = (0, false);
    for day in &report.days {
        if day.equity >= high {
            // The day of a new high ends the fall there was before it.
            if fell {
                longest = longest.max(day.day - high_day);
            }
            (high, high_day, fell) = (day.equity, day.day, false);
        } else {
            longest = longest.max(day.day - high_day);
            fell = true;
        }
    }
    Some(longest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strategy::StrategySettings;

    fn report(trades: Vec<Trade>, days: &[(i64, f64)]) -> StrategyReport {
        StrategyReport {
            settings: StrategySettings {
                initial_capital: 1_000.0,
                ..Default::default()
            },
            trades,
            open_trades: Vec::new(),
            equity: days.iter().map(|(_, equity)| *equity).collect(),
            days: days
                .iter()
                .map(|&(day, equity)| DayEquity { day, equity })
                .collect(),
            open_profit: 0.0,
            chart: degenview_bars::ChartKind::Standard,
        }
    }

    fn trade(is_long: bool, profit: f64) -> Trade {
        Trade {
            is_long,
            profit,
            commission: 1.0,
            entry_bar: 2,
            exit_bar: 5,
            entry_time: 0,
            exit_time: 900_000,
            ..Default::default()
        }
    }

    fn near(value: Option<f64>, expected: f64) {
        let value = value.expect("a figure");
        assert!((value - expected).abs() < 1e-9, "{value} is not {expected}");
    }

    #[test]
    fn trades_are_judged_together_and_by_direction() {
        let profits = [
            (true, 30.0),
            (true, 10.0),
            (false, -5.0),
            (false, 0.0),
            (true, -15.0),
            (false, -10.0),
            (false, 20.0),
        ];
        let trades = profits.map(|(long, profit)| trade(long, profit)).to_vec();
        let found = Statistics::of(&report(trades, &[]));
        // Three wins of 20 on average, three losses of 10.
        near(found.win_loss_ratio, 2.0);
        assert_eq!(
            (found.largest_win, found.largest_loss),
            (Some(30.0), Some(15.0))
        );
        // The trade that made nothing ends the run of losses.
        assert_eq!((found.wins_in_a_row, found.losses_in_a_row), (2, 2));
        near(found.average_bars, 3.0);
        near(found.average_held_ms, 900_000.0);
        assert_eq!(found.commission, 7.0);
        near(found.commission_share, 7.0 / 60.0);
        assert_eq!((found.long.trades, found.short.trades), (3, 4));
        assert_eq!((found.long.net_profit, found.short.net_profit), (25.0, 5.0));
        near(found.long.win_rate, 2.0 / 3.0);
        near(found.short.profit_factor, 20.0 / 15.0);
    }

    #[test]
    fn a_year_is_as_long_as_the_days_that_traded() {
        // Up 2% and down 1% by turns, on weekdays only: 40 of them are 54 days.
        let (mut days, mut equity) = (Vec::new(), 1_000.0);
        for index in 0..40_i64 {
            equity *= if index % 2 == 0 { 1.02 } else { 0.99 };
            days.push((index / 5 * 7 + index % 5, equity));
        }
        let run = report(Vec::new(), &days);
        let found = Statistics::of(&run);
        let years = 54.0 / 365.0;
        near(found.annual_return, (equity / 1_000.0 - 1.0) / years);
        let per_year = (40.0 / years).sqrt();
        near(
            found.sharpe,
            0.005 / (0.000_225_f64 * 40.0 / 39.0).sqrt() * per_year,
        );
        near(found.sortino, 0.005 / 0.000_05_f64.sqrt() * per_year);
        near(
            found.calmar,
            found.annual_return.unwrap() / run.max_drawdown().1,
        );

        let short = Statistics::of(&report(Vec::new(), &days[..MIN_DAYS - 1]));
        assert_eq!(
            (short.annual_return, short.sharpe, short.calmar),
            (None, None, None)
        );
    }

    #[test]
    fn a_fall_lasts_from_a_high_to_the_next_or_to_the_end() {
        let longest =
            |days: &[(i64, f64)]| Statistics::of(&report(Vec::new(), days)).longest_drawdown_days;
        let recovered = [(1, 1_100.0), (2, 1_000.0), (9, 1_200.0), (11, 1_150.0)];
        assert_eq!(longest(&recovered), Some(8));
        assert_eq!(longest(&[(1, 990.0), (4, 980.0), (21, 985.0)]), Some(20));
        assert_eq!(longest(&[]), None);
    }

    #[test]
    fn a_strategy_that_lost_everything_has_no_ratio() {
        let days: Vec<(i64, f64)> = (0..40)
            .map(|day| (day, 500.0 - day as f64 * 20.0))
            .collect();
        let found = Statistics::of(&report(Vec::new(), &days));
        assert_eq!((found.sharpe, found.sortino), (None, None));
        assert!(found.annual_return.unwrap() < 0.0);
    }
}
