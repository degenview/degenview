//! Funding of perpetual futures applied to a finished run: every funding event charges the trades
//! open over it, and the equity curve carries the running total from the event's bar on.

use degenview_market_core::{FundingRate, Kline};
use degenview_pine::strategy::StrategyReport;

/// A run's report with funding taken into it.
pub struct FundingApplied {
    /// The report with each trade's profit, the open profit and the equity curve after funding.
    pub report: StrategyReport,
    /// Funding over the whole run: negative when the account paid more than it received.
    pub total: f64,
    /// Funding events that fell over an open trade.
    pub events: usize,
}

/// `report` with the funding of `rates` applied. An event at `t` is paid by every trade with
/// `entry_time <= t < exit_time` (open trades: every one entered by `t`): `quantity × price ×
/// rate`, a long paying it and a short receiving it. `price` is the event's mark price; without
/// one, the open of the bar the event falls on when it falls on a bar's open, else the close of
/// the bar it falls in (the last bar before it when it falls in a hole). The equity curve moves
/// from the bar the event falls in (the first one after a hole) onward. Events outside the bars
/// are ignored. Takes time in the number of events plus trades (times a logarithm), not their
/// product: a long sweep has thousands of each. The ratios and risk figures are measured again.
pub fn apply_funding(
    report: &StrategyReport,
    bars: &[Kline],
    timeframe_ms: i64,
    rates: &[FundingRate],
) -> FundingApplied {
    let mut funded = report.clone();
    let (Some(first), Some(last)) = (bars.first(), bars.last()) else {
        return FundingApplied {
            report: funded,
            total: 0.0,
            events: 0,
        };
    };
    let end = last.open_time + timeframe_ms;
    // The events over the bars, in time order, each with the bar its equity step lands on and
    // `price × rate`: what one contract of a short receives.
    let mut timed: Vec<(i64, usize, f64)> = rates
        .iter()
        .filter(|event| first.open_time <= event.time_ms && event.time_ms < end)
        .map(|event| {
            let t = event.time_ms;
            // Bars opened at or before the event; the last of them holds it unless it ended before.
            let opened = bars.partition_point(|bar| bar.open_time <= t);
            let before = opened.saturating_sub(1);
            let bar = &bars[before];
            let inside = t < bar.open_time + timeframe_ms;
            let bar_price = if t == bar.open_time {
                bar.open
            } else {
                bar.close
            };
            let price = event
                .mark_price
                .filter(|mark| *mark > 0.0)
                .unwrap_or(bar_price);
            (t, if inside { before } else { opened }, price * event.rate)
        })
        .collect();
    timed.sort_by_key(|&(t, _, _)| t);
    let count = timed.len();
    // prefix[i]: the sum of `price × rate` over the first i events.
    let mut prefix = Vec::with_capacity(count + 1);
    prefix.push(0.0);
    for &(_, _, per_contract) in &timed {
        prefix.push(prefix.last().copied().unwrap_or(0.0) + per_contract);
    }
    // The signed contracts (a short positive) and the trades over each event, as differences.
    let mut contracts = vec![0.0; count + 1];
    let mut over = vec![0i64; count + 1];
    let first_at = |time: i64| timed.partition_point(|&(t, _, _)| t < time);
    let mut cover = |is_long: bool, quantity: f64, from: usize, to: usize| -> f64 {
        if from >= to {
            return 0.0;
        }
        let signed = if is_long { -quantity } else { quantity };
        contracts[from] += signed;
        contracts[to] -= signed;
        over[from] += 1;
        over[to] -= 1;
        signed * (prefix[to] - prefix[from])
    };
    for (trade, funded_trade) in report.trades.iter().zip(funded.trades.iter_mut()) {
        let (from, to) = (first_at(trade.entry_time), first_at(trade.exit_time));
        funded_trade.profit += cover(trade.is_long, trade.quantity, from, to);
    }
    for trade in &report.open_trades {
        let from = first_at(trade.entry_time);
        funded.open_profit += cover(trade.is_long, trade.quantity, from, count);
    }
    // Funding added to the equity from a bar onward, before the running sum.
    let mut equity_steps = vec![0.0; bars.len()];
    let (mut total, mut events) = (0.0, 0);
    let (mut signed, mut trades_over) = (0.0, 0i64);
    for (index, &(_, moves_at, per_contract)) in timed.iter().enumerate() {
        signed += contracts[index];
        trades_over += over[index];
        if trades_over > 0 {
            let amount = signed * per_contract;
            events += 1;
            total += amount;
            if let Some(step) = equity_steps.get_mut(moves_at) {
                *step += amount;
            }
        }
    }
    let mut running = 0.0;
    for (value, step) in funded.equity.iter_mut().zip(equity_steps) {
        running += step;
        *value += running;
    }
    // Exclusive ends: a candle closes on the last millisecond of its time.
    let spans = bars.iter().map(|bar| (bar.open_time, bar.close_time + 1));
    FundingApplied {
        report: funded.remeasured(spans),
        total,
        events,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_pine::strategy::{OpenTrade, StrategySettings, Trade};

    const HOUR: i64 = 3_600_000;
    const T0: i64 = 1_700_000_000_000 - 1_700_000_000_000 % HOUR;

    fn bars(count: usize) -> Vec<Kline> {
        (0..count)
            .map(|index| {
                let close = 100.0 + index as f64;
                Kline {
                    open_time: T0 + index as i64 * HOUR,
                    close_time: T0 + (index as i64 + 1) * HOUR,
                    open: close,
                    high: close,
                    low: close,
                    close,
                    volume: 1.0,
                }
            })
            .collect()
    }

    fn trade(is_long: bool, entry_bar: usize, exit_bar: usize, quantity: f64) -> Trade {
        Trade {
            is_long,
            quantity,
            entry_bar,
            entry_time: T0 + entry_bar as i64 * HOUR,
            entry_price: 100.0,
            exit_bar,
            exit_time: T0 + exit_bar as i64 * HOUR,
            exit_price: 100.0,
            profit: 10.0,
            ..Trade::default()
        }
    }

    fn report(trades: Vec<Trade>, open_trades: Vec<OpenTrade>, bars: usize) -> StrategyReport {
        StrategyReport {
            settings: StrategySettings {
                initial_capital: 1_000.0,
                ..StrategySettings::default()
            },
            trades,
            open_trades,
            equity: vec![1_000.0; bars],
            open_profit: 0.0,
            sharpe_ratio: None,
            risk: Default::default(),
            buy_and_hold_return: None,
            chart: crate::model::ChartKind::default(),
        }
    }

    fn rate(bar: usize, offset: i64, rate: f64, mark: Option<f64>) -> FundingRate {
        FundingRate {
            time_ms: T0 + bar as i64 * HOUR + offset,
            rate,
            mark_price: mark,
        }
    }

    #[test]
    fn a_long_pays_positive_funding_and_a_short_receives_it() {
        let bars = bars(10);
        let long = report(vec![trade(true, 1, 5, 2.0)], vec![], 10);
        let short = report(vec![trade(false, 1, 5, 2.0)], vec![], 10);
        let rates = [rate(3, 0, 0.001, Some(100.0))];
        let paid = apply_funding(&long, &bars, HOUR, &rates);
        let got = apply_funding(&short, &bars, HOUR, &rates);
        assert!((paid.total + 0.2).abs() < 1e-12, "{}", paid.total);
        assert!((got.total - 0.2).abs() < 1e-12, "{}", got.total);
        assert!((paid.report.trades[0].profit - 9.8).abs() < 1e-12);
        assert!((got.report.trades[0].profit - 10.2).abs() < 1e-12);
        assert_eq!((paid.events, got.events), (1, 1));
        // A negative rate turns it round.
        let reversed = apply_funding(&long, &bars, HOUR, &[rate(3, 0, -0.001, Some(100.0))]);
        assert!((reversed.total - 0.2).abs() < 1e-12);
    }

    #[test]
    fn boundary_entry_pays_and_boundary_exit_does_not() {
        let bars = bars(10);
        let report = report(vec![trade(true, 2, 6, 1.0)], vec![], 10);
        let at_entry = apply_funding(&report, &bars, HOUR, &[rate(2, 0, 0.01, Some(100.0))]);
        assert_eq!(at_entry.events, 1);
        assert!((at_entry.total + 1.0).abs() < 1e-12);
        let at_exit = apply_funding(&report, &bars, HOUR, &[rate(6, 0, 0.01, Some(100.0))]);
        assert_eq!(at_exit.events, 0);
        assert_eq!(at_exit.total, 0.0);
        assert_eq!(at_exit.report.trades[0].profit, 10.0);
    }

    #[test]
    fn mark_price_is_used_when_present_else_the_bar_close() {
        let bars = bars(10);
        let report = report(vec![trade(true, 0, 9, 1.0)], vec![], 10);
        let marked = apply_funding(&report, &bars, HOUR, &[rate(4, 600_000, 0.01, Some(200.0))]);
        assert!((marked.total + 2.0).abs() < 1e-12);
        // Bar 4 closes at 104.
        let unmarked = apply_funding(&report, &bars, HOUR, &[rate(4, 600_000, 0.01, None)]);
        assert!((unmarked.total + 1.04).abs() < 1e-12);
        let zero_mark = apply_funding(&report, &bars, HOUR, &[rate(4, 600_000, 0.01, Some(0.0))]);
        assert!((zero_mark.total + 1.04).abs() < 1e-12);
    }

    #[test]
    fn funding_lowers_the_equity_from_the_events_bar_onward() {
        let bars = bars(10);
        let report = report(vec![trade(true, 0, 9, 1.0)], vec![], 10);
        let funded = apply_funding(
            &report,
            &bars,
            HOUR,
            &[
                rate(3, 1_000, 0.01, Some(100.0)),
                rate(6, 0, 0.01, Some(100.0)),
            ],
        );
        let equity = &funded.report.equity;
        assert_eq!(&equity[..3], &[1_000.0; 3]);
        assert!(
            equity[3..6]
                .iter()
                .all(|value| (value - 999.0).abs() < 1e-9)
        );
        assert!(equity[6..].iter().all(|value| (value - 998.0).abs() < 1e-9));
        assert_eq!(funded.events, 2);
    }

    #[test]
    fn the_growth_of_a_year_is_that_of_the_funded_equity() {
        // Fifty days of hourly bars, a long paying a tenth of the capital half way through.
        let count = 50 * 24;
        let bars = bars(count);
        let report = report(vec![trade(true, 0, count - 1, 1.0)], vec![], count);
        let funded = apply_funding(&report, &bars, HOUR, &[rate(600, 0, 1.0, Some(100.0))]);
        let growth = funded.report.risk.annual_return.expect("over thirty days");
        assert!((growth - (0.9_f64.powf(365.0 / 50.0) - 1.0)).abs() < 1e-6);
    }

    #[test]
    fn open_trades_pay_until_the_end_and_events_outside_the_bars_are_ignored() {
        let bars = bars(10);
        let open = OpenTrade {
            is_long: true,
            quantity: 1.0,
            entry_bar: 5,
            entry_time: T0 + 5 * HOUR,
            entry_price: 100.0,
            ..OpenTrade::default()
        };
        let report = report(vec![], vec![open], 10);
        let funded = apply_funding(
            &report,
            &bars,
            HOUR,
            &[
                rate(4, 0, 0.01, Some(100.0)),
                rate(9, 0, 0.01, Some(100.0)),
                rate(10, 0, 0.01, Some(100.0)),
                rate(0, -HOUR, 0.01, Some(100.0)),
            ],
        );
        assert_eq!(funded.events, 1);
        assert!((funded.report.open_profit + 1.0).abs() < 1e-12);
        assert!((funded.report.equity[9] - 999.0).abs() < 1e-12);
    }

    #[test]
    fn leverage_and_exposure_stay_raw() {
        use super::super::metrics::{keep_raw_leverage, row_metrics};
        let bars = bars(10);
        let mut raw = report(vec![trade(true, 1, 8, 5.0)], vec![], 10);
        raw.equity = (0..10).map(|index| 1_000.0 + index as f64).collect();
        let funded = apply_funding(&raw, &bars, HOUR, &[rate(2, 0, 0.5, Some(100.0))]);
        let expected = row_metrics(&raw, &bars, HOUR, 1.0, None);
        let mut metrics = row_metrics(&funded.report, &bars, HOUR, 1.0, None);
        assert_ne!(
            metrics.max_effective_leverage,
            expected.max_effective_leverage
        );
        keep_raw_leverage(&mut metrics, &raw, &bars, 1.0);
        assert_eq!(metrics.exposure, expected.exposure);
        assert_eq!(
            metrics.max_effective_leverage,
            expected.max_effective_leverage
        );
        assert_eq!(metrics.max_entry_leverage, expected.max_entry_leverage);
        assert_ne!(metrics.base.final_equity, expected.base.final_equity);
    }

    #[test]
    fn an_event_on_a_bars_open_takes_that_open_without_a_mark() {
        let mut bars = bars(10);
        // Bar 4 opens at 90 and closes at 104: the event at its open is priced at 90.
        bars[4].open = 90.0;
        let report = report(vec![trade(true, 0, 9, 1.0)], vec![], 10);
        let at_open = apply_funding(&report, &bars, HOUR, &[rate(4, 0, 0.01, None)]);
        assert!((at_open.total + 0.9).abs() < 1e-12, "{}", at_open.total);
        // Inside the bar it is still the bar's close.
        let inside = apply_funding(&report, &bars, HOUR, &[rate(4, 1, 0.01, None)]);
        assert!((inside.total + 1.04).abs() < 1e-12, "{}", inside.total);
    }

    /// The plain rule, one event at a time over every trade: what [`apply_funding`] must match.
    fn naive(
        report: &StrategyReport,
        bars: &[Kline],
        rates: &[FundingRate],
    ) -> (Vec<f64>, f64, f64, usize, Vec<f64>) {
        let mut trades = vec![0.0; report.trades.len()];
        let (mut open, mut total, mut events) = (0.0, 0.0, 0);
        let mut steps = vec![0.0; bars.len()];
        for event in rates {
            let t = event.time_ms;
            let bar = (t - T0).div_euclid(HOUR) as usize;
            if t < T0 || bar >= bars.len() {
                continue;
            }
            let price = event.mark_price.unwrap_or(if t == bars[bar].open_time {
                bars[bar].open
            } else {
                bars[bar].close
            });
            let charge = |is_long: bool, quantity: f64| {
                let payment = quantity * price * event.rate;
                if is_long { -payment } else { payment }
            };
            let (mut amount, mut charged) = (0.0, false);
            for (index, trade) in report.trades.iter().enumerate() {
                if trade.entry_time <= t && t < trade.exit_time {
                    trades[index] += charge(trade.is_long, trade.quantity);
                    amount += charge(trade.is_long, trade.quantity);
                    charged = true;
                }
            }
            for trade in &report.open_trades {
                if trade.entry_time <= t {
                    open += charge(trade.is_long, trade.quantity);
                    amount += charge(trade.is_long, trade.quantity);
                    charged = true;
                }
            }
            if charged {
                events += 1;
                total += amount;
                steps[bar] += amount;
            }
        }
        (trades, open, total, events, steps)
    }

    #[test]
    fn many_trades_and_events_match_the_plain_rule() {
        let bars = bars(2_000);
        let mut seed = 17u64;
        let mut next = |below: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) % below
        };
        let trades: Vec<Trade> = (0..600)
            .map(|_| {
                let entry = next(1_990) as usize;
                let exit = entry + 1 + next(40) as usize;
                trade(next(2) == 0, entry, exit.min(1_999), 0.5 + next(5) as f64)
            })
            .collect();
        let open = OpenTrade {
            is_long: false,
            quantity: 3.0,
            entry_bar: 1_500,
            entry_time: T0 + 1_500 * HOUR,
            entry_price: 100.0,
            ..OpenTrade::default()
        };
        let report = report(trades, vec![open], 2_000);
        // Events every eight hours, some at a bar's open without a mark, some inside a bar.
        let rates: Vec<FundingRate> = (0..250)
            .map(|index| {
                let offset = if index % 3 == 0 { 0 } else { 60_000 };
                let mark = (index % 2 == 0).then_some(100.0 + index as f64);
                rate(index * 8, offset, 0.0001 * (index as f64 - 100.0), mark)
            })
            .collect();
        let funded = apply_funding(&report, &bars, HOUR, &rates);
        let (trades, open, total, events, steps) = naive(&report, &bars, &rates);
        assert_eq!(funded.events, events);
        assert!(
            (funded.total - total).abs() < 1e-6,
            "{} {total}",
            funded.total
        );
        assert!((funded.report.open_profit - open).abs() < 1e-6);
        for (index, paid) in trades.iter().enumerate() {
            let got = funded.report.trades[index].profit - report.trades[index].profit;
            assert!((got - paid).abs() < 1e-6, "trade {index}: {got} {paid}");
        }
        let mut running = 0.0;
        for (index, step) in steps.iter().enumerate() {
            running += step;
            let got = funded.report.equity[index] - report.equity[index];
            assert!((got - running).abs() < 1e-6, "bar {index}: {got} {running}");
        }
    }

    #[test]
    fn no_events_means_zero_not_none() {
        let bars = bars(10);
        // As a run leaves it: with its ratios measured.
        let spans = bars.iter().map(|bar| (bar.open_time, bar.close_time + 1));
        let report = report(vec![trade(true, 1, 5, 1.0)], vec![], 10).remeasured(spans);
        let funded = apply_funding(&report, &bars, HOUR, &[]);
        assert_eq!((funded.total, funded.events), (0.0, 0));
        assert_eq!(funded.report, report);
    }
}
