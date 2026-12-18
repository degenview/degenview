//! Checks against curve-fitting, computed from a finished row (no extra Pine runs): the run cut
//! into consecutive time windows, a Monte Carlo resampling of its trades, and how many of a
//! parameter set's neighbours in the table are profitable too.
//!
//! The Monte Carlo is deterministic: it draws from a splitmix64 generator seeded from what the job
//! is (script, markets, timeframe, period, inputs: see [`job_seed`]) and the row number (see
//! [`row_seed`]), so the same job gives the same figures every time it is run. Its cost is bounded:
//! at most [`MAX_MC_STEPS`] trade draws per row, fewer resamples past it, and a cancelled job stops
//! it.

use super::metrics::{PeriodStats, period};
use degenview_market_core::Kline;
use degenview_pine::strategy::StrategyReport;
use schemars::JsonSchema;
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};

/// The equity at or below this share of the initial capital counts as ruin in the Monte Carlo.
const RUIN_LEVEL: f64 = 0.5;
/// Neighbours looked at in [`neighbour_shares`].
const MAX_NEIGHBOURS: usize = 4;
/// The most trades one row's Monte Carlo draws, over all its resamples: a row of many trades gets
/// fewer resamples (`mc_resamples` says how many).
pub const MAX_MC_STEPS: usize = 20_000_000;

/// What the job was asked to measure beyond the plain row; part of the job's spec.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RobustnessOptions {
    /// Walk-forward windows (2 to 24), when asked for.
    pub windows: Option<u32>,
    /// Monte Carlo resamples (100 to 10000), when asked for.
    pub monte_carlo: Option<u32>,
    /// The job's seed for the Monte Carlo; the row number is mixed in per row.
    pub seed: u64,
}

/// The robustness figures of a row. Everything is absent unless asked for (the neighbour share
/// is always present, and null unless the job finished with at least three parameter sets).
#[derive(Debug, Clone, Default, PartialEq, Serialize, JsonSchema)]
pub struct RobustnessMetrics {
    /// Walk-forward windows: the run cut into the requested number of equal consecutive time
    /// windows (from the first bar's open to the end of the last bar), each measured as the
    /// in-sample / out-of-sample parts are: trades by entry time, equity return and drawdown
    /// over the window's bars. Empty unless `windows` was given.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<PeriodStats>,
    /// Windows whose equity return is above zero. Absent unless `windows` was given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profitable_windows: Option<usize>,
    /// The worst equity return among the windows that have one. Absent unless `windows` was
    /// given; null when no window has a return.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worst_window_return: Option<f64>,
    /// Monte Carlo (given `monte_carlo`): median of the largest fall from a peak, as a fraction
    /// of the peak, over the resampled trade orders. Absent when it was not asked for or the row
    /// has no closed trade.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mc_max_drawdown_p50: Option<f64>,
    /// Monte Carlo: the 95th percentile of the largest fall from a peak (the bad end), as a
    /// fraction of the peak.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mc_max_drawdown_p95: Option<f64>,
    /// Monte Carlo: the 5th percentile (the bad end) of the total return of the resampled paths
    /// (0.1 is +10 %).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mc_return_p5: Option<f64>,
    /// Monte Carlo: the median total return of the resampled paths.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mc_return_p50: Option<f64>,
    /// Monte Carlo: the share of resampled paths whose equity ever fell to half the initial
    /// capital or below.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mc_ruin_probability: Option<f64>,
    /// Monte Carlo: the resamples drawn. As asked, unless resamples times the row's closed trades
    /// pass 20000000: then as many as fit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mc_resamples: Option<usize>,
    /// Among the k = min(4, n - 1) parameter sets of the same market whose inputs are nearest to
    /// this one's (numeric inputs, each scaled by its range over the job's parameter sets), the
    /// share that are valid with a net profit above zero. Set when the job ends; null for a job with fewer than
    /// three parameter sets, inputs that are not all numbers, or while it runs.
    pub neighbour_profitable_share: Option<f64>,
}

