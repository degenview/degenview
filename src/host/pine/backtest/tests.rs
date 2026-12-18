use super::*;
use crate::model::pine::strategy_properties::SettingOverrides;
use degenview_market_core::market::session::SessionMode;
use degenview_market_core::{DataSource, Kline, Timeframe};
use degenview_pine::compiler::program::{InputValue, SymbolInfo};
use degenview_pine::strategy::{CommissionType, QuantityType};
use degenview_pine::syntax::token::DiagnosticCategory;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

const START_MS: i64 = 1_700_000_000_000;
const SPACING_MS: i64 = 15 * 60_000;

fn bars(count: usize) -> Vec<Kline> {
    (0..count)
        .map(|index| {
            let close = 100.0 + 10.0 * (index as f64 / 12.0).sin();
            let open = if index == 0 {
                close
            } else {
                100.0 + 10.0 * ((index - 1) as f64 / 12.0).sin()
            };
            Kline {
                open_time: START_MS + index as i64 * SPACING_MS,
                close_time: START_MS + (index as i64 + 1) * SPACING_MS,
                open,
                high: open.max(close) + 0.5,
                low: open.min(close) - 0.5,
                close,
                volume: 100.0,
            }
        })
        .collect()
}

fn symbol() -> SymbolInfo {
    SymbolInfo::of_market(DataSource::Binance, "BTCUSDT", SessionMode::default())
}

const CROSS: &str = "//@version=6\n\
strategy(\"cross\", overlay=true, initial_capital=1000, commission_value=0)\n\
fast = ta.sma(close, 5)\n\
slow = ta.sma(close, 20)\n\
if ta.crossover(fast, slow)\n    strategy.entry(\"L\", strategy.long)\n\
if ta.crossunder(fast, slow)\n    strategy.entry(\"S\", strategy.short)\n";

fn run(
    source: &str,
    overrides: &SettingOverrides,
    cancel: bool,
) -> Result<degenview_pine::strategy::StrategyReport, degenview_pine::syntax::token::Diagnostic> {
    let program = compile_strategy(source)?;
    run_one(
        &program,
        HashMap::new(),
        symbol(),
        Timeframe::MINUTE_15,
        &bars(400),
        overrides,
        None,
        Arc::new(AtomicBool::new(cancel)),
    )
    .map(|run| run.report)
}

#[test]
fn runs_a_strategy_headlessly() {
    let report = run(CROSS, &SettingOverrides::default(), false).expect("runs");
    assert!(!report.trades.is_empty());
    assert_eq!(report.equity.len(), 400);
}

#[test]
fn overrides_replace_the_declared_settings() {
    let overrides = SettingOverrides {
        initial_capital: Some(5000.0),
        quantity: Some((QuantityType::PercentOfEquity, 300.0)),
        commission_percent: Some(0.05),
        ..Default::default()
    };
    let report = run(CROSS, &overrides, false).expect("runs");
    assert_eq!(report.settings.initial_capital, 5000.0);
    assert_eq!(report.settings.quantity_type, QuantityType::PercentOfEquity);
    assert_eq!(report.settings.quantity_value, 300.0);
    assert_eq!(report.settings.commission_type, CommissionType::Percent);
    assert_eq!(report.settings.commission_value, 0.05);
    assert!(!report.trades.is_empty());
    assert!(report.trades.iter().all(|trade| trade.commission > 0.0));
}

#[test]
fn rejects_an_indicator() {
    let error = compile_strategy("//@version=6\nindicator(\"x\")\nplot(close)\n").unwrap_err();
    assert!(
        error.message.contains("not a strategy"),
        "{}",
        error.message
    );
}

#[test]
fn cancellation_stops_the_run() {
    let error = run(CROSS, &SettingOverrides::default(), true).unwrap_err();
    assert_eq!(error.category, DiagnosticCategory::Cancellation);
}

mod metrics {
    use super::super::{PeriodStats, month_returns, row_metrics};
    use super::*;
    use degenview_market_core::calendar::days_from_civil;
    use degenview_pine::strategy::{OpenTrade, StrategyReport, StrategySettings, Trade};

    const HOUR_MS: i64 = 3_600_000;
    const DAY_MS: i64 = 24 * HOUR_MS;
    /// 2024-01-01T00:00:00Z.
    const JAN_1_2024: i64 = 1_704_067_200_000;

    fn bar_at(open_time: i64, spacing: i64, close: f64) -> Kline {
        Kline {
            open_time,
            close_time: open_time + spacing,
            open: close,
            high: close,
            low: close,
            close,
            volume: 1.0,
        }
    }

    fn flat_bars(first: i64, spacing: i64, count: usize) -> Vec<Kline> {
        (0..count)
            .map(|index| bar_at(first + index as i64 * spacing, spacing, 100.0))
            .collect()
    }

    fn settings() -> StrategySettings {
        StrategySettings {
            initial_capital: 1000.0,
            quantity_type: QuantityType::Fixed,
            quantity_value: 1.0,
            commission_type: CommissionType::Percent,
            commission_value: 0.0,
            slippage: 0,
            pyramiding: 1,
            currency: None,
            process_orders_on_close: false,
            calc_on_every_tick: false,
        }
    }

    fn report(equity: Vec<f64>, trades: Vec<Trade>, open_trades: Vec<OpenTrade>) -> StrategyReport {
        StrategyReport {
            settings: settings(),
            trades,
            open_trades,
            equity,
            open_profit: 0.0,
            chart: crate::model::ChartKind::default(),
        }
    }

    fn trade(
        entry_bar: usize,
        exit_bar: usize,
        entry_time: i64,
        is_long: bool,
        profit: f64,
    ) -> Trade {
        Trade {
            id: 0,
            entry_id: String::new(),
            entry_comment: String::new(),
            exit_comment: String::new(),
            exit_id: String::new(),
            is_long,
            quantity: 1.0,
            entry_bar,
            entry_time,
            entry_price: 100.0,
            exit_bar,
            exit_time: entry_time + (exit_bar - entry_bar) as i64 * HOUR_MS,
            exit_price: 100.0,
            commission: 0.0,
            profit,
            max_runup: 0.0,
            max_drawdown: 0.0,
        }
    }

    fn open_trade(entry_bar: usize, quantity: f64) -> OpenTrade {
        OpenTrade {
            entry_id: String::new(),
            entry_comment: String::new(),
            is_long: true,
            quantity,
            entry_bar,
            entry_time: 0,
            entry_price: 100.0,
            entry_commission: 0.0,
            highest_price: 100.0,
            lowest_price: 100.0,
        }
    }

    #[test]
    fn gaps_are_counted() {
        let mut series = flat_bars(START_MS, SPACING_MS, 50);
        // The next bar opens an hour (four steps) after the previous one: three bars are missing.
        let resume = series[49].open_time + 4 * SPACING_MS;
        series.extend(flat_bars(resume, SPACING_MS, 50));
        let report = report(vec![1000.0; 100], Vec::new(), Vec::new());
        let metrics = row_metrics(&report, &series, SPACING_MS, None);
        assert_eq!(metrics.bars, 100);
        assert_eq!(metrics.gaps, 1);
        assert!((metrics.gaps_fraction - 3.0 / 103.0).abs() < 1e-9);
    }

    #[test]
    fn months_use_utc_calendar() {
        // Daily bars over Jan-Mar 2024 (31 + 29 + 31 days): flat, +10 % in February, then a 30 %
        // loss in March.
        let series = flat_bars(JAN_1_2024, DAY_MS, 91);
        let equity: Vec<f64> = (0..91)
            .map(|index| match index {
                0..=30 => 1000.0,
                31..=59 => 1100.0,
                _ => 770.0,
            })
            .collect();
        let report = report(equity, Vec::new(), Vec::new());
        let metrics = row_metrics(&report, &series, DAY_MS, None);
        assert!((metrics.worst_month_return.unwrap() + 0.30).abs() < 1e-9);
        assert!((metrics.best_month_return.unwrap() - 0.10).abs() < 1e-9);
    }

    #[test]
    fn annualized_return_uses_real_duration() {
        // 4380 hourly bars cover exactly 182.5 days; doubling in half a year doubles twice a year.
        let series = flat_bars(JAN_1_2024, HOUR_MS, 4380);
        let mut equity = vec![1000.0; 4380];
        *equity.last_mut().unwrap() = 2000.0;
        let report = report(equity, Vec::new(), Vec::new());
        let metrics = row_metrics(&report, &series, HOUR_MS, None);
        assert!((metrics.annualized_return.unwrap() - 3.0).abs() < 1e-9);
    }

    #[test]
    fn split_divides_trades_by_entry_time() {
        let series = flat_bars(JAN_1_2024, HOUR_MS, 8);
        // Equity after each bar: +100 by bar 3, then +200 more (1000 -> 1100 -> 1320 at the end).
        let equity = vec![
            1000.0, 1000.0, 1050.0, 1100.0, 1100.0, 1210.0, 1210.0, 1320.0,
        ];
        let trades = vec![
            trade(0, 1, series[0].open_time, true, 50.0),
            trade(1, 3, series[1].open_time, true, 50.0),
            trade(4, 5, series[4].open_time, true, 110.0),
            trade(6, 7, series[6].open_time, false, 110.0),
        ];
        let report = report(equity, trades, Vec::new());
        let split_at = series[4].open_time;
        let metrics = row_metrics(&report, &series, HOUR_MS, Some(split_at));
        let sample = metrics.in_sample.expect("in sample");
        let out = metrics.out_of_sample.expect("out of sample");
        assert_eq!(sample.trades, 2);
        assert_eq!(out.trades, 2);
        assert_eq!(sample.net_profit, Some(100.0));
        assert_eq!(out.net_profit, Some(220.0));
        assert!((sample.return_fraction.unwrap() - 0.10).abs() < 1e-9);
        // The second part starts from the equity at the end of the first (1100).
        assert!((out.return_fraction.unwrap() - 0.20).abs() < 1e-9);
        assert_eq!(
            PeriodStats {
                trades: 0,
                ..sample.clone()
            }
            .trades,
            0
        );
        assert!(
            row_metrics(&report, &series, HOUR_MS, None)
                .in_sample
                .is_none()
        );
    }

    #[test]
    fn effective_leverage_reports_notional_over_equity() {
        // 30 units at 100 against 1000 of equity is a 300 % position.
        let series = flat_bars(JAN_1_2024, HOUR_MS, 10);
        let report = report(vec![1000.0; 10], Vec::new(), vec![open_trade(4, 30.0)]);
        let metrics = row_metrics(&report, &series, HOUR_MS, None);
        assert!((metrics.max_effective_leverage - 3.0).abs() < 1e-9);
        assert!((metrics.exposure - 0.6).abs() < 1e-9);
    }

    #[test]
    fn annualized_return_needs_thirty_days() {
        // 29 days of daily bars are too short to annualise; 30 are enough.
        for (days, expected) in [(29, false), (30, true)] {
            let series = flat_bars(JAN_1_2024, DAY_MS, days);
            let mut equity = vec![1000.0; days];
            *equity.last_mut().unwrap() = 1100.0;
            let report = report(equity, Vec::new(), Vec::new());
            let metrics = row_metrics(&report, &series, DAY_MS, None);
            assert_eq!(metrics.annualized_return.is_some(), expected, "{days} days");
        }
    }

