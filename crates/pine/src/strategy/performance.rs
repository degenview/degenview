//! The report's comparisons: the Sharpe ratio and what buying and holding would have done. Both
//! follow TradingView's Strategy Tester, measured on its chart.

use super::{OpenTrade, StrategySettings, Trade};
use degenview_market_core::calendar::{civil_from_days, days_from_civil};

const DAY_MS: i64 = 86_400_000;

/// `(time, price)` of the first entry the strategy made.
pub(super) fn first_entry<'a>(
    closed: impl IntoIterator<Item = &'a Trade>,
    open: &[OpenTrade],
) -> Option<(i64, f64)> {
    let closed = closed.into_iter().map(|t| (t.entry_time, t.entry_price));
    let open = open.iter().map(|t| (t.entry_time, t.entry_price));
    closed.chain(open).min_by_key(|&(time, _)| time)
}

/// The month the day `days` falls in, counted so that the next month is one more.
fn month(days: i64) -> i64 {
    let (year, month, _) = civil_from_days(days);
    year * 12 + month
}

/// Whether the day `last` is less than three months after the day `first`.
fn within_three_months(first: i64, last: i64) -> bool {
    let (year, month, day) = civil_from_days(first);
    let (year, month) = if month > 9 {
        (year + 1, month - 9)
    } else {
        (year, month + 3)
    };
    last < days_from_civil(year, month, day)
}

/// The mean return above the risk-free rate over the standard deviation of the returns (the whole
/// population's), not annualised. The returns are monthly, or daily (every calendar day) while the
/// last bar is less than three months after the first entry.
///
/// A period's equity counts closed trades only; a position still open adds its profit, before its
/// entry commission, to the period of the last bar. The periods run from the first entry's to the
/// last exit's (to the last bar's while a position is open). The first is the one the others are
/// measured from, unless a trade closed in it, when its own return counts, from the initial
/// capital. A strategy with a single trade has no ratio.
pub(super) fn sharpe_ratio<'a>(
    settings: &StrategySettings,
    closed: impl IntoIterator<Item = &'a Trade>,
    open: &[OpenTrade],
    open_profit: f64,
    last_bar: i64,
) -> Option<f64> {
    let closed: Vec<&Trade> = closed.into_iter().collect();
    if closed.len() + open.len() < 2 {
        return None;
    }
    let (first_time, _) = first_entry(closed.iter().copied(), open)?;
    // TradingView counts UTC days, whatever day the market's session belongs to.
    let utc_day = |time: i64| time.div_euclid(DAY_MS);
    let daily = within_three_months(utc_day(first_time), utc_day(last_bar));
    let period = |time| {
        let day = utc_day(time);
        if daily { day } else { month(day) }
    };
    let first = period(first_time);
    let last = if open.is_empty() {
        closed.iter().map(|trade| period(trade.exit_time)).max()?
    } else {
        period(last_bar)
    };
    // Trades close in the order of their bars, so one pass over them follows the periods.
    let mut exits = closed.iter().peekable();
    let mut equity = settings.initial_capital;
    let mut previous = settings.initial_capital;
    let mut returns = Vec::new();
    for current in first..=last {
        let mut closed_here = false;
        while let Some(trade) = exits.next_if(|trade| period(trade.exit_time) <= current) {
            equity += trade.profit;
            closed_here = true;
        }
        let marked = if current == last && !open.is_empty() {
            equity + open_profit
        } else {
            equity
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
    let periods_a_year = if daily { 365.0 } else { 12.0 };
    (deviation > 0.0).then(|| (mean - settings.risk_free_rate / 100.0 / periods_a_year) / deviation)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(year: i64, month: i64, day: i64) -> i64 {
        days_from_civil(year, month, day) * DAY_MS
    }

    fn closed(entry: i64, exit: i64, profit: f64) -> Trade {
        Trade {
            entry_time: entry,
            exit_time: exit,
            profit,
            ..Trade::default()
        }
    }

    fn open_since(entry_time: i64) -> OpenTrade {
        OpenTrade {
            entry_time,
            ..OpenTrade::default()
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
            &[open_since(at(2026, 9, 11))],
            -4_025.151_152_8,
            at(2026, 12, 27),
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
        let sharpe = sharpe_ratio(&settings, &trades, &[], 0.0, at(2026, 12, 27));
        assert!((sharpe.unwrap() - 0.119_689_7).abs() < 1e-5, "{sharpe:?}");
    }

    /// TradingView on AAPL: two trades less than three months back give daily returns, the
    /// weekends among them.
    #[test]
    fn a_short_run_is_measured_by_the_day() {
        let trades = [
            closed(at(2026, 10, 7), at(2026, 10, 20), 40.6),
            closed(at(2026, 11, 4), at(2026, 11, 18), 155.55),
        ];
        let sharpe = sharpe_ratio(&settings(10_000.0), &trades, &[], 0.0, at(2026, 12, 24));
        assert!((sharpe.unwrap() - 0.169_236_727).abs() < 1e-6, "{sharpe:?}");
    }

    /// Both of TradingView's sides of the switch, the same trade a day apart.
    #[test]
    fn three_months_back_is_measured_by_the_month() {
        assert!(!within_three_months(
            days_from_civil(2026, 9, 28),
            days_from_civil(2026, 12, 28)
        ));
        assert!(within_three_months(
            days_from_civil(2026, 9, 29),
            days_from_civil(2026, 12, 28)
        ));
    }

    #[test]
    fn a_single_trade_has_no_sharpe_ratio() {
        let trades = [closed(at(2025, 1, 10), at(2025, 8, 20), 2_000.0)];
        let sharpe = sharpe_ratio(&settings(10_000.0), &trades, &[], 0.0, at(2026, 12, 27));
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

    /// TradingView on CME_MINI:ESM2025 daily: the first trade is closed by the bar opening at 22:00
    /// UTC on 30 April, which the futures market calls 1 May. It counts in April.
    #[test]
    fn the_sharpe_ratios_months_are_utc_ones() {
        let trades = [
            closed(1_742_248_800_000, 1_746_050_400_000, -5_700.0),
            closed(1_746_482_400_000, 1_747_778_400_000, 14_362.5),
        ];
        let sharpe = sharpe_ratio(&settings(1_000_000.0), &trades, &[], 0.0, 1_750_284_000_000);
        assert!(
            (sharpe.unwrap() - 0.268_629_754_4).abs() < 1e-9,
            "{sharpe:?}"
        );
    }
}