/// The seed of a job from what it is (a description of its script, markets, period and inputs).
pub fn job_seed(what: &str) -> u64 {
    // FNV-1a.
    what.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// The seed of one row: the job's seed and the row number mixed.
pub fn row_seed(job_seed: u64, row: usize) -> u64 {
    job_seed ^ (row as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15)
}

/// The windows and Monte Carlo the options ask for.
pub fn measure(
    options: &RobustnessOptions,
    row: usize,
    report: &StrategyReport,
    bars: &[Kline],
    timeframe_ms: i64,
    cancel: &AtomicBool,
) -> RobustnessMetrics {
    let mut metrics = RobustnessMetrics::default();
    if let Some(count) = options.windows {
        let windows = windows(report, bars, timeframe_ms, count as usize);
        let returns = windows.iter().filter_map(|window| window.return_fraction);
        metrics.profitable_windows = Some(
            windows
                .iter()
                .filter(|window| window.return_fraction.is_some_and(|r| r > 0.0))
                .count(),
        );
        metrics.worst_window_return =
            Some(returns.fold(f64::INFINITY, f64::min)).filter(|worst| worst.is_finite());
        metrics.windows = windows;
    }
    if let Some(resamples) = options.monte_carlo {
        let returns = trade_returns(report);
        let resamples = (resamples as usize)
            .min(MAX_MC_STEPS / returns.len().max(1))
            .max(1);
        let outcome = monte_carlo(&returns, resamples, row_seed(options.seed, row), cancel);
        if let Some(outcome) = outcome {
            metrics.mc_resamples = Some(resamples);
            metrics.mc_max_drawdown_p50 = Some(outcome.max_drawdown_p50);
            metrics.mc_max_drawdown_p95 = Some(outcome.max_drawdown_p95);
            metrics.mc_return_p5 = Some(outcome.return_p5);
            metrics.mc_return_p50 = Some(outcome.return_p50);
            metrics.mc_ruin_probability = Some(outcome.ruin_probability);
        }
    }
    metrics
}

/// The run cut into `count` equal consecutive time windows, from the first bar's open to the end
/// of the last bar. Empty for no bars or fewer than one window.
pub fn windows(
    report: &StrategyReport,
    bars: &[Kline],
    timeframe_ms: i64,
    count: usize,
) -> Vec<PeriodStats> {
    let (Some(first), Some(last)) = (bars.first(), bars.last()) else {
        return Vec::new();
    };
    if count == 0 {
        return Vec::new();
    }
    let bar_count = bars.len().min(report.equity.len());
    let start = first.open_time;
    let span = (last.open_time + timeframe_ms.max(1) - start) as i128;
    let boundary = |index: usize| start + (span * index as i128 / count as i128) as i64;
    (0..count)
        .map(|index| {
            let until = (index + 1 < count).then(|| boundary(index + 1));
            period(report, bars, bar_count, Some(boundary(index)), until)
        })
        .collect()
}

/// Each closed trade's profit as a fraction of the equity just before its entry bar (the initial
/// capital for a trade entering on the first bar). A trade entering with no equity is left out.
pub fn trade_returns(report: &StrategyReport) -> Vec<f64> {
    report
        .trades
        .iter()
        .filter_map(|trade| {
            let before = match trade.entry_bar.checked_sub(1) {
                None => report.settings.initial_capital,
                Some(bar) => report
                    .equity
                    .get(bar)
                    .copied()
                    .unwrap_or(report.settings.initial_capital),
            };
            (before > 0.0)
                .then(|| trade.profit / before)
                .filter(|r| r.is_finite())
        })
        .collect()
}

/// splitmix64.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Uniform in `0..bound`.
    fn below(&mut self, bound: usize) -> usize {
        ((u128::from(self.next()) * bound as u128) >> 64) as usize
    }
}

/// Figures of the resampled paths.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MonteCarlo {
    pub max_drawdown_p50: f64,
    pub max_drawdown_p95: f64,
    pub return_p5: f64,
    pub return_p50: f64,
    pub ruin_probability: f64,
}

/// The value at quantile `q` (0 to 1) of an ascending list: the nearest rank, rounding to the
/// closer index.
fn quantile(sorted: &[f64], q: f64) -> f64 {
    sorted[((sorted.len() - 1) as f64 * q).round() as usize]
}