    #[test]
    fn entry_leverage_is_the_position_over_equity_before_the_fill() {
        // 30 units at 100 against 1000 of equity is a 300 % position at its entry.
        let series = flat_bars(JAN_1_2024, HOUR_MS, 10);
        let single = report(vec![1000.0; 10], Vec::new(), vec![open_trade(4, 30.0)]);
        let metrics = row_metrics(&single, &series, HOUR_MS, None);
        assert!((metrics.max_entry_leverage - 3.0).abs() < 1e-9);

        // A second entry of 30 on top of the first doubles the position against the same equity.
        let pyramided = report_with_open(vec![open_trade(4, 30.0), open_trade(6, 30.0)]);
        let metrics = row_metrics(&pyramided, &series, HOUR_MS, None);
        assert!(
            (metrics.max_entry_leverage - 6.0).abs() < 1e-9,
            "{}",
            metrics.max_entry_leverage
        );

        // Equity before the fill counts the closed trades' profit: +1000 before an entry of 30.
        let mut won = trade(0, 2, 0, true, 1000.0);
        won.quantity = 1.0;
        let grown = report(vec![2000.0; 10], vec![won], vec![open_trade(4, 30.0)]);
        let metrics = row_metrics(&grown, &series, HOUR_MS, None);
        assert!((metrics.max_entry_leverage - 1.5).abs() < 1e-9);
    }

    fn report_with_open(open_trades: Vec<OpenTrade>) -> StrategyReport {
        report(vec![1000.0; 10], Vec::new(), open_trades)
    }

    #[test]
    fn trade_statistics_split_by_side() {
        let series = flat_bars(JAN_1_2024, HOUR_MS, 8);
        let trades = vec![
            trade(0, 1, 0, true, -5.0),
            trade(1, 2, 0, true, -5.0),
            trade(2, 3, 0, false, 20.0),
            trade(3, 4, 0, true, -1.0),
        ];
        let report = report(vec![1000.0; 8], trades, Vec::new());
        let metrics = row_metrics(&report, &series, HOUR_MS, None);
        assert_eq!((metrics.long_trades, metrics.short_trades), (3, 1));
        assert_eq!(metrics.long_net_profit, -11.0);
        assert_eq!(metrics.short_net_profit, 20.0);
        assert_eq!(metrics.max_consecutive_losses, 2);
    }

    #[test]
    fn no_trades_gives_nulls_not_nan() {
        let series = flat_bars(JAN_1_2024, HOUR_MS, 5);
        let report = report(vec![1000.0; 5], Vec::new(), Vec::new());
        let metrics = row_metrics(&report, &series, HOUR_MS, Some(series[2].open_time));
        assert_eq!(metrics.base.profit_factor, None);
        assert_eq!(metrics.base.closed_trades, 0);
        assert!(metrics.annualized_return.is_none_or(f64::is_finite));
        assert_eq!(metrics.exposure, 0.0);
        let json = serde_json::to_string(&metrics).expect("serializes");
        assert!(!json.contains("NaN") && !json.contains("inf"), "{json}");
        let value: serde_json::Value = serde_json::from_str(&json).expect("parses back");
        assert!(value["base"]["profit_factor"].is_null());
    }

    #[test]
    fn empty_run_does_not_panic() {
        let report = report(Vec::new(), Vec::new(), Vec::new());
        let metrics = row_metrics(&report, &[], HOUR_MS, Some(0));
        assert_eq!(metrics.bars, 0);
        assert_eq!(metrics.annualized_return, None);
        assert_eq!(metrics.gaps_fraction, 0.0);
    }

    #[test]
    fn base_metrics_match_the_report_figures() {
        let trades = vec![trade(0, 1, 0, true, 30.0), trade(1, 2, 0, true, -10.0)];
        let report = report(vec![1000.0, 1030.0, 1020.0], trades, Vec::new());
        let base = super::super::base_metrics(&report);
        assert_eq!(base.net_profit, Some(20.0));
        assert_eq!(base.closed_trades, 2);
        assert_eq!(base.winning_trades, 1);
        assert_eq!(base.losing_trades, 1);
        assert_eq!(base.profit_factor, Some(3.0));
        assert_eq!(base.final_equity, Some(1020.0));
    }

    /// 2023-11-01..=2025-02-28 in daily bars: 486 of them.
    const LONG_RUN_DAYS: usize = 486;

    fn long_run_start() -> i64 {
        days_from_civil(2023, 11, 1) * DAY_MS
    }

    /// Equity over the long run: 2023 closes at 900 after a peak of 1200, 2024 ends at 1350 after
    /// a peak of 1800, and 2025 ends at 1012.5 after a peak of 2025.
    fn long_run_equity() -> Vec<f64> {
        (0..LONG_RUN_DAYS)
            .map(|index| match index {
                0..=29 => 1000.0,
                30..=44 => 1200.0,
                45..=60 => 900.0,
                61..=200 => 900.0,
                201..=300 => 1800.0,
                301..=426 => 1350.0,
                427..=450 => 1350.0,
                451..=470 => 2025.0,
                _ => 1012.5,
            })
            .collect()
    }

    fn long_run() -> (Vec<Kline>, StrategyReport) {
        let series = flat_bars(long_run_start(), DAY_MS, LONG_RUN_DAYS);
        let at = |index: usize| series[index].open_time;
        let trades = vec![
            trade(5, 20, at(5), true, 100.0),
            trade(100, 110, at(100), true, 50.0),
            trade(250, 260, at(250), false, -20.0),
            trade(440, 445, at(440), true, 7.0),
        ];
        (series, report(long_run_equity(), trades, Vec::new()))
    }

    #[test]
    fn years_split_at_calendar_boundaries() {
        let (series, report) = long_run();
        let metrics = row_metrics(&report, &series, DAY_MS, None);
        let years: Vec<i32> = metrics.years.iter().map(|year| year.year).collect();
        assert_eq!(years, vec![2023, 2024, 2025]);
        let close = |left: Option<f64>, right: f64| (left.unwrap() - right).abs() < 1e-9;
        let (y23, y24, y25) = (&metrics.years[0], &metrics.years[1], &metrics.years[2]);
        assert!(close(y23.return_fraction, -0.10));
        assert!(close(y23.max_drawdown_fraction, 0.25));
        assert!(close(y23.net_profit, 100.0));
        assert_eq!(y23.trades, 1);
        assert!(close(y24.return_fraction, 0.5));
        assert!(close(y24.max_drawdown_fraction, 0.25));
        assert!(close(y24.net_profit, 30.0));
        assert_eq!(y24.trades, 2);
        assert!(close(y25.return_fraction, -0.25));
        assert!(close(y25.max_drawdown_fraction, 0.5));
        assert!(close(y25.net_profit, 7.0));
        assert_eq!(y25.trades, 1);
    }

    #[test]
    fn a_year_with_bars_but_no_starting_equity_is_kept() {
        let series = flat_bars(JAN_1_2024, DAY_MS, 10);
        let mut broke = report(vec![0.0; 10], Vec::new(), Vec::new());
        broke.settings.initial_capital = 0.0;
        let metrics = row_metrics(&broke, &series, DAY_MS, None);
        assert_eq!(metrics.years.len(), 1);
        assert_eq!(metrics.years[0].year, 2024);
        assert_eq!(metrics.years[0].return_fraction, None);
    }

    /// Equity after daily returns that alternate `up` and `down`, over `days` daily bars.
    fn alternating(days: usize, up: f64, down: f64) -> (Vec<Kline>, StrategyReport) {
        let mut equity = Vec::new();
        let mut value = 1000.0;
        for day in 0..days {
            value *= 1.0 + if day % 2 == 0 { up } else { down };
            equity.push(value);
        }
        (
            flat_bars(JAN_1_2024, DAY_MS, days),
            report(equity, Vec::new(), Vec::new()),
        )
    }

    #[test]
    fn sharpe_and_sortino_of_a_known_series() {
        // 40 daily returns, 20 of +2 % and 20 of -1 %: mean 0.005, sample deviation
        // 0.015 * sqrt(40 / 39), downside deviation sqrt(20 * 0.01^2 / 40).
        let (series, report) = alternating(40, 0.02, -0.01);
        let metrics = row_metrics(&report, &series, DAY_MS, None);
        let year = 365.0_f64.sqrt();
        let sharpe = 0.005 / (0.015 * (40.0_f64 / 39.0).sqrt()) * year;
        let sortino = 0.005 / (20.0_f64 * 0.01 * 0.01 / 40.0).sqrt() * year;
        assert!((metrics.sharpe.unwrap() - sharpe).abs() < 1e-9);
        assert!((metrics.sortino.unwrap() - sortino).abs() < 1e-9);
    }

    /// The Sharpe ratio of equity after alternating `up` and `down` returns, one per bar opened at
    /// `opens`, and that of one return (not annualised).
    fn sharpe_over(opens: &[i64], spacing: i64, up: f64, down: f64) -> (f64, f64) {
        let series: Vec<Kline> = opens
            .iter()
            .map(|open| bar_at(*open, spacing, 100.0))
            .collect();
        let mut value = 1000.0;
        let equity: Vec<f64> = (0..opens.len())
            .map(|index| {
                value *= 1.0 + if index % 2 == 0 { up } else { down };
                value
            })
            .collect();
        let metrics = row_metrics(
            &report(equity, Vec::new(), Vec::new()),
            &series,
            spacing,
            None,
        );
        let count = opens.len() as f64;
        let mean = (up + down) / 2.0;
        let deviation = ((up - mean).powi(2) * count / (count - 1.0)).sqrt();
        (metrics.sharpe.unwrap(), mean / deviation)
    }

    #[test]
    fn a_weekly_timeframe_is_annualised_by_its_weeks() {
        let opens: Vec<i64> = (0..60).map(|week| JAN_1_2024 + week * 7 * DAY_MS).collect();
        let (sharpe, per_return) = sharpe_over(&opens, 7 * DAY_MS, 0.02, -0.01);
        let weeks_a_year = 365.0_f64 / 7.0;
        assert!(
            (sharpe - per_return * weeks_a_year.sqrt()).abs() < 1e-9,
            "{sharpe}"
        );
    }

    #[test]
    fn a_market_closed_at_weekends_is_annualised_by_its_trading_days() {
        // 2024-01-01 is a Monday: 12 weeks of five daily bars, the last on a Friday.
        let opens: Vec<i64> = (0..84)
            .filter(|day| day % 7 < 5)
            .map(|day| JAN_1_2024 + day * DAY_MS)
            .collect();
        assert_eq!(opens.len(), 60);
        let (sharpe, per_return) = sharpe_over(&opens, DAY_MS, 0.02, -0.01);
        // 60 returns over the 82 days from the first Monday's open to the last Friday's end.
        let days_a_year = 60.0 / (82.0 / 365.0);
        assert!(
            (sharpe - per_return * f64::sqrt(days_a_year)).abs() < 1e-9,
            "{sharpe}"
        );
    }

    #[test]
    fn risk_ratios_are_none_on_short_or_flat_runs() {
        // 29 days: 29 daily returns, one short of enough.
        let (series, short) = alternating(29, 0.02, -0.01);
        let metrics = row_metrics(&short, &series, DAY_MS, None);
        assert_eq!(
            (metrics.sharpe, metrics.sortino, metrics.calmar),
            (None, None, None)
        );
        // Flat equity: no deviation at all.
        let series = flat_bars(JAN_1_2024, DAY_MS, 90);
        let flat = report(vec![1000.0; 90], Vec::new(), Vec::new());
        let metrics = row_metrics(&flat, &series, DAY_MS, None);
        assert_eq!(
            (metrics.sharpe, metrics.sortino, metrics.calmar),
            (None, None, None)
        );
        // Never a down day: Sharpe stands, Sortino has no downside deviation.
        let (series, rising) = alternating(60, 0.02, 0.01);
        let metrics = row_metrics(&rising, &series, DAY_MS, None);
        assert!(metrics.sharpe.is_some_and(f64::is_finite));
        assert_eq!(metrics.sortino, None);
        assert_eq!(metrics.calmar, None, "no drawdown");
    }