/// `resamples` paths, each as long as `returns`, drawing trades with replacement and compounding
/// from 1. `None` without returns or resamples, or once `cancel` is set (checked between paths).
pub fn monte_carlo(
    returns: &[f64],
    resamples: usize,
    seed: u64,
    cancel: &AtomicBool,
) -> Option<MonteCarlo> {
    if returns.is_empty() || resamples == 0 {
        return None;
    }
    let mut rng = Rng(seed);
    let mut drawdowns = Vec::with_capacity(resamples);
    let mut totals = Vec::with_capacity(resamples);
    let mut ruined = 0usize;
    for _ in 0..resamples {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let mut equity = 1.0_f64;
        let mut peak = 1.0_f64;
        let mut worst = 0.0_f64;
        let mut broke = false;
        for _ in 0..returns.len() {
            equity *= 1.0 + returns[rng.below(returns.len())];
            peak = peak.max(equity);
            if peak > 0.0 {
                worst = worst.max((peak - equity) / peak);
            }
            broke |= equity <= RUIN_LEVEL;
        }
        drawdowns.push(worst);
        totals.push(equity - 1.0);
        ruined += usize::from(broke);
    }
    drawdowns.sort_by(f64::total_cmp);
    totals.sort_by(f64::total_cmp);
    Some(MonteCarlo {
        max_drawdown_p50: quantile(&drawdowns, 0.5),
        max_drawdown_p95: quantile(&drawdowns, 0.95),
        return_p5: quantile(&totals, 0.05),
        return_p50: quantile(&totals, 0.5),
        ruin_probability: ruined as f64 / resamples as f64,
    })
}