    #[test]
    fn calmar_is_annualized_over_drawdown() {
        // The shape of `months_use_utc_calendar`: peak 1100, trough 770, over 91 days.
        let series = flat_bars(JAN_1_2024, DAY_MS, 91);
        let equity: Vec<f64> = (0..91)
            .map(|index| match index {
                0..=30 => 1000.0,
                31..=59 => 1100.0,
                _ => 770.0,
            })
            .collect();
        let report = report(equity, Vec::new(), Vec::new());
        let metrics = row_metrics(&report, &series, DAY_MS, None);
        let annualized = 0.77_f64.powf(365.0 / 91.0) - 1.0;
        assert!((metrics.annualized_return.unwrap() - annualized).abs() < 1e-9);
        assert!((metrics.calmar.unwrap() - annualized / 0.3).abs() < 1e-9);
    }

    #[test]
    fn avg_trade_bars_is_the_mean_of_exit_minus_entry() {
        let series = flat_bars(JAN_1_2024, HOUR_MS, 30);
        let trades = vec![trade(0, 4, 0, true, 1.0), trade(10, 12, 0, true, 1.0)];
        let with = report(vec![1000.0; 30], trades, Vec::new());
        let metrics = row_metrics(&with, &series, HOUR_MS, None);
        assert!((metrics.avg_trade_bars.unwrap() - 3.0).abs() < 1e-12);
        let without = report(vec![1000.0; 30], Vec::new(), Vec::new());
        assert_eq!(
            row_metrics(&without, &series, HOUR_MS, None).avg_trade_bars,
            None
        );
    }

    #[test]
    fn month_returns_cover_every_calendar_month() {
        let (series, report) = long_run();
        let months = month_returns(&report, &series);
        assert_eq!(months.len(), 16);
        assert_eq!(months[0].month, "2023-11");
        assert_eq!(months[1].month, "2023-12");
        assert_eq!(months[2].month, "2024-01");
        assert_eq!(months[15].month, "2025-02");
        // November closes at 1000 on 1000; December at 900.
        assert!((months[0].return_fraction.unwrap()).abs() < 1e-12);
        assert!((months[1].return_fraction.unwrap() + 0.1).abs() < 1e-12);
    }
}

mod liquidation {
    use super::super::liquidations;
    use super::*;
    use degenview_pine::strategy::{OpenTrade, StrategyReport, StrategySettings, Trade};

    /// The tick the tests' fills slip by, where they slip.
    const MINTICK: f64 = 0.01;

    fn bar(index: usize, high: f64, low: f64) -> Kline {
        let open_time = START_MS + index as i64 * SPACING_MS;
        Kline {
            open_time,
            close_time: open_time + SPACING_MS,
            open: 100.0,
            high,
            low,
            close: 100.0,
            volume: 1.0,
        }
    }

    /// `lows[i]` is the low of bar `i`; highs stay at 100.
    fn lows(lows: &[f64]) -> Vec<Kline> {
        lows.iter()
            .enumerate()
            .map(|(index, &low)| bar(index, 100.0, low))
            .collect()
    }

    fn highs(highs: &[f64]) -> Vec<Kline> {
        highs
            .iter()
            .enumerate()
            .map(|(index, &high)| bar(index, high, 100.0))
            .collect()
    }

    fn report(trades: Vec<Trade>, open_trades: Vec<OpenTrade>) -> StrategyReport {
        StrategyReport {
            settings: StrategySettings {
                initial_capital: 1000.0,
                quantity_type: QuantityType::Fixed,
                quantity_value: 1.0,
                commission_type: CommissionType::Percent,
                commission_value: 0.0,
                slippage: 0,
                pyramiding: 5,
                currency: None,
                process_orders_on_close: false,
                calc_on_every_tick: false,
            },
            trades,
            open_trades,
            equity: Vec::new(),
            open_profit: 0.0,
            chart: crate::model::ChartKind::default(),
        }
    }

    /// An open trade of one unit from `entry_bar` to the end of the run.
    fn open(is_long: bool, entry_bar: usize, entry_price: f64) -> OpenTrade {
        OpenTrade {
            entry_id: String::new(),
            entry_comment: String::new(),
            is_long,
            quantity: 1.0,
            entry_bar,
            entry_time: START_MS + entry_bar as i64 * SPACING_MS,
            entry_price,
            entry_commission: 0.0,
            highest_price: entry_price,
            lowest_price: entry_price,
        }
    }

    fn closed(is_long: bool, entry_bar: usize, exit_bar: usize, entry_price: f64) -> Trade {
        Trade {
            id: 0,
            entry_id: String::new(),
            entry_comment: String::new(),
            exit_comment: String::new(),
            exit_id: String::new(),
            is_long,
            quantity: 1.0,
            entry_bar,
            entry_time: START_MS + entry_bar as i64 * SPACING_MS,
            entry_price,
            exit_bar,
            exit_time: START_MS + exit_bar as i64 * SPACING_MS,
            exit_price: entry_price,
            commission: 0.0,
            profit: 0.0,
            max_runup: 0.0,
            max_drawdown: 0.0,
        }
    }

    #[test]
    fn long_is_liquidated_when_low_crosses() {
        let report = report(Vec::new(), vec![open(true, 0, 100.0)]);
        let hit = liquidations(&report, &lows(&[100.0, 90.4]), 10.0, 0.005, MINTICK);
        assert_eq!(hit.count, 1);
        assert_eq!(hit.first_time, Some(START_MS + SPACING_MS));
        let safe = liquidations(&report, &lows(&[100.0, 90.6]), 10.0, 0.005, MINTICK);
        assert_eq!(safe.count, 0);
        assert_eq!(safe.first_time, None);
    }

    #[test]
    fn short_uses_bar_high() {
        let report = report(Vec::new(), vec![open(false, 0, 100.0)]);
        let hit = liquidations(&report, &highs(&[100.0, 109.6]), 10.0, 0.005, MINTICK);
        assert_eq!(hit.count, 1);
        // A low far below entry does not matter for a short.
        let safe = liquidations(&report, &highs(&[100.0, 109.3]), 10.0, 0.005, MINTICK);
        assert_eq!(safe.count, 0);
        let low_only = liquidations(&report, &lows(&[100.0, 50.0]), 10.0, 0.005, MINTICK);
        assert_eq!(low_only.count, 0);
    }

    #[test]
    fn pyramided_entries_share_one_position() {
        // Average entry 105, margin 42: at a low of 84 the loss is 42 against a margin of
        // 42 - 0.84, so the pair is liquidated; the first entry alone (margin 20) is not.
        let trades = vec![open(true, 1, 100.0), open(true, 2, 110.0)];
        let pair = report(Vec::new(), trades);
        let series = lows(&[100.0, 100.0, 100.0, 84.0, 84.0]);
        let hit = liquidations(&pair, &series, 5.0, 0.005, MINTICK);
        assert_eq!(hit.count, 1);
        assert_eq!(hit.first_time, Some(START_MS + 3 * SPACING_MS));
        let alone = report(Vec::new(), vec![open(true, 1, 100.0)]);
        assert_eq!(liquidations(&alone, &series, 5.0, 0.005, MINTICK).count, 0);
    }

    #[test]
    fn one_episode_per_position() {
        let report = report(Vec::new(), vec![open(true, 0, 100.0)]);
        let series = lows(&[100.0, 80.0, 80.0, 80.0, 80.0, 80.0]);
        assert_eq!(
            liquidations(&report, &series, 10.0, 0.005, MINTICK).count,
            1
        );
    }

    #[test]
    fn a_new_position_is_a_new_episode() {
        // Long over bars 0..=3, the next long from bar 4 (a new episode), then a short from bar 5
        // while that long exits there: three episodes in all.
        let trades = vec![
            closed(true, 0, 3, 100.0),
            closed(true, 4, 5, 100.0),
            closed(false, 5, 6, 100.0),
        ];
        let series: Vec<Kline> = [(100.0, 80.0); 5]
            .into_iter()
            .chain([(120.0, 100.0), (100.0, 100.0)])
            .enumerate()
            .map(|(index, (high, low))| bar(index, high, low))
            .collect();
        let hit = liquidations(&report(trades, Vec::new()), &series, 10.0, 0.005, MINTICK);
        assert_eq!(hit.count, 3);
    }

    #[test]
    fn episodes_split_by_flat_gaps_and_flips() {
        // Long over bars 0..=3, flat on 4, long over 5..=6, then a short over 7..=8.
        let trades = vec![
            closed(true, 0, 3, 100.0),
            closed(true, 5, 6, 100.0),
            closed(false, 7, 8, 100.0),
        ];
        let series: Vec<Kline> = (0..9)
            .map(|index| match index {
                7 | 8 => bar(index, 120.0, 100.0),
                _ => bar(index, 100.0, 80.0),
            })
            .collect();
        let hit = liquidations(&report(trades, Vec::new()), &series, 10.0, 0.005, MINTICK);
        assert_eq!(hit.count, 3);
    }

    #[test]
    fn a_reversal_bar_checks_both_sides() {
        // The exiting long was held down to 89 before it exited on the reversal bar.
        let mut exiting = closed(true, 0, 3, 100.0);
        exiting.max_drawdown = 11.0;
        let trades = vec![exiting, closed(false, 3, 5, 100.0)];
        let quiet = |index| bar(index, 101.0, 99.0);
        let with_bar3 = |high, low| -> Vec<Kline> {
            (0..6)
                .map(|index| {
                    if index == 3 {
                        bar(3, high, low)
                    } else {
                        quiet(index)
                    }
                })
                .collect()
        };
        // The exiting long sees the low of the reversal bar.
        let long_hit = liquidations(
            &report(trades.clone(), Vec::new()),
            &with_bar3(101.0, 89.0),
            10.0,
            0.005,
            MINTICK,
        );
        assert_eq!(long_hit.count, 1);
        assert_eq!(long_hit.first_time, Some(START_MS + 3 * SPACING_MS));
        // The entering short sees its entry bar's high.
        let short_hit = liquidations(
            &report(trades, Vec::new()),
            &with_bar3(111.0, 99.0),
            10.0,
            0.005,
            MINTICK,
        );
        assert_eq!(short_hit.count, 1);
        assert_eq!(short_hit.first_time, Some(START_MS + 3 * SPACING_MS));
    }

    /// A long of one unit from bar 0 at 100 that exits on bar 2, having been held down to
    /// `worst` (what the broker recorded while the trade was open).
    fn exiting_on_bar_2(worst: f64) -> StrategyReport {
        let mut trade = closed(true, 0, 2, 100.0);
        trade.exit_price = worst;
        trade.max_drawdown = 100.0 - worst;
        report(vec![trade], Vec::new())
    }

    #[test]
    fn a_stop_that_fills_before_the_level_is_no_liquidation() {
        // At 5x the level is about 80.4; the stop filled at 92 and the bar then fell to 75.
        let series = lows(&[100.0, 100.0, 75.0]);
        assert_eq!(
            liquidations(&exiting_on_bar_2(92.0), &series, 5.0, 0.005, MINTICK).count,
            0
        );
    }

    #[test]
    fn a_level_reached_before_the_exit_is_a_liquidation() {
        let series = lows(&[100.0, 100.0, 75.0]);
        let hit = liquidations(&exiting_on_bar_2(78.0), &series, 5.0, 0.005, MINTICK);
        assert_eq!(hit.count, 1);
        assert_eq!(hit.first_time, Some(START_MS + 2 * SPACING_MS));
    }

    #[test]
    fn a_trade_opened_and_stopped_on_one_bar_is_held_only_to_its_stop() {
        let mut trade = closed(true, 1, 1, 100.0);
        trade.exit_price = 92.0;
        trade.max_drawdown = 8.0;
        let series = lows(&[100.0, 75.0, 100.0]);
        let run = report(vec![trade], Vec::new());
        assert_eq!(liquidations(&run, &series, 5.0, 0.005, MINTICK).count, 0);
    }