/// For each parameter set of one market: the share of its nearest neighbours that were
/// profitable. `inputs` are the sets' inputs as given; `profitable[i]` is `None` for a set with no
/// finished row, else whether its net profit is above zero. Only inputs given as numbers in every
/// set take part, scaled by their range over the sets (an input that does not vary adds
/// nothing); any input given as something else, or no varying input, gives `None` throughout.
/// Distance is Euclidean; ties go to the earlier set; k = min(4, n - 1).
pub fn neighbour_shares(
    inputs: &[BTreeMap<String, serde_json::Value>],
    profitable: &[Option<bool>],
) -> Vec<Option<f64>> {
    let n = inputs.len();
    let none = vec![None; n];
    if n < 3 || profitable.len() != n {
        return none;
    }
    if inputs.iter().flatten().any(|(_, value)| !value.is_number()) {
        return none;
    }
    // Numeric inputs present in every set, with their ranges.
    let mut scales: Vec<(&String, f64, f64)> = Vec::new();
    for key in inputs[0].keys() {
        let values: Option<Vec<f64>> = inputs
            .iter()
            .map(|set| set.get(key).and_then(serde_json::Value::as_f64))
            .collect();
        let Some(values) = values else { continue };
        let low = values.iter().copied().fold(f64::INFINITY, f64::min);
        let high = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        if high > low {
            scales.push((key, low, high - low));
        }
    }
    if scales.is_empty() {
        return none;
    }
    let point = |set: &BTreeMap<String, serde_json::Value>| -> Vec<f64> {
        scales
            .iter()
            .map(|(key, low, range)| (set[*key].as_f64().unwrap_or(*low) - low) / range)
            .collect()
    };
    let points: Vec<Vec<f64>> = inputs.iter().map(point).collect();
    let k = MAX_NEIGHBOURS.min(n - 1);
    (0..n)
        .map(|index| {
            profitable[index]?;
            let mut others: Vec<(f64, usize)> = (0..n)
                .filter(|&other| other != index && profitable[other].is_some())
                .map(|other| {
                    let distance: f64 = points[index]
                        .iter()
                        .zip(&points[other])
                        .map(|(a, b)| (a - b) * (a - b))
                        .sum();
                    (distance, other)
                })
                .collect();
            others.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            others.truncate(k);
            if others.is_empty() {
                return None;
            }
            let good = others
                .iter()
                .filter(|(_, other)| profitable[*other] == Some(true))
                .count();
            Some(good as f64 / others.len() as f64)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    static GOING: AtomicBool = AtomicBool::new(false);
    use degenview_pine::strategy::{
        CommissionType, QuantityType, StrategyReport, StrategySettings, Trade,
    };
    use serde_json::json;

    const HOUR_MS: i64 = 3_600_000;
    const START: i64 = 1_704_067_200_000;

    fn bars(count: usize) -> Vec<Kline> {
        (0..count)
            .map(|index| {
                let open_time = START + index as i64 * HOUR_MS;
                Kline {
                    open_time,
                    close_time: open_time + HOUR_MS,
                    open: 100.0,
                    high: 100.0,
                    low: 100.0,
                    close: 100.0,
                    volume: 1.0,
                }
            })
            .collect()
    }

    fn trade(entry_bar: usize, profit: f64) -> Trade {
        Trade {
            id: 0,
            entry_id: String::new(),
            entry_comment: String::new(),
            exit_comment: String::new(),
            exit_id: String::new(),
            is_long: true,
            quantity: 1.0,
            entry_bar,
            entry_time: START + entry_bar as i64 * HOUR_MS,
            entry_price: 100.0,
            exit_bar: entry_bar + 1,
            exit_time: START + (entry_bar as i64 + 1) * HOUR_MS,
            exit_price: 100.0,
            commission: 0.0,
            profit,
            max_runup: 0.0,
            max_drawdown: 0.0,
        }
    }

    fn report(equity: Vec<f64>, trades: Vec<Trade>) -> StrategyReport {
        StrategyReport {
            settings: StrategySettings {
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
            },
            trades,
            open_trades: Vec::new(),
            equity,
            open_profit: 0.0,
            chart: crate::model::ChartKind::default(),
        }
    }

    #[test]
    fn windows_of_a_known_equity_curve() {
        // Eight hourly bars in four windows of two bars.
        let equity = vec![1000.0, 1100.0, 1100.0, 990.0, 990.0, 1089.0, 1089.0, 1089.0];
        let trades = vec![trade(0, 100.0), trade(3, -110.0), trade(4, 99.0)];
        let report = report(equity, trades);
        let series = bars(8);
        let options = RobustnessOptions {
            windows: Some(4),
            ..Default::default()
        };
        let metrics = measure(&options, 0, &report, &series, HOUR_MS, &GOING);
        let windows = &metrics.windows;
        assert_eq!(windows.len(), 4);
        let close = |a: Option<f64>, b: f64| (a.unwrap() - b).abs() < 1e-9;
        assert!(close(windows[0].return_fraction, 0.10));
        assert!(close(windows[1].return_fraction, -0.10));
        assert!(close(windows[2].return_fraction, 0.10));
        assert!(close(windows[3].return_fraction, 0.0));
        assert!(close(windows[0].max_drawdown_fraction, 0.0));
        assert!(close(windows[1].max_drawdown_fraction, 0.10));
        assert_eq!(windows[0].net_profit, Some(100.0));
        assert_eq!(windows[1].net_profit, Some(-110.0));
        assert_eq!(windows[2].net_profit, Some(99.0));
        assert_eq!(
            windows.iter().map(|w| w.trades).collect::<Vec<_>>(),
            [1, 1, 1, 0]
        );
        assert_eq!(metrics.profitable_windows, Some(2));
        assert!(close(metrics.worst_window_return, -0.10));
        // Off by default.
        let off = measure(
            &RobustnessOptions::default(),
            0,
            &report,
            &series,
            HOUR_MS,
            &GOING,
        );
        assert_eq!(off, RobustnessMetrics::default());
    }

    #[test]
    fn windows_cut_by_time_not_by_bar_count() {
        // Three windows over ten bars: boundaries fall inside bars 3.33 and 6.67.
        let report = report(vec![1000.0; 10], Vec::new());
        let cut = windows(&report, &bars(10), HOUR_MS, 3);
        assert_eq!(cut.len(), 3);
        assert!(cut.iter().all(|w| w.trades == 0));
        assert!(windows(&report, &[], HOUR_MS, 3).is_empty());
    }

    #[test]
    fn monte_carlo_of_identical_trades_has_no_spread() {
        // Every path is the same: three trades of +1 %.
        let outcome = monte_carlo(&[0.01, 0.01, 0.01], 200, 7, &GOING).unwrap();
        let total = 1.01_f64.powi(3) - 1.0;
        assert!((outcome.return_p5 - total).abs() < 1e-12);
        assert!((outcome.return_p50 - total).abs() < 1e-12);
        assert_eq!(outcome.max_drawdown_p50, 0.0);
        assert_eq!(outcome.max_drawdown_p95, 0.0);
        assert_eq!(outcome.ruin_probability, 0.0);
    }

    #[test]
    fn all_winning_trades_never_ruin() {
        let outcome = monte_carlo(&[0.02, 0.5, 0.0, 0.1], 500, 99, &GOING).unwrap();
        assert_eq!(outcome.ruin_probability, 0.0);
        assert_eq!(outcome.max_drawdown_p95, 0.0);
        assert!(outcome.return_p5 >= 0.0);
    }

    #[test]
    fn a_losing_trade_over_half_ruins_every_path() {
        let outcome = monte_carlo(&[-0.6], 100, 1, &GOING).unwrap();
        assert_eq!(outcome.ruin_probability, 1.0);
        assert!((outcome.max_drawdown_p50 - 0.6).abs() < 1e-12);
        assert!((outcome.return_p50 + 0.6).abs() < 1e-12);
    }

    #[test]
    fn monte_carlo_is_reproducible_and_fixed_for_a_seed() {
        let returns = [0.10, -0.10, 0.05, -0.20, 0.15, 0.02];
        let first = monte_carlo(&returns, 1000, 42, &GOING).unwrap();
        assert_eq!(first, monte_carlo(&returns, 1000, 42, &GOING).unwrap());
        assert_ne!(first, monte_carlo(&returns, 1000, 43, &GOING).unwrap());
        assert!(first.return_p5 <= first.return_p50);
        assert!(first.max_drawdown_p50 <= first.max_drawdown_p95);
        // Pinned: splitmix64 seeded with 42, 1000 paths.
        assert_eq!(
            (
                format!("{:.6}", first.max_drawdown_p50),
                format!("{:.6}", first.max_drawdown_p95),
                format!("{:.6}", first.return_p5),
                format!("{:.6}", first.return_p50),
                first.ruin_probability,
            ),
            (
                "0.200000".to_string(),
                "0.471232".to_string(),
                "-0.422632".to_string(),
                "-0.009331".to_string(),
                0.025
            )
        );
        assert!(monte_carlo(&[], 100, 1, &GOING).is_none());
    }

    #[test]
    fn trade_returns_use_the_equity_before_entry() {
        // The second trade enters on bar 2, after equity 1100 at bar 1.
        let report = report(
            vec![1000.0, 1100.0, 1100.0],
            vec![trade(0, 100.0), trade(2, 110.0)],
        );
        let returns = trade_returns(&report);
        assert!((returns[0] - 0.1).abs() < 1e-12);
        assert!((returns[1] - 0.1).abs() < 1e-12);
    }

    fn grid() -> Vec<BTreeMap<String, serde_json::Value>> {
        let mut sets = Vec::new();
        for a in [1, 2, 3] {
            for b in [10, 20, 30] {
                sets.push(BTreeMap::from([
                    ("a".to_string(), json!(a)),
                    ("b".to_string(), json!(b)),
                ]));
            }
        }
        sets
    }

    #[test]
    fn neighbour_share_on_a_grid_with_one_profitable_corner() {
        let mut profitable = vec![Some(false); 9];
        profitable[0] = Some(true);
        let shares = neighbour_shares(&grid(), &profitable);
        // The profitable corner's own neighbours all lose.
        assert_eq!(shares[0], Some(0.0));
        // Next to it: its 4 nearest are the corner and 3 losers.
        assert_eq!(shares[1], Some(0.25));
        assert_eq!(shares[3], Some(0.25));
        // The centre's four nearest are the edge midpoints.
        assert_eq!(shares[4], Some(0.0));
        assert_eq!(shares[8], Some(0.0));
    }

    #[test]
    fn neighbour_share_needs_three_numeric_sets() {
        let two = grid()[..2].to_vec();
        assert_eq!(neighbour_shares(&two, &[Some(true); 2]), [None, None]);
        let mut text = grid()[..3].to_vec();
        text[1].insert("mode".into(), json!("fast"));
        assert_eq!(neighbour_shares(&text, &[Some(true); 3]), [None; 3]);
        // Identical sets: nothing varies, so nothing is near.
        let same = vec![BTreeMap::new(); 3];
        assert_eq!(neighbour_shares(&same, &[Some(true); 3]), [None; 3]);
        // A set with no result has no share and is nobody's neighbour.
        let shares = neighbour_shares(&grid()[..3], &[Some(true), None, Some(false)]);
        assert_eq!(shares, [Some(0.0), None, Some(1.0)]);
    }

    #[test]
    fn a_cancelled_monte_carlo_gives_nothing() {
        let cancelled = AtomicBool::new(true);
        assert!(monte_carlo(&[0.01, -0.02], 1000, 1, &cancelled).is_none());
    }

    #[test]
    fn many_trades_get_fewer_resamples() {
        let options = RobustnessOptions {
            windows: None,
            monte_carlo: Some(10_000),
            seed: 1,
        };
        let with_trades = |count: usize| {
            let trades = (0..count).map(|bar| trade(bar, 1.0)).collect();
            (report(vec![1000.0; count + 1], trades), bars(count + 1))
        };
        // 4000 trades: 10000 resamples would draw 40 million, so 5000 are drawn.
        let (many, many_bars) = with_trades(4_000);
        let metrics = measure(&options, 0, &many, &many_bars, HOUR_MS, &GOING);
        assert_eq!(metrics.mc_resamples, Some(MAX_MC_STEPS / 4_000));
        let (few, few_bars) = with_trades(2);
        let metrics = measure(&options, 0, &few, &few_bars, HOUR_MS, &GOING);
        assert_eq!(metrics.mc_resamples, Some(10_000));
    }
}