    #[test]
    fn a_trade_still_held_sees_the_whole_exit_bar_of_another() {
        // Two longs of one unit at 100: one stops out at 92 on bar 2, the other stays open. The
        // one still held takes the whole fall to 75 (loss 25 against a margin of 20 less 0.375).
        let mut stopped = closed(true, 0, 2, 100.0);
        stopped.exit_price = 92.0;
        stopped.max_drawdown = 8.0;
        let run = report(vec![stopped], vec![open(true, 0, 100.0)]);
        let series = lows(&[100.0, 100.0, 75.0]);
        let hit = liquidations(&run, &series, 5.0, 0.005, MINTICK);
        assert_eq!(hit.count, 1);
        assert_eq!(hit.first_time, Some(START_MS + 2 * SPACING_MS));
    }

    #[test]
    fn a_strategy_stop_closes_the_position_before_a_crash_liquidates_it() {
        // Long at the open of bar 1 (100) with a stop at 92; bar 1 falls to 75. At 5x the level is
        // about 80.4, which the stop never lets the position reach.
        let source = "//@version=6\n\
strategy(\"stop\", overlay=true, initial_capital=1000, default_qty_type=strategy.percent_of_equity, default_qty_value=100)\n\
if bar_index == 0\n    strategy.entry(\"L\", strategy.long)\n    strategy.exit(\"X\", \"L\", stop=92)\n";
        let program = super::super::run::compile_strategy(source).expect("compiles");
        let series: Vec<Kline> = [
            (100.0, 100.0, 100.0, 100.0),
            (100.0, 100.0, 75.0, 80.0),
            (80.0, 80.0, 80.0, 80.0),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (open, high, low, close))| {
            let open_time = START_MS + index as i64 * SPACING_MS;
            Kline {
                open_time,
                close_time: open_time + SPACING_MS,
                open,
                high,
                low,
                close,
                volume: 1.0,
            }
        })
        .collect();
        let run = super::super::run::run_one(
            &program,
            HashMap::new(),
            SymbolInfo::of_market(DataSource::Binance, "BTCUSDT.P", SessionMode::default()),
            Timeframe::MINUTE_15,
            &series,
            &SettingOverrides::default(),
            None,
            Arc::new(AtomicBool::new(false)),
        )
        .expect("runs");
        let mintick = run.mintick;
        let run = run.report;
        assert_eq!(run.trades.len(), 1, "{:?}", run.trades);
        assert_eq!(run.trades[0].exit_price, 92.0);
        assert_eq!(liquidations(&run, &series, 5.0, 0.005, mintick).count, 0);
    }

    #[test]
    fn a_position_handed_on_at_the_open_leaves_nothing_behind_when_it_exits() {
        // Strategy 065 on BTCUSDT.P 15m (2023-10-19/20): a short closes at a day's open as the next
        // short opens on that bar, and the next one closes a day later with nothing after it. The
        // quantities left the side's running total 2.8e-17 above the last trade's, which read as a
        // position still held after the exit and "liquidated" with no margin.
        let mut first = closed(false, 0, 2, 28361.5);
        first.quantity = 0.2369211030147993;
        first.exit_price = 28316.0;
        first.max_drawdown = 174.9662345764293;
        let mut second = closed(false, 2, 4, 28316.0);
        second.quantity = 0.2430501406732801;
        second.exit_price = 28698.8;
        second.max_drawdown = 150.0591568516835;
        let series = highs(&[28340.0, 28340.0, 28340.0, 28700.0, 28706.1, 28700.0]);
        let run = report(vec![first, second], Vec::new());
        assert_eq!(liquidations(&run, &series, 5.0, 0.005, MINTICK).count, 0);
    }

    #[test]
    fn a_fill_after_the_open_is_checked_from_the_next_bar() {
        // A long filled at the close (95) of a bar that opened at 100 and fell to 50 on the way:
        // at 10x its level is about 85.9, but the fall came before the position existed.
        let bar_at = |index: usize, open: f64, low: f64, close: f64| {
            let open_time = START_MS + index as i64 * SPACING_MS;
            Kline {
                open_time,
                close_time: open_time + SPACING_MS,
                open,
                high: open.max(close),
                low,
                close,
                volume: 1.0,
            }
        };
        let series = vec![bar_at(0, 100.0, 50.0, 95.0), bar_at(1, 95.0, 94.0, 95.0)];
        let at_close = report(Vec::new(), vec![open(true, 0, 95.0)]);
        assert_eq!(
            liquidations(&at_close, &series, 10.0, 0.005, MINTICK).count,
            0
        );
        // The same fill closed on a later bar: still not that bar's fall.
        let mut closed_later = closed(true, 0, 1, 95.0);
        closed_later.exit_price = 95.0;
        let closed_later = report(vec![closed_later], Vec::new());
        assert_eq!(
            liquidations(&closed_later, &series, 10.0, 0.005, MINTICK).count,
            0
        );

        // From the next bar on it is checked: a fall to 80 there liquidates it.
        let falling = vec![bar_at(0, 100.0, 50.0, 95.0), bar_at(1, 95.0, 80.0, 95.0)];
        let hit = liquidations(&at_close, &falling, 10.0, 0.005, MINTICK);
        assert_eq!(hit.count, 1);
        assert_eq!(hit.first_time, Some(START_MS + SPACING_MS));

        // Filled at the open, it held the whole bar and its fall.
        let at_open = report(Vec::new(), vec![open(true, 0, 100.0)]);
        let hit = liquidations(&at_open, &series, 10.0, 0.005, MINTICK);
        assert_eq!(hit.count, 1);
        assert_eq!(hit.first_time, Some(START_MS));
    }

    #[test]
    fn a_fill_slipped_off_the_open_still_filled_at_the_open() {
        // A market long at the open of 100 slipped 5 ticks to 100.05; the bar then fell to 50.
        let series = lows(&[50.0, 100.0]);
        let mut slipped = report(Vec::new(), vec![open(true, 0, 100.05)]);
        slipped.settings.slippage = 5;
        let hit = liquidations(&slipped, &series, 10.0, 0.005, MINTICK);
        assert_eq!(hit.count, 1);
        assert_eq!(hit.first_time, Some(START_MS));
        // Further from the open than the slippage reaches: it filled later in the bar.
        let mut later = report(Vec::new(), vec![open(true, 0, 100.07)]);
        later.settings.slippage = 5;
        assert_eq!(liquidations(&later, &series, 10.0, 0.005, MINTICK).count, 0);
    }

    #[test]
    fn with_orders_on_close_an_entry_filled_at_the_close_even_where_it_equals_the_open() {
        // The bar opened and closed at 100 and fell to 50 between: the entry came at its close.
        let series = lows(&[50.0, 100.0]);
        let mut on_close = report(Vec::new(), vec![open(true, 0, 100.0)]);
        on_close.settings.process_orders_on_close = true;
        assert_eq!(
            liquidations(&on_close, &series, 10.0, 0.005, MINTICK).count,
            0
        );
        // The same fill without it was at the open, and held the fall.
        let at_open = report(Vec::new(), vec![open(true, 0, 100.0)]);
        assert_eq!(
            liquidations(&at_open, &series, 10.0, 0.005, MINTICK).count,
            1
        );
    }

    #[test]
    fn a_slipped_market_entry_is_liquidated_by_a_crash_in_its_entry_bar() {
        // Long at the open of bar 1 (100), slipped 5 ticks; bar 1 falls to 50. At 5x the level is
        // about 80.4, so the position is liquidated on its entry bar.
        let source = "//@version=6\n\
strategy(\"slip\", overlay=true, initial_capital=1000, default_qty_type=strategy.percent_of_equity, default_qty_value=100, slippage=5)\n\
if bar_index == 0\n    strategy.entry(\"L\", strategy.long)\n";
        let program = super::super::run::compile_strategy(source).expect("compiles");
        let series: Vec<Kline> = [
            (100.0, 100.0, 100.0, 100.0),
            (100.0, 100.0, 50.0, 90.0),
            (90.0, 90.0, 90.0, 90.0),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (open, high, low, close))| {
            let open_time = START_MS + index as i64 * SPACING_MS;
            Kline {
                open_time,
                close_time: open_time + SPACING_MS,
                open,
                high,
                low,
                close,
                volume: 1.0,
            }
        })
        .collect();
        let run = super::super::run::run_one(
            &program,
            HashMap::new(),
            SymbolInfo::of_market(DataSource::Binance, "BTCUSDT.P", SessionMode::default()),
            Timeframe::MINUTE_15,
            &series,
            &SettingOverrides::default(),
            None,
            Arc::new(AtomicBool::new(false)),
        )
        .expect("runs");
        let entry = &run.report.open_trades[0];
        assert_eq!(entry.entry_bar, 1);
        assert!(entry.entry_price > 100.0, "{}", entry.entry_price);
        let hit = liquidations(&run.report, &series, 5.0, 0.005, run.mintick);
        assert_eq!(hit.count, 1);
        assert_eq!(hit.first_time, Some(START_MS + SPACING_MS));
    }

    #[test]
    fn no_leverage_or_no_bars_means_no_liquidations() {
        let held = report(Vec::new(), vec![open(true, 0, 100.0)]);
        let series = lows(&[100.0, 1.0]);
        assert_eq!(liquidations(&held, &series, 0.0, 0.005, MINTICK).count, 0);
        assert_eq!(liquidations(&held, &[], 10.0, 0.005, MINTICK).count, 0);
    }
}

mod job {
    use super::super::job::{
        FundingFetch, JobSpec, JobState, JobStatus, MAX_TEXT_CHARS, RangeFetch, RowOutcome,
        RowResult, SecurityFactory, TradeBudget, cut_text, run_job, run_job_within,
        trades_around_the_clock,
    };
    use super::*;
    use crate::mcp::types::BacktestInvalidReason;
    use degenview_market::error::{ErrorKind, ProviderError};
    use degenview_market_core::FundingRate;
    use degenview_pine::runtime::support::{SecurityDataProvider, SecurityKey};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const HOUR_MS: i64 = 3_600_000;

    fn spec(source: &str, markets: &[&str], param_sets: usize, count: usize) -> JobSpec {
        JobSpec {
            program: compile_strategy(source).expect("compiles"),
            script_id: None,
            script_name: "test".into(),
            source_hash: "hash".into(),
            markets: markets
                .iter()
                .map(|name| (DataSource::Binance, name.to_string()))
                .collect(),
            timeframe: Timeframe::MINUTE_15,
            from_ms: START_MS,
            to_ms: START_MS + count as i64 * SPACING_MS,
            param_sets: vec![HashMap::new(); param_sets],
            param_json: vec![Default::default(); param_sets],
            overrides: SettingOverrides::default(),
            leverage: None,
            maintenance_margin_rate: 0.005,
            split_at: None,
            own_data_allowed: false,
            refresh_history: false,
            funding: false,
            keep_detail: true,
            stop_drawdown_fraction: None,
            robustness: Default::default(),
            magnifier: None,
            workers: 2,
            warnings: Vec::new(),
        }
    }

    fn new_state() -> Arc<Mutex<JobState>> {
        Arc::new(Mutex::new(JobState {
            status: JobStatus::Queued,
            done: 0,
            total: 0,
            rows: Vec::new(),
            warnings: Vec::new(),
            reads_own_data: false,
            funded_markets: Vec::new(),
            rerun: None,
        }))
    }

    fn no_security() -> SecurityFactory {
        Arc::new(|_| None)
    }

    fn fetching(
        make: impl Fn(&str) -> Result<Vec<Kline>, ProviderError> + Send + Sync + 'static,
    ) -> (RangeFetch, Arc<Mutex<Vec<String>>>) {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&calls);
        let fetch: RangeFetch = Arc::new(move |_, symbol, _, _, _, _| {
            seen.lock().unwrap().push(symbol.to_string());
            make(symbol)
        });
        (fetch, calls)
    }

    fn run(
        spec: JobSpec,
        fetch: RangeFetch,
        security: SecurityFactory,
        cancel: Arc<AtomicBool>,
    ) -> Arc<Mutex<JobState>> {
        let funding: FundingFetch = Arc::new(|_, _, _, _| Ok(Vec::new()));
        let state = new_state();
        run_job(spec, fetch, funding, security, Arc::clone(&state), cancel);
        state
    }

    /// The funding fetches a job made: symbol, start and end.
    type FundingCalls = Arc<Mutex<Vec<(String, i64, i64)>>>;

    /// Runs `spec` with funding asked for, serving `rates` per call and counting the calls.
    fn run_funded(
        mut spec: JobSpec,
        funding: bool,
        rates: impl Fn(&str) -> Result<Vec<FundingRate>, ProviderError> + Send + Sync + 'static,
    ) -> (Arc<Mutex<JobState>>, FundingCalls) {
        spec.funding = funding;
        let calls = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&calls);
        let fetch: FundingFetch = Arc::new(move |_, symbol, start, end| {
            seen.lock().unwrap().push((symbol.to_string(), start, end));
            rates(symbol)
        });
        let (bars_fetch, _) = fetching(|_| Ok(bars(300)));
        let state = new_state();
        run_job(
            spec,
            bars_fetch,
            fetch,
            no_security(),
            Arc::clone(&state),
            Arc::default(),
        );
        (state, calls)
    }

    fn outcome(state: &JobState, index: usize) -> &RowOutcome {
        state.rows[index].outcome.as_ref().expect("row is ok")
    }

    #[test]
    fn fetches_each_market_once() {
        let (fetch, calls) = fetching(|_| Ok(bars(300)));
        let state = run(
            spec(CROSS, &["BTCUSDT", "ETHUSDT"], 3, 300),
            fetch,
            no_security(),
            Arc::default(),
        );
        let state = state.lock().unwrap();
        assert_eq!(calls.lock().unwrap().len(), 2);
        assert_eq!(state.rows.len(), 6);
        assert_eq!((state.done, state.total), (6, 6));
        assert_eq!(state.status, JobStatus::Done);
        assert!(state.rows.iter().all(|row| row.outcome.is_ok()));
    }

    #[test]
    fn a_job_loads_funding_once_per_perpetual_market() {
        let (state, calls) = run_funded(
            spec(CROSS, &["BTCUSDT.P", "ETHUSDT.P", "SOLUSDT"], 3, 300),
            true,
            |_| Ok(Vec::new()),
        );
        let mut calls = calls.lock().unwrap().clone();
        calls.sort();
        let first = START_MS;
        let end = START_MS + 300 * SPACING_MS;
        assert_eq!(
            calls,
            vec![
                ("BTCUSDT.P".to_string(), first, end),
                ("ETHUSDT.P".to_string(), first, end)
            ]
        );
        assert_eq!(state.lock().unwrap().rows.len(), 9);
    }

    #[test]
    fn a_funding_failure_warns_and_names_the_symbol() {
        let (state, calls) = run_funded(
            spec(CROSS, &["BTCUSDT.P", "ETHUSDT.P"], 1, 300),
            true,
            |symbol| {
                if symbol == "ETHUSDT.P" {
                    Err(ProviderError::new(
                        DataSource::Binance,
                        ErrorKind::Refused(None),
                    ))
                } else {
                    Ok(Vec::new())
                }
            },
        );
        assert_eq!(calls.lock().unwrap().len(), 2);
        let state = state.lock().unwrap();
        assert_eq!(state.status, JobStatus::Done);
        assert!(state.rows.iter().all(|row| row.outcome.is_ok()));
        let warnings: Vec<_> = state
            .warnings
            .iter()
            .filter(|warning| warning.contains("funding rates not loaded"))
            .collect();
        assert_eq!(warnings.len(), 1, "{:?}", state.warnings);
        assert!(warnings[0].starts_with("ETHUSDT.P: funding rates not loaded: "));
    }

    #[test]
    fn funding_false_loads_nothing() {
        let (_, calls) = run_funded(spec(CROSS, &["BTCUSDT.P"], 2, 300), false, |_| {
            Ok(Vec::new())
        });
        assert!(calls.lock().unwrap().is_empty());
    }

    #[test]
    fn a_job_asks_the_provider_for_up_to_300000_bars() {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&asked);
        let fetch: RangeFetch = Arc::new(move |_, _, _, _, _, max| {
            seen.lock().unwrap().push(max);
            Ok(bars(300))
        });
        run(
            spec(CROSS, &["BTCUSDT"], 1, 300),
            fetch,
            no_security(),
            Arc::default(),
        );
        assert_eq!(*asked.lock().unwrap(), vec![300_000]);
    }

    #[test]
    fn reaching_the_bar_cap_warns() {
        let (fetch, _) = fetching(|_| {
            let mut all = bars(300_000);
            // Packed a minute apart so every bar is long closed.
            for (index, bar) in all.iter_mut().enumerate() {
                bar.open_time = START_MS + index as i64 * 60_000;
                bar.close_time = bar.open_time + 60_000;
            }
            Ok(all)
        });
        let state = run(
            spec(CROSS, &["BTCUSDT"], 1, 300),
            fetch,
            no_security(),
            Arc::default(),
        );
        let state = state.lock().unwrap();
        assert!(
            state
                .warnings
                .iter()
                .any(|warning| warning.contains("300000")),
            "{:?}",
            state.warnings
        );
    }

    #[test]
    fn a_failing_market_fails_only_its_rows() {
        let (fetch, _) = fetching(|symbol| {
            if symbol == "NOPE" {
                Err(ProviderError::new(
                    DataSource::Binance,
                    ErrorKind::Refused(None),
                ))
            } else {
                Ok(bars(300))
            }
        });
        let state = run(
            spec(CROSS, &["BTCUSDT", "NOPE"], 2, 300),
            fetch,
            no_security(),
            Arc::default(),
        );
        let state = state.lock().unwrap();
        assert_eq!(state.status, JobStatus::Done);
        assert_eq!((state.done, state.total), (4, 4));
        for row in &state.rows {
            assert_eq!(
                row.outcome.is_err(),
                row.market == 1,
                "market {}",
                row.market
            );
        }
    }

    #[test]
    fn a_job_with_no_market_loaded_fails() {
        let (fetch, _) = fetching(|_| Ok(Vec::new()));
        let state = run(
            spec(CROSS, &["BTCUSDT"], 1, 300),
            fetch,
            no_security(),
            Arc::default(),
        );
        let state = state.lock().unwrap();
        assert_eq!(state.status, JobStatus::Failed);
        assert_eq!(state.rows.len(), 1);
        assert!(state.rows[0].outcome.is_err());
    }

    /// Hourly bars on the hour grid over the whole span of the 15-minute chart.
    struct Hourly;

    impl SecurityDataProvider for Hourly {
        fn candles(&self, _key: &SecurityKey) -> Option<Vec<Kline>> {
            let first = START_MS - START_MS % HOUR_MS - 2 * HOUR_MS;
            Some(
                (0..120)
                    .map(|index| {
                        let open_time = first + index * HOUR_MS;
                        Kline {
                            open_time,
                            close_time: open_time + HOUR_MS,
                            open: 50.0,
                            high: 51.0,
                            low: 49.0,
                            close: 50.0,
                            volume: 1.0,
                        }
                    })
                    .collect(),
            )
        }
    }

    #[test]
    fn security_series_cover_the_whole_period() {
        let source = "//@version=6\n\
strategy(\"sec\", overlay=true, initial_capital=1000)\n\
s = request.security(syminfo.tickerid, \"60\", close)\n\
if not na(s) and bar_index % 40 == 0\n    strategy.entry(\"L\", strategy.long)\n\
if bar_index % 40 == 20\n    strategy.close(\"L\")\n";
        let (fetch, _) = fetching(|_| Ok(bars(400)));
        let security: SecurityFactory = Arc::new(|_| Some(Box::new(Hourly)));
        let state = run(
            spec(source, &["BTCUSDT"], 1, 400),
            fetch,
            security,
            Arc::default(),
        );
        let state = state.lock().unwrap();
        let report = outcome(&state, 0).report.as_ref().expect("report kept");
        assert!(
            report.trades.iter().any(|trade| trade.entry_bar >= 350),
            "no trade near the last bar: {:?}",
            report
                .trades
                .iter()
                .map(|t| t.entry_bar)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn cancel_keeps_finished_rows() {
        let (fetch, _) = fetching(|_| Ok(bars(300)));
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        let calls = AtomicUsize::new(0);
        // The first row to start asks for its security provider: cancel then.
        let security: SecurityFactory = Arc::new(move |_| {
            if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                flag.store(true, Ordering::SeqCst);
            }
            None
        });
        let state = run(
            spec(CROSS, &["BTCUSDT", "ETHUSDT"], 4, 300),
            fetch,
            security,
            cancel,
        );
        let state = state.lock().unwrap();
        assert_eq!(state.status, JobStatus::Cancelled);
        assert!(!state.rows.is_empty());
        assert!(
            state.done < state.total,
            "{} of {}",
            state.done,
            state.total
        );
        assert_eq!(state.rows.len(), state.done);
    }

    #[test]
    fn a_job_cancelled_before_it_starts_runs_nothing() {
        let (fetch, _) = fetching(|_| Ok(bars(300)));
        let state = run(
            spec(CROSS, &["BTCUSDT"], 2, 300),
            fetch,
            no_security(),
            Arc::new(AtomicBool::new(true)),
        );
        let state = state.lock().unwrap();
        assert_eq!(state.status, JobStatus::Cancelled);
        assert!(state.rows.is_empty());
    }

    #[test]
    fn a_panicking_row_is_that_rows_error() {
        let (fetch, _) = fetching(|_| Ok(bars(300)));
        let security: SecurityFactory = Arc::new(|_| panic!("boom"));
        let state = run(
            spec(CROSS, &["BTCUSDT"], 2, 300),
            fetch,
            security,
            Arc::default(),
        );
        let state = state.lock().unwrap();
        assert_eq!(state.status, JobStatus::Done);
        assert_eq!(state.rows.len(), 2);
        for row in &state.rows {
            let message = row.outcome.as_ref().err().expect("failed");
            assert!(message.contains("boom"), "{message}");
        }
    }

    #[test]
    fn invalid_rows_are_marked() {
        let (fetch, _) = fetching(|_| Ok(bars(400)));
        let mut leveraged = spec(CROSS, &["BTCUSDT"], 1, 400);
        leveraged.leverage = Some(125.0);
        let state = run(leveraged, fetch, no_security(), Arc::default());
        {
            let state = state.lock().unwrap();
            let row = outcome(&state, 0);
            assert!(!row.valid);
            assert!(
                row.invalid_reasons
                    .contains(&BacktestInvalidReason::Liquidation)
            );
            assert!(row.liquidations.is_some_and(|found| found.count > 0));
        }

        // Without leverage the same run is valid, and has no liquidation figures.
        let (fetch, _) = fetching(|_| Ok(bars(400)));
        let state = run(
            spec(CROSS, &["BTCUSDT"], 1, 400),
            fetch,
            no_security(),
            Arc::default(),
        );
        let state = state.lock().unwrap();
        let row = outcome(&state, 0);
        assert!(row.valid, "{:?}", row.invalid_reasons);
        assert!(row.liquidations.is_none());

        // Every fifth bar missing.
        let (fetch, _) = fetching(|_| {
            Ok(bars(400)
                .into_iter()
                .enumerate()
                .filter(|(index, _)| index % 5 != 4)
                .map(|(_, bar)| bar)
                .collect())
        });
        let state = run(
            spec(CROSS, &["BTCUSDT"], 1, 400),
            fetch,
            no_security(),
            Arc::default(),
        );
        let state = state.lock().unwrap();
        let row = outcome(&state, 0);
        assert!(!row.valid);
        assert!(
            row.invalid_reasons
                .contains(&BacktestInvalidReason::HistoryGaps)
        );
        assert!(row.metrics.gaps_fraction > 0.01);
    }

    #[test]
    fn gaps_make_only_a_market_that_trades_around_the_clock_invalid() {
        assert!(trades_around_the_clock(DataSource::Binance, "BTCUSDT"));
        assert!(trades_around_the_clock(DataSource::Bybit, "BTCUSDT.P"));
        assert!(!trades_around_the_clock(DataSource::Yahoo, "AAPL"));
        assert!(!trades_around_the_clock(DataSource::Oanda, "EUR_USD"));
        assert!(!trades_around_the_clock(DataSource::Yahoo, "ES=F"));
        // Yahoo lists no crypto: a crypto ticker typed there anyway is charted on a stock's
        // session, as everywhere in the app, so its closed hours make no row invalid either.
        assert!(!trades_around_the_clock(DataSource::Yahoo, "BTC-USD"));

        // The same history, every fifth bar missing, on a stock: its closed hours are no fault of
        // the data, so the row stays valid with the gaps counted.
        let gappy = || {
            fetching(|_| {
                Ok(bars(400)
                    .into_iter()
                    .enumerate()
                    .filter(|(index, _)| index % 5 != 4)
                    .map(|(_, bar)| bar)
                    .collect())
            })
            .0
        };
        let mut stock = spec(CROSS, &["AAPL"], 1, 400);
        stock.markets = vec![(DataSource::Yahoo, "AAPL".into())];
        let state = run(stock, gappy(), no_security(), Arc::default());
        let state = state.lock().unwrap();
        let row = outcome(&state, 0);
        assert!(row.metrics.gaps_fraction > 0.01);
        assert!(row.valid, "{:?}", row.invalid_reasons);

        let state = run(
            spec(CROSS, &["BTCUSDT"], 1, 400),
            gappy(),
            no_security(),
            Arc::default(),
        );
        let state = state.lock().unwrap();
        assert_eq!(
            outcome(&state, 0).invalid_reasons,
            [BacktestInvalidReason::HistoryGaps]
        );
    }

    fn leveraged(percent: f64, leverage: Option<f64>) -> JobSpec {
        let mut spec = spec(CROSS, &["BTCUSDT"], 1, 400);
        spec.overrides.quantity = Some((QuantityType::PercentOfEquity, percent));
        spec.overrides.commission_percent = Some(0.04);
        spec.leverage = leverage;
        spec
    }

    #[test]
    fn a_position_within_the_leverage_is_valid() {
        let (fetch, _) = fetching(|_| Ok(bars(400)));
        let state = run(
            leveraged(300.0, Some(3.0)),
            fetch,
            no_security(),
            Arc::default(),
        );
        let state = state.lock().unwrap();
        let row = outcome(&state, 0);
        assert!(row.valid, "{:?}", row.invalid_reasons);
        assert!(
            (row.metrics.max_entry_leverage - 3.0).abs() < 0.03,
            "{}",
            row.metrics.max_entry_leverage
        );
    }

    #[test]
    fn a_position_past_the_leverage_is_invalid() {
        let (fetch, _) = fetching(|_| Ok(bars(400)));
        let state = run(
            leveraged(1000.0, Some(1.0)),
            fetch,
            no_security(),
            Arc::default(),
        );
        let state = state.lock().unwrap();
        let row = outcome(&state, 0);
        assert!(!row.valid);
        assert!(
            row.invalid_reasons
                .contains(&BacktestInvalidReason::PositionAboveLeverage),
            "{:?}",
            row.invalid_reasons
        );
        assert!(row.warnings.is_empty(), "{:?}", row.warnings);
    }

    #[test]
    fn an_account_wiped_out_is_invalid_without_a_leverage() {
        // Thirty times the equity, bought near the top of the wave and held through its trough.
        let source = "//@version=6\n\
strategy(\"hold\", overlay=true, initial_capital=1000, commission_value=0)\n\
if bar_index == 10\n    strategy.entry(\"L\", strategy.long)\n";
        let mut spec = spec(source, &["BTCUSDT"], 1, 400);
        spec.overrides.quantity = Some((QuantityType::PercentOfEquity, 3000.0));
        let (fetch, _) = fetching(|_| Ok(bars(400)));
        let state = run(spec, fetch, no_security(), Arc::default());
        let state = state.lock().unwrap();
        let row = outcome(&state, 0);
        let report = row.report.as_ref().expect("report kept");
        assert!(report.equity.iter().any(|equity| *equity <= 0.0));
        assert!(!row.valid);
        assert!(
            row.invalid_reasons
                .contains(&BacktestInvalidReason::AccountWipedOut),
            "{:?}",
            row.invalid_reasons
        );
    }

    #[test]
    fn the_stored_equity_is_thinned() {
        let (fetch, _) = fetching(|_| Ok(bars(400)));
        let state = run(
            spec(CROSS, &["BTCUSDT"], 1, 400),
            fetch,
            no_security(),
            Arc::default(),
        );
        let state = state.lock().unwrap();
        let row = outcome(&state, 0);
        let report = row.report.as_ref().expect("report kept");
        assert_eq!(
            report.equity.len(),
            crate::host::pine::backtest::MAX_EQUITY_POINTS
        );
        assert_eq!(row.equity_points_total, 400);
    }

    #[test]
    fn a_last_bar_still_open_is_dropped() {
        let now = crate::clock::now_ms();
        // The last bar opened five minutes ago: a 15-minute bar that has not closed.
        let last_open = now - 5 * 60_000;
        let (fetch, _) = fetching(move |_| {
            Ok((0..100)
                .map(|index| {
                    let open_time = last_open - (99 - index) * SPACING_MS;
                    Kline {
                        open_time,
                        close_time: open_time + SPACING_MS,
                        open: 100.0,
                        high: 101.0,
                        low: 99.0,
                        close: 100.0,
                        volume: 1.0,
                    }
                })
                .collect())
        });
        let state = run(
            spec(CROSS, &["BTCUSDT"], 1, 100),
            fetch,
            no_security(),
            Arc::default(),
        );
        let state = state.lock().unwrap();
        let row = outcome(&state, 0);
        assert_eq!(row.metrics.bars, 99);
        assert_eq!(row.metrics.last_bar_time, last_open - SPACING_MS);
    }

    /// Bars of the length the key asks for, around the test bars' span.
    struct AnyLength;

    impl SecurityDataProvider for AnyLength {
        fn candles(&self, key: &SecurityKey) -> Option<Vec<Kline>> {
            let step = (key.interval * 1000.0) as i64;
            let first = START_MS - START_MS % step - 2 * step;
            let count = (400 * SPACING_MS / step + 4) as usize;
            Some(
                (0..count as i64)
                    .map(|index| {
                        let open_time = first + index * step;
                        Kline {
                            open_time,
                            close_time: open_time + step,
                            open: 50.0,
                            high: 51.0,
                            low: 49.0,
                            close: 50.0,
                            volume: 1.0,
                        }
                    })
                    .collect(),
            )
        }
    }

    /// A strategy reading `series` distinct hourly-multiple series.
    fn reading(series: usize) -> String {
        let mut source = String::from(
            "//@version=6\nstrategy(\"many\", overlay=true, initial_capital=1000)\ntotal = 0.0\n",
        );
        for n in 1..=series {
            source.push_str(&format!(
                "s{n} = request.security(syminfo.tickerid, \"{}\", close)\ntotal += nz(s{n})\n",
                60 * n
            ));
        }
        source.push_str(
            "if bar_index % 40 == 0 and total > 0\n    strategy.entry(\"L\", strategy.long)\n",
        );
        source
    }

    #[test]
    fn at_most_eight_security_series_per_market() {
        let factory: SecurityFactory = Arc::new(|_| Some(Box::new(AnyLength)));
        let (fetch, _) = fetching(|_| Ok(bars(400)));
        let state = run(
            spec(&reading(8), &["BTCUSDT"], 1, 400),
            fetch,
            factory.clone(),
            Arc::default(),
        );
        assert!(state.lock().unwrap().rows[0].outcome.is_ok());

        let (fetch, _) = fetching(|_| Ok(bars(400)));
        let state = run(
            spec(&reading(9), &["BTCUSDT"], 1, 400),
            fetch,
            factory,
            Arc::default(),
        );
        let state = state.lock().unwrap();
        let error = state.rows[0].outcome.as_ref().err().expect("fails");
        assert_eq!(error, "uses more than 8 request.security series");
    }

    #[test]
    fn the_series_cap_counts_per_market() {
        // Two series on each of eight markets: sixteen in the job, two per market.
        let factory: SecurityFactory = Arc::new(|_| Some(Box::new(AnyLength)));
        let markets = ["A", "B", "C", "D", "E", "F", "G", "H"];
        let (fetch, _) = fetching(|_| Ok(bars(300)));
        let state = run(
            spec(&reading(2), &markets, 2, 300),
            fetch,
            factory,
            Arc::default(),
        );
        let state = state.lock().unwrap();
        assert_eq!(state.rows.len(), 16);
        for row in &state.rows {
            assert!(row.outcome.is_ok(), "{:?}", row.outcome.as_ref().err());
        }
    }

    #[test]
    fn the_series_cap_counts_per_input_set_not_over_a_markets_sets() {
        // Five series at the set's own timeframe: fifteen over three sets, five in each run.
        let mut source = String::from(
            "//@version=6\nstrategy(\"htf\", overlay=true, initial_capital=1000)\n\
             htf = input.timeframe(\"60\", \"Timeframe\")\ntotal = 0.0\n",
        );
        for n in 1..=5 {
            source.push_str(&format!(
                "s{n} = request.security(\"BINANCE:COIN{n}USDT\", htf, close)\ntotal += nz(s{n})\n"
            ));
        }
        source.push_str("if bar_index % 40 == 0\n    strategy.entry(\"L\", strategy.long)\n");
        let factory: SecurityFactory = Arc::new(|_| Some(Box::new(AnyLength)));
        let (fetch, _) = fetching(|_| Ok(bars(300)));
        let mut spec = spec(&source, &["BTCUSDT"], 3, 300);
        spec.param_sets = ["60", "120", "240"]
            .iter()
            .map(|htf| {
                HashMap::from([(
                    "htf".to_string(),
                    degenview_pine::compiler::program::InputValue::String(htf.to_string()),
                )])
            })
            .collect();
        let state = run(spec, fetch, factory, Arc::default());
        let state = state.lock().unwrap();
        assert_eq!(state.rows.len(), 3);
        for row in &state.rows {
            assert!(row.outcome.is_ok(), "{:?}", row.outcome.as_ref().err());
        }
    }

    #[test]
    fn a_set_past_the_cap_fails_alone() {
        // The default set reads two series, the other nine: only the other fails.
        let mut source = String::from(
            "//@version=6\nstrategy(\"wide\", overlay=true, initial_capital=1000)\n\
             wide = input.bool(false, \"Wide\")\ntotal = 0.0\n",
        );
        for n in 1..=9 {
            source.push_str(&format!(
                "s{n} = request.security(wide or {n} <= 2 ? \"BINANCE:COIN{n}USDT\" : syminfo.tickerid, \"60\", close)\ntotal += nz(s{n})\n"
            ));
        }
        source.push_str("if bar_index % 40 == 0\n    strategy.entry(\"L\", strategy.long)\n");
        let factory: SecurityFactory = Arc::new(|_| Some(Box::new(AnyLength)));
        let (fetch, _) = fetching(|_| Ok(bars(300)));
        let mut spec = spec(&source, &["BTCUSDT"], 2, 300);
        spec.param_sets = vec![
            HashMap::new(),
            HashMap::from([(
                "wide".to_string(),
                degenview_pine::compiler::program::InputValue::Bool(true),
            )]),
        ];
        let state = run(spec, fetch, factory, Arc::default());
        let state = state.lock().unwrap();
        assert_eq!(state.rows.len(), 2);
        for row in &state.rows {
            if row.param_set == 1 {
                assert_eq!(
                    row.outcome.as_ref().err().map(String::as_str),
                    Some("uses more than 8 request.security series")
                );
            } else {
                assert!(row.outcome.is_ok(), "{:?}", row.outcome.as_ref().err());
            }
        }
    }

    /// Nine distinct series on the market whose ticker holds `BAD`, one on every other.
    fn nine_on_bad() -> String {
        let mut source = String::from(
            "//@version=6\nstrategy(\"bad\", overlay=true, initial_capital=1000)\ntotal = 0.0\n",
        );
        for n in 1..=9 {
            source.push_str(&format!(
                "s{n} = request.security(str.contains(syminfo.tickerid, \"BAD\") ? \"BINANCE:COIN{n}USDT\" : syminfo.tickerid, \"60\", close)\ntotal += nz(s{n})\n"
            ));
        }
        source.push_str("if bar_index % 40 == 0\n    strategy.entry(\"L\", strategy.long)\n");
        source
    }

    #[test]
    fn nine_series_on_one_market_fail_only_its_rows() {
        let factory: SecurityFactory = Arc::new(|_| Some(Box::new(AnyLength)));
        let (fetch, _) = fetching(|_| Ok(bars(300)));
        let state = run(
            spec(&nine_on_bad(), &["GOODUSDT", "BADUSDT", "FINEUSDT"], 3, 300),
            fetch,
            factory,
            Arc::default(),
        );
        let state = state.lock().unwrap();
        assert_eq!(state.rows.len(), 9);
        for row in &state.rows {
            if row.market == 1 {
                assert_eq!(
                    row.outcome.as_ref().err().map(String::as_str),
                    Some("uses more than 8 request.security series")
                );
            } else {
                assert!(row.outcome.is_ok(), "{:?}", row.outcome.as_ref().err());
            }
        }
    }

    /// Marks its row's hold as own data when a `CUSTOM:` series is asked for.
    struct OwnWhenCustom(crate::host::pine::SeriesHold);

    impl SecurityDataProvider for OwnWhenCustom {
        fn candles(&self, key: &SecurityKey) -> Option<Vec<Kline>> {
            if key.symbol.starts_with("CUSTOM:") {
                self.0.note_own_data();
            }
            AnyLength.candles(key)
        }
    }

    #[test]
    fn own_data_fails_only_the_rows_that_read_it() {
        let source = "//@version=6\n\
strategy(\"mine\", overlay=true, initial_capital=1000)\n\
s = request.security(str.contains(syminfo.tickerid, \"MINE\") ? \"CUSTOM:MINE\" : syminfo.tickerid, \"60\", close)\n\
if bar_index % 40 == 0 and not na(s)\n    strategy.entry(\"L\", strategy.long)\n";
        let factory: SecurityFactory = Arc::new(|hold| Some(Box::new(OwnWhenCustom(hold.clone()))));
        let (fetch, _) = fetching(|_| Ok(bars(300)));
        let state = run(
            spec(source, &["BTCUSDT", "MINEUSDT", "ETHUSDT"], 2, 300),
            fetch,
            factory,
            Arc::default(),
        );
        let state = state.lock().unwrap();
        // The rows that read it keep only the reason, so nothing of own data is in the job.
        assert!(!state.reads_own_data);
        assert_eq!(state.rows.len(), 6);
        for row in &state.rows {
            if row.market == 1 {
                assert_eq!(
                    row.outcome.as_ref().err().map(String::as_str),
                    Some("reads your own data, which needs data_sources.read")
                );
            } else {
                assert!(row.outcome.is_ok(), "{:?}", row.outcome.as_ref().err());
            }
        }
    }

    /// A provider whose every series is the user's own data.
    fn own_data_security() -> SecurityFactory {
        Arc::new(|hold| {
            hold.note_own_data();
            Some(Box::new(AnyLength))
        })
    }

    fn reading_own_data(allowed: bool) -> Arc<Mutex<JobState>> {
        let source = reading(1);
        let mut spec = spec(&source, &["BTCUSDT", "ETHUSDT"], 2, 400);
        spec.own_data_allowed = allowed;
        let (fetch, _) = fetching(|_| Ok(bars(400)));
        run(spec, fetch, own_data_security(), Arc::default())
    }

    #[test]
    fn own_data_without_the_grant_fails_every_row() {
        let state = reading_own_data(false);
        let state = state.lock().unwrap();
        // Every row keeps only the reason: the job shows nothing of own data, so its starter, who
        // may not read own data, can still read why its rows failed.
        assert!(!state.reads_own_data);
        assert_eq!(state.rows.len(), 4);
        for row in &state.rows {
            assert_eq!(
                row.outcome.as_ref().err().map(String::as_str),
                Some("reads your own data, which needs data_sources.read")
            );
        }
    }

    #[test]
    fn own_data_with_the_grant_keeps_the_rows() {
        let state = reading_own_data(true);
        let state = state.lock().unwrap();
        assert!(state.reads_own_data);
        assert!(state.rows.iter().all(|row| row.outcome.is_ok()));
    }

    #[test]
    fn a_job_without_own_data_is_not_marked() {
        let (fetch, _) = fetching(|_| Ok(bars(300)));
        let state = run(
            spec(CROSS, &["BTCUSDT"], 1, 300),
            fetch,
            no_security(),
            Arc::default(),
        );
        assert!(!state.lock().unwrap().reads_own_data);
    }

    #[test]
    fn report_detail_is_capped() {
        const COUNT: usize = 42_000;
        let source = "//@version=6\n\
strategy(\"churn\", overlay=true, initial_capital=1000, commission_value=0)\n\
if bar_index % 2 == 0\n    strategy.entry(\"L\", strategy.long)\n\
else\n    strategy.close(\"L\")\n";
        let (fetch, _) = fetching(|_| Ok(bars(COUNT)));
        let state = run(
            spec(source, &["BTCUSDT"], 1, COUNT),
            fetch,
            no_security(),
            Arc::default(),
        );
        let state = state.lock().unwrap();
        let row = outcome(&state, 0);
        assert!(
            row.metrics.base.closed_trades > 20_000,
            "{}",
            row.metrics.base.closed_trades
        );
        assert!(row.report.is_none());
        assert!(row.valid);
        assert_eq!(row.warnings.len(), 1, "{:?}", row.warnings);
        assert!(
            row.warnings[0].contains("too many trades"),
            "{:?}",
            row.warnings
        );
        assert!(row.invalid_reasons.is_empty(), "{:?}", row.invalid_reasons);
    }

    #[test]
    fn a_job_keeps_reports_only_within_its_trade_budget() {
        let one_row = run(
            spec(CROSS, &["BTCUSDT"], 1, 400),
            fetching(|_| Ok(bars(400))).0,
            no_security(),
            Arc::default(),
        );
        let trades = outcome(&one_row.lock().unwrap(), 0)
            .metrics
            .base
            .closed_trades;
        assert!(trades > 0);

        // Three rows of the same run, with room for the trades of two.
        let state = new_state();
        run_job_within(
            spec(CROSS, &["BTCUSDT"], 3, 400),
            fetching(|_| Ok(bars(400))).0,
            Arc::new(|_, _, _, _| Ok(Vec::new())),
            no_security(),
            Arc::clone(&state),
            Arc::default(),
            &TradeBudget::new(2 * trades),
        );
        let state = state.lock().unwrap();
        let rows: Vec<&RowOutcome> = (0..3).map(|index| outcome(&state, index)).collect();
        assert_eq!(rows.iter().filter(|row| row.report.is_some()).count(), 2);
        let past = rows
            .iter()
            .find(|row| row.report.is_none())
            .expect("one row over the budget");
        // It keeps its metrics, valid, and says so as a row past the row cap does.
        assert!(past.valid, "{:?}", past.invalid_reasons);
        assert_eq!(past.metrics.base.closed_trades, trades);
        assert_eq!(past.warnings.len(), 1, "{:?}", past.warnings);
        assert!(
            past.warnings[0].contains("too many trades"),
            "{:?}",
            past.warnings
        );
    }

    #[test]
    fn a_kept_report_cuts_long_ids_and_comments() {
        let mut text = "é".repeat(MAX_TEXT_CHARS + 50);
        cut_text(&mut text);
        assert_eq!(text.chars().count(), MAX_TEXT_CHARS);
        let mut short = "fine".to_string();
        cut_text(&mut short);
        assert_eq!(short, "fine");

        let long = "é".repeat(MAX_TEXT_CHARS + 50);
        let source = format!(
            "//@version=6\n\
strategy(\"talk\", overlay=true, initial_capital=1000, commission_value=0)\n\
id = \"{long}\"\n\
if bar_index % 20 == 0\n    strategy.entry(id, strategy.long, comment=id)\n\
if bar_index % 20 == 10\n    strategy.close(id, comment=id)\n"
        );
        let state = run(
            spec(&source, &["BTCUSDT"], 1, 400),
            fetching(|_| Ok(bars(400))).0,
            no_security(),
            Arc::default(),
        );
        let state = state.lock().unwrap();
        let report = outcome(&state, 0).report.as_ref().expect("report kept");
        assert!(!report.trades.is_empty());
        for trade in &report.trades {
            for text in [&trade.entry_id, &trade.entry_comment, &trade.exit_comment] {
                assert_eq!(text.chars().count(), MAX_TEXT_CHARS);
            }
            // A close's exit id is the broker's own words around the entry's id.
            assert!(trade.exit_id.chars().count() <= MAX_TEXT_CHARS);
        }
        for trade in &report.open_trades {
            assert_eq!(trade.entry_id.chars().count(), MAX_TEXT_CHARS);
            assert_eq!(trade.entry_comment.chars().count(), MAX_TEXT_CHARS);
        }
    }

    /// An EMA crossover whose lengths are inputs, for the speed measurement.
    const EMA_CROSS: &str = "//@version=6\n\
strategy(\"ema\", overlay=true, initial_capital=100000, commission_value=0.04)\n\
fast = input.int(9, \"fast\")\n\
slow = input.int(21, \"slow\")\n\
f = ta.ema(close, fast)\n\
s = ta.ema(close, slow)\n\
if ta.crossover(f, s)\n    strategy.entry(\"L\", strategy.long)\n\
if ta.crossunder(f, s)\n    strategy.entry(\"S\", strategy.short)\n";

    /// A random walk of `count` 15-minute bars from `START_MS`, the same for the same `seed`.
    fn random_walk(mut seed: u64, count: usize) -> Vec<Kline> {
        let mut price: f64 = 100.0;
        (0..count)
            .map(|index| {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                let step = ((seed >> 33) as f64 / (1u64 << 31) as f64 - 0.5) * 0.8;
                let wick = ((seed >> 20) & 0xff) as f64 / 255.0 * 0.3;
                let open = price;
                let close = (open + step).max(1.0);
                price = close;
                Kline {
                    open_time: START_MS + index as i64 * SPACING_MS,
                    close_time: START_MS + (index as i64 + 1) * SPACING_MS,
                    open,
                    high: open.max(close) + wick,
                    low: open.min(close) - wick,
                    close,
                    volume: 100.0,
                }
            })
            .collect()
    }

    /// Four markets of random walks, each its own, behind a fetch.
    fn random_markets(count: usize) -> RangeFetch {
        Arc::new(move |_, symbol, _, _, _, _| {
            let seed = symbol.bytes().fold(7u64, |seed, byte| {
                seed.wrapping_mul(31).wrapping_add(u64::from(byte))
            });
            Ok(random_walk(seed, count))
        })
    }

    /// `sets` EMA lengths: (5, 20), (6, 23), (7, 26)…
    fn ema_sets(sets: usize) -> Vec<HashMap<String, InputValue>> {
        (0..sets as i64)
            .map(|n| {
                HashMap::from([
                    ("fast".to_string(), InputValue::Int(5 + n)),
                    ("slow".to_string(), InputValue::Int(20 + 3 * n)),
                ])
            })
            .collect()
    }

    /// What a row came out as, for comparing runs: its place, figures, verdict and trades.
    fn fingerprint(state: &JobState) -> Vec<String> {
        let mut rows: Vec<&RowResult> = state.rows.iter().collect();
        rows.sort_by_key(|row| (row.market, row.param_set));
        rows.iter()
            .map(|row| match &row.outcome {
                Ok(outcome) => format!(
                    "{}/{}: {:?} {} {:?} {:?} {:?}",
                    row.market,
                    row.param_set,
                    outcome.metrics,
                    outcome.valid,
                    outcome.invalid_reasons,
                    outcome.warnings,
                    outcome.report.as_ref().map(|report| &report.trades)
                ),
                Err(reason) => format!("{}/{}: {reason}", row.market, row.param_set),
            })
            .collect()
    }

    #[test]
    fn results_do_not_depend_on_the_worker_count() {
        let run_with = |workers: usize| {
            let mut job = spec(EMA_CROSS, &["AAAUSDT", "BBBUSDT"], 4, 1_500);
            job.param_sets = ema_sets(4);
            job.workers = workers;
            let state = run(job, random_markets(1_500), no_security(), Arc::default());
            let state = state.lock().unwrap();
            assert_eq!(state.status, JobStatus::Done);
            assert_eq!(state.rows.len(), 8);
            // Every row trades, so the comparison covers fills, not only empty reports.
            assert!(state.rows.iter().all(|row| {
                row.outcome.as_ref().is_ok_and(|outcome| {
                    outcome
                        .report
                        .as_ref()
                        .is_some_and(|report| !report.trades.is_empty())
                })
            }));
            fingerprint(&state)
        };
        assert_eq!(run_with(1), run_with(8));
    }

    #[test]
    fn the_rows_that_keep_a_report_do_not_depend_on_the_worker_count() {
        let kept_with = |workers: usize, budget: usize| {
            let mut job = spec(EMA_CROSS, &["AAAUSDT", "BBBUSDT"], 4, 1_500);
            job.param_sets = ema_sets(4);
            job.workers = workers;
            let state = new_state();
            run_job_within(
                job,
                random_markets(1_500),
                Arc::new(|_, _, _, _| Ok(Vec::new())),
                no_security(),
                Arc::clone(&state),
                Arc::default(),
                &TradeBudget::new(budget),
            );
            let state = state.lock().unwrap();
            let mut rows: Vec<(usize, usize, usize, bool)> = state
                .rows
                .iter()
                .map(|row| {
                    let outcome = row.outcome.as_ref().expect("row ran");
                    (
                        row.market,
                        row.param_set,
                        outcome.metrics.base.closed_trades,
                        outcome.report.is_some(),
                    )
                })
                .collect();
            rows.sort_unstable();
            rows
        };
        let all = kept_with(1, usize::MAX);
        let total: usize = all.iter().map(|row| row.2).sum();
        // Room for about half the trades: some rows keep their report and some do not.
        let budget = total / 2;
        let one = kept_with(1, budget);
        assert!(
            one.iter().any(|row| row.3) && one.iter().any(|row| !row.3),
            "{one:?}"
        );
        // The budget goes to the rows in (market, parameter set) order.
        let mut left = budget;
        for row in &one {
            let fits = row.2 <= left;
            assert_eq!(row.3, fits, "{one:?}");
            if fits {
                left -= row.2;
            }
        }
        for _ in 0..3 {
            assert_eq!(kept_with(8, budget), one);
        }
    }

    /// Counts the rows running at once: alive from the row's start until its provider is dropped.
    struct Running(Arc<(AtomicUsize, AtomicUsize)>);

    impl Running {
        fn start(counts: &Arc<(AtomicUsize, AtomicUsize)>) -> Self {
            let now = counts.0.fetch_add(1, Ordering::SeqCst) + 1;
            counts.1.fetch_max(now, Ordering::SeqCst);
            Running(Arc::clone(counts))
        }
    }

    impl Drop for Running {
        fn drop(&mut self) {
            self.0.0.fetch_sub(1, Ordering::SeqCst);
        }
    }

    impl SecurityDataProvider for Running {
        fn candles(&self, _key: &SecurityKey) -> Option<Vec<Kline>> {
            None
        }
    }

    /// The most rows that ran at once in a job of 8 rows on `workers` threads.
    fn most_rows_at_once(workers: usize) -> usize {
        let counts = Arc::new((AtomicUsize::new(0), AtomicUsize::new(0)));
        let factory_counts = Arc::clone(&counts);
        let security: SecurityFactory = Arc::new(move |_| {
            let running = Running::start(&factory_counts);
            // Long enough that rows on free threads overlap.
            std::thread::sleep(std::time::Duration::from_millis(150));
            Some(Box::new(running))
        });
        let mut job = spec(CROSS, &["BTCUSDT", "ETHUSDT"], 4, 300);
        job.workers = workers;
        let (fetch, _) = fetching(|_| Ok(bars(300)));
        let state = run(job, fetch, security, Arc::default());
        assert_eq!(state.lock().unwrap().rows.len(), 8);
        counts.1.load(Ordering::SeqCst)
    }

    #[test]
    fn no_more_rows_run_at_once_than_workers() {
        let three = most_rows_at_once(3);
        assert!((1..=3).contains(&three), "{three}");
        let eight = most_rows_at_once(8);
        assert!(eight > 2, "{eight}");
    }

    #[test]
    fn default_workers_leave_two_threads_and_use_at_least_one() {
        let threads = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
        let workers = super::super::job::default_workers();
        assert!((1..=super::super::job::MAX_WORKERS).contains(&workers));
        assert_eq!(workers, threads.saturating_sub(2).clamp(1, 32));
    }

    const FOUR_PERPS: &[&str] = &["AAAUSDT.P", "BBBUSDT.P", "CCCUSDT.P", "DDDUSDT.P"];

    /// Where `symbol` stands in [`FOUR_PERPS`].
    fn perp_index(symbol: &str) -> usize {
        FOUR_PERPS.iter().position(|perp| *perp == symbol).unwrap()
    }

    fn refused() -> ProviderError {
        ProviderError::new(DataSource::Binance, ErrorKind::Refused(None))
    }

    #[test]
    fn markets_load_in_parallel_and_keep_their_order() {
        // When the last load (candles or funding) finished.
        let loaded_by = Arc::new(Mutex::new(None::<std::time::Instant>));
        let candles_by = Arc::clone(&loaded_by);
        // Later markets load faster, so they finish first; each has bars of its own count.
        let fetch: RangeFetch = Arc::new(move |_, symbol, _, _, _, _| {
            let index = perp_index(symbol);
            std::thread::sleep(std::time::Duration::from_millis(260 - 40 * index as u64));
            candles_by
                .lock()
                .unwrap()
                .replace(std::time::Instant::now());
            Ok(bars(300 + 10 * index))
        });
        // Funding of the second and fourth fails; the fourth fails first.
        let funding_by = Arc::clone(&loaded_by);
        let funding: FundingFetch = Arc::new(move |_, symbol, _, _| {
            let index = perp_index(symbol);
            std::thread::sleep(std::time::Duration::from_millis(40 - 10 * index as u64));
            let mut by = funding_by.lock().unwrap();
            let now = std::time::Instant::now();
            *by = Some(by.map_or(now, |by| by.max(now)));
            if index % 2 == 1 {
                Err(refused())
            } else {
                Ok(Vec::new())
            }
        });
        let mut job = spec(CROSS, FOUR_PERPS, 2, 400);
        job.funding = true;
        let state = new_state();
        let began = std::time::Instant::now();
        run_job(
            job,
            fetch,
            funding,
            no_security(),
            Arc::clone(&state),
            Arc::default(),
        );
        // One after another the loads take 800 ms and more; at once, the slowest market's 290.
        let loading = loaded_by.lock().unwrap().expect("loaded") - began;
        assert!(
            loading < std::time::Duration::from_millis(500),
            "{loading:?}"
        );
        let state = state.lock().unwrap();
        assert_eq!(state.status, JobStatus::Done);
        assert_eq!(state.funded_markets, vec![true, false, true, false]);
        let named: Vec<&str> = state
            .warnings
            .iter()
            .map(|warning| warning.split(':').next().unwrap())
            .collect();
        assert_eq!(
            named,
            vec!["BBBUSDT.P", "DDDUSDT.P"],
            "{:?}",
            state.warnings
        );
        assert!(
            state
                .warnings
                .iter()
                .all(|warning| warning.contains("funding rates not loaded")),
            "{:?}",
            state.warnings
        );
        assert_eq!(state.rows.len(), 8);
        for row in &state.rows {
            let outcome = row.outcome.as_ref().expect("row is ok");
            assert_eq!(
                outcome.metrics.bars,
                300 + 10 * row.market,
                "row {}",
                row.market
            );
        }
    }

    #[test]
    fn a_failed_market_does_not_stop_the_others() {
        let (fetch, _) = fetching(|symbol| {
            if symbol == "BBBUSDT.P" {
                Err(refused())
            } else {
                Ok(bars(300))
            }
        });
        let state = run(
            spec(CROSS, FOUR_PERPS, 2, 300),
            fetch,
            no_security(),
            Arc::default(),
        );
        let state = state.lock().unwrap();
        assert_eq!(state.status, JobStatus::Done);
        assert_eq!(state.rows.len(), 8);
        assert_eq!(state.done, 8);
        for row in &state.rows {
            match (&row.outcome, row.market) {
                (Err(reason), 1) => assert!(reason.starts_with("candles not loaded"), "{reason}"),
                (Ok(_), market) => assert_ne!(market, 1),
                (Err(reason), market) => panic!("market {market} failed: {reason}"),
            }
        }
        assert!(state.warnings.is_empty(), "{:?}", state.warnings);
    }

    #[test]
    fn cancel_during_loading_stops_quickly() {
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&calls);
        let fetch: RangeFetch = Arc::new(move |_, _, _, _, _, _| {
            seen.fetch_add(1, Ordering::SeqCst);
            flag.store(true, Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(200));
            Ok(bars(300))
        });
        let markets = [
            "AUSDT", "BUSDT", "CUSDT", "DUSDT", "EUSDT", "FUSDT", "GUSDT", "HUSDT",
        ];
        let began = std::time::Instant::now();
        let state = run(spec(CROSS, &markets, 2, 300), fetch, no_security(), cancel);
        let elapsed = began.elapsed();
        // The loads under way finish; no further market is asked for and no row runs.
        assert!(
            elapsed < std::time::Duration::from_millis(350),
            "{elapsed:?}"
        );
        assert!(calls.load(Ordering::SeqCst) <= 4);
        let state = state.lock().unwrap();
        assert_eq!(state.status, JobStatus::Cancelled);
        assert!(state.rows.is_empty());
    }
}
