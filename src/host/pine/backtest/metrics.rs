//! Per-row metrics of a finished backtest: the report's own figures plus what only the bars can
//! tell (gaps, calendar months, annualised return, exposure, leverage) and an optional split of the
//! run into an in-sample and an out-of-sample part.

use super::robustness::RobustnessMetrics;
use crate::mcp::types::PineReportMetrics;
use degenview_market_core::Kline;
use degenview_market_core::calendar::{civil_from_days, days_from_civil};
use degenview_pine::strategy::StrategyReport;
use schemars::JsonSchema;
use serde::Serialize;

/// One part of a run split at `split_at`. Its trade figures (`net_profit`, `profit_factor`,
/// `trades`) take the trades that *entered* in the part, whenever they exited; its equity figures
/// (`return_fraction`, `max_drawdown_fraction`) follow the equity curve, marked to market at each
/// bar's close, over the part's bars. A trade open across the split counts in the first part's
/// trades but moves both parts' equity, so the two kinds of figure may disagree.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct PeriodStats {
    /// Sum of the profit of the closed trades that entered in this part (by entry time), after
    /// commission. Null when it is not a finite number.
    pub net_profit: Option<f64>,
    /// Equity at the part's last bar over the equity just before its first bar, less 1 (0.1 is
    /// +10 %), marked to market. Null when the part has no bars or starts with no equity.
    pub return_fraction: Option<f64>,
    /// Largest fall of the marked-to-market equity from its peak within the part, as a fraction of
    /// that peak (the peak starts at the equity before the part's first bar).
    pub max_drawdown_fraction: Option<f64>,
    /// Gross profit over gross loss of the closed trades that entered in this part. Null when
    /// none of them lost.
    pub profit_factor: Option<f64>,
    /// Closed trades that entered in this part.
    pub trades: usize,
}

/// One calendar year (UTC) of a run. Its figures follow [`PeriodStats`]: trades belong to the year
/// they entered in, the equity figures follow the marked-to-market curve over the year's bars.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct YearStats {
    /// The calendar year, for example 2024. A year the run covers only in part (the first and
    /// the last) is measured over the bars it has.
    pub year: i32,
    /// Equity at the year's last bar over the equity just before its first bar, less 1 (0.1 is
    /// +10 %). Null when the year starts with no equity.
    pub return_fraction: Option<f64>,
    /// Largest fall of the equity from its peak within the year, as a fraction of that peak (the
    /// peak starts at the equity before the year's first bar).
    pub max_drawdown_fraction: Option<f64>,
    /// Sum of the profit of the closed trades that entered in the year, after commission. Null
    /// when it is not a finite number.
    pub net_profit: Option<f64>,
    /// Closed trades that entered in the year.
    pub trades: usize,
}

/// The return of one calendar month (UTC) of a run.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct MonthReturn {
    /// The month as `YYYY-MM`.
    pub month: String,
    /// The month's last equity over the previous month's last (the initial capital for the first
    /// month), less 1. Null when there was no equity to measure from.
    pub return_fraction: Option<f64>,
}

/// A backtest row's metrics: the report's own figures, then what only the bars can tell.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct RowMetrics {
    /// The report's own figures, at the top level of the row's JSON.
    #[serde(flatten)]
    pub base: PineReportMetrics,
    /// Bars the run went over.
    pub bars: usize,
    /// Open time of the first bar, in milliseconds since the Unix epoch (UTC).
    pub first_bar_time: i64,
    /// Open time of the last bar, in milliseconds since the Unix epoch (UTC).
    pub last_bar_time: i64,
    /// Holes in the history: places where consecutive bars are more than one and a half bar
    /// lengths apart.
    pub gaps: usize,
    /// Bars missing from the holes, over the bars there would be without them. Counted as for a
    /// market that trades around the clock, where a row with more than 1 % is invalid: one whose
    /// bars the app cuts on the UTC clock at all hours, a crypto exchange's. A market with
    /// sessions, weekends or holidays shows its closed hours here too, so there the figure makes
    /// no row invalid (a crypto ticker typed on Yahoo is charted on a stock's session, so neither).
    pub gaps_fraction: f64,
    /// The whole run's return compounded to a 365-day year, over the time the bars cover. Null
    /// when they cover less than 30 days, where the figure would mean little.
    pub annualized_return: Option<f64>,
    /// The worst calendar-month (UTC) return: a month's last equity over the previous month's last
    /// (the initial capital for the first), less 1.
    pub worst_month_return: Option<f64>,
    /// The best calendar-month (UTC) return, measured the same way.
    pub best_month_return: Option<f64>,
    /// Figures per calendar year (UTC) the run's bars touch, oldest first.
    pub years: Vec<YearStats>,
    /// Sharpe ratio of the daily returns: the equity at the last bar of each UTC day that has a
    /// bar over the previous such day's (the initial capital for the first day), mean over sample
    /// standard deviation, annualised by the square root of the number of such returns per year
    /// the bars span (365 for a market open every day, about 52 on a weekly timeframe), with no
    /// risk-free rate. TradingView's Sharpe (monthly returns, a risk-free rate) differs. Null with
    /// fewer than 30 daily returns or no deviation.
    pub sharpe: Option<f64>,
    /// Sortino ratio of the same daily returns: the mean over the downside deviation (root mean
    /// square of the losing days' returns, counting the other days as 0), annualised as `sharpe`
    /// is. TradingView's Sortino differs as its Sharpe does. Null with fewer than 30 daily returns
    /// or no losing day.
    pub sortino: Option<f64>,
    /// `annualized_return` over `max_drawdown_fraction`. Null when either is null or the
    /// drawdown is 0.
    pub calmar: Option<f64>,
    /// Mean length of the closed trades in bars (exit bar less entry bar). Null with no closed
    /// trades.
    pub avg_trade_bars: Option<f64>,
    /// Closed long trades.
    pub long_trades: usize,
    /// Closed short trades.
    pub short_trades: usize,
    /// Profit of the closed long trades, after commission.
    pub long_net_profit: f64,
    /// Profit of the closed short trades, after commission.
    pub short_net_profit: f64,
    /// The longest run of consecutive losing closed trades.
    pub max_consecutive_losses: usize,
    /// Fraction of the bars with a position open. A trade counts from its entry bar up to, not
    /// including, its exit bar.
    pub exposure: f64,
    /// The largest open position's value (at the bar's close) over the equity at that close, at
    /// any bar: how leveraged the account became as prices moved (2.0 is a position twice the
    /// equity). Bars are counted as `exposure` counts them.
    pub max_effective_leverage: f64,
    /// The largest position right after an entry filled (every open entry on that side, at the
    /// fill price) over the equity just before the fill: the leverage the strategy asked for. With
    /// a `leverage` given, a row whose entries exceed it (beyond 1 % for commission) is invalid.
    pub max_entry_leverage: f64,
    /// The part of the run before `split_at`; present when the job was given one.
    pub in_sample: Option<PeriodStats>,
    /// The part of the run from `split_at` on; present when the job was given one.
    pub out_of_sample: Option<PeriodStats>,
    /// Funding of the perpetual over the run, already in every figure above except exposure and
    /// leverage: negative when the account paid more than it received. Null when funding was not
    /// applied (not a Binance perpetual, funding switched off, or its rates failed to load).
    pub funding: Option<f64>,
    /// Funding events that fell over an open trade; 0 when funding was not applied.
    pub funding_events: usize,
    /// Net profit before funding: what the chart's report shows. Null when funding was not
    /// applied, where `net_profit` is already that.
    pub net_profit_without_funding: Option<f64>,
    /// Walk-forward windows, Monte Carlo and neighbour stability; each part present only when it
    /// was asked for.
    #[serde(flatten)]
    pub robustness: RobustnessMetrics,
}

fn finite(value: f64) -> Option<f64> {
    value.is_finite().then_some(value)
}

/// The figures of the report itself, as the chart's Report tab shows them.
pub fn base_metrics(report: &StrategyReport) -> PineReportMetrics {
    let (drawdown, drawdown_fraction) = report.max_drawdown();
    PineReportMetrics {
        net_profit: finite(report.net_profit()),
        gross_profit: finite(report.gross_profit()),
        gross_loss: finite(report.gross_loss()),
        closed_trades: report.trades.len(),
        winning_trades: report.win_count(),
        losing_trades: report
            .trades
            .iter()
            .filter(|trade| trade.profit < 0.0)
            .count(),
        win_rate: report.win_rate().and_then(finite),
        profit_factor: report.profit_factor().and_then(finite),
        average_trade: report.average_trade().and_then(finite),
        final_equity: finite(report.final_equity()),
        return_fraction: finite(report.return_fraction()),
        max_drawdown: finite(drawdown),
        max_drawdown_fraction: finite(drawdown_fraction),
        open_profit: finite(report.open_profit),
        open_trades: report.open_trades.len(),
    }
}

const DAY_MS: i64 = 86_400_000;
const YEAR_DAYS: f64 = 365.0;
/// A run shorter than this is not annualised.
const MIN_ANNUALIZED_DAYS: f64 = 30.0;

pub fn row_metrics(
    report: &StrategyReport,
    bars: &[Kline],
    timeframe_ms: i64,
    split_at: Option<i64>,
) -> RowMetrics {
    let initial = report.settings.initial_capital;
    // Equity and bars are parallel; a shorter equity curve limits what can be measured.
    let count = bars.len().min(report.equity.len());
    let (gaps, missing) = gaps_of(bars, timeframe_ms);
    let (first_bar_time, last_bar_time) = match (bars.first(), bars.last()) {
        (Some(first), Some(last)) => (first.open_time, last.open_time),
        _ => (0, 0),
    };
    let (worst_month_return, best_month_return) = month_extremes(report, bars);
    let (open_bars, max_effective_leverage) = exposure_of(report, bars, count);
    let base = base_metrics(report);
    let annualized_return = annualized(report, bars, timeframe_ms);
    let (sharpe, sortino) = risk_ratios(&report.equity[..count], bars, timeframe_ms, initial);
    let calmar = match (annualized_return, base.max_drawdown_fraction) {
        (Some(annual), Some(drawdown)) if drawdown > 0.0 => finite(annual / drawdown),
        _ => None,
    };
    let long = report.trades.iter().filter(|trade| trade.is_long);
    let short = report.trades.iter().filter(|trade| !trade.is_long);
    RowMetrics {
        base,
        bars: bars.len(),
        first_bar_time,
        last_bar_time,
        gaps,
        gaps_fraction: if bars.is_empty() {
            0.0
        } else {
            missing as f64 / (bars.len() + missing) as f64
        },
        annualized_return,
        worst_month_return,
        best_month_return,
        years: years_of(report, bars, count),
        sharpe,
        sortino,
        calmar,
        avg_trade_bars: avg_trade_bars(report),
        long_trades: long.clone().count(),
        short_trades: short.clone().count(),
        long_net_profit: long.map(|trade| trade.profit).sum(),
        short_net_profit: short.map(|trade| trade.profit).sum(),
        max_consecutive_losses: max_consecutive_losses(report),
        exposure: if count == 0 {
            0.0
        } else {
            open_bars as f64 / count as f64
        },
        max_effective_leverage,
        max_entry_leverage: entry_leverage(report).max,
        in_sample: split_at.map(|at| period(report, bars, count, None, Some(at))),
        out_of_sample: split_at.map(|at| period(report, bars, count, Some(at), None)),
        funding: None,
        funding_events: 0,
        net_profit_without_funding: None,
        robustness: RobustnessMetrics::default(),
    }
}

/// Puts back the figures funding leaves alone, taken from the run's `raw` report: exposure and
/// the leverage the account reached and asked for.
pub(super) fn keep_raw_leverage(metrics: &mut RowMetrics, raw: &StrategyReport, bars: &[Kline]) {
    let count = bars.len().min(raw.equity.len());
    let (open_bars, max_effective_leverage) = exposure_of(raw, bars, count);
    metrics.exposure = if count == 0 {
        0.0
    } else {
        open_bars as f64 / count as f64
    };
    metrics.max_effective_leverage = max_effective_leverage;
    metrics.max_entry_leverage = entry_leverage(raw).max;
}

/// Holes in the series: how many, and how many bars are missing in all.
fn gaps_of(bars: &[Kline], timeframe_ms: i64) -> (usize, usize) {
    if timeframe_ms <= 0 {
        return (0, 0);
    }
    let mut gaps = 0;
    let mut missing = 0;
    for pair in bars.windows(2) {
        let step = pair[1].open_time - pair[0].open_time;
        if step as f64 > 1.5 * timeframe_ms as f64 {
            gaps += 1;
            missing += ((step as f64 / timeframe_ms as f64).round() as usize).saturating_sub(1);
        }
    }
    (gaps, missing)
}

/// Compounded yearly rate of the whole run, over the span the bars cover; none under 30 days.
fn annualized(report: &StrategyReport, bars: &[Kline], timeframe_ms: i64) -> Option<f64> {
    let (first, last) = (bars.first()?, bars.last()?);
    let days = (last.open_time + timeframe_ms - first.open_time) as f64 / DAY_MS as f64;
    if days < MIN_ANNUALIZED_DAYS || report.settings.initial_capital <= 0.0 {
        return None;
    }
    let growth = 1.0 + report.return_fraction();
    finite(growth.powf(YEAR_DAYS / days) - 1.0)
}

/// `(year, month)` of a bar's open time, in UTC.
fn month_of(open_time: i64) -> (i64, i64) {
    let (year, month, _) = civil_from_days(open_time.div_euclid(DAY_MS));
    (year, month)
}

/// The return of every calendar month (UTC) the bars touch: each month's last equity over the
/// previous month's last equity (the initial capital for the first month).
pub fn month_returns(report: &StrategyReport, bars: &[Kline]) -> Vec<MonthReturn> {
    let equity = &report.equity;
    let mut returns = Vec::new();
    let mut previous = report.settings.initial_capital;
    let mut index = 0;
    let count = bars.len().min(equity.len());
    while index < count {
        let month = month_of(bars[index].open_time);
        let mut last = index;
        while last + 1 < count && month_of(bars[last + 1].open_time) == month {
            last += 1;
        }
        let end = equity[last];
        returns.push(MonthReturn {
            month: format!("{:04}-{:02}", month.0, month.1),
            return_fraction: (previous > 0.0)
                .then(|| end / previous - 1.0)
                .and_then(finite),
        });
        previous = end;
        index = last + 1;
    }
    returns
}

/// The worst and best calendar-month return.
fn month_extremes(report: &StrategyReport, bars: &[Kline]) -> (Option<f64>, Option<f64>) {
    let returns: Vec<f64> = month_returns(report, bars)
        .into_iter()
        .filter_map(|month| month.return_fraction)
        .collect();
    let worst = returns.iter().copied().reduce(f64::min);
    let best = returns.iter().copied().reduce(f64::max);
    (worst, best)
}

/// Fewest daily returns the Sharpe and Sortino ratios are given for.
const MIN_DAILY_RETURNS: usize = 30;

/// Sharpe and Sortino ratios of the daily returns of `equity` (parallel to `bars`), annualised by
/// the returns a year holds over the time the bars span: a day without a bar (a weekend, a weekly
/// timeframe's other days) gives no return.
fn risk_ratios(
    equity: &[f64],
    bars: &[Kline],
    timeframe_ms: i64,
    initial: f64,
) -> (Option<f64>, Option<f64>) {
    let mut returns = Vec::new();
    let mut previous = initial;
    let mut index = 0;
    while index < equity.len() {
        let day = bars[index].open_time.div_euclid(DAY_MS);
        let mut last = index;
        while last + 1 < equity.len() && bars[last + 1].open_time.div_euclid(DAY_MS) == day {
            last += 1;
        }
        if previous > 0.0 {
            // A non-finite return would poison every figure: the ratios are then null.
            returns.push(equity[last] / previous - 1.0);
        }
        previous = equity[last];
        index = last + 1;
    }
    if returns.len() < MIN_DAILY_RETURNS || returns.iter().any(|value| !value.is_finite()) {
        return (None, None);
    }
    let count = returns.len() as f64;
    let mean = returns.iter().sum::<f64>() / count;
    let variance = returns.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / (count - 1.0);
    let downside = (returns.iter().map(|r| r.min(0.0).powi(2)).sum::<f64>() / count).sqrt();
    let span_ms = bars[equity.len() - 1].open_time + timeframe_ms - bars[0].open_time;
    if span_ms <= 0 {
        return (None, None);
    }
    let per_year = count / (span_ms as f64 / (YEAR_DAYS * DAY_MS as f64));
    let annual = per_year.sqrt();
    let ratio = |deviation: f64| (deviation > 0.0).then(|| mean / deviation * annual);
    (
        ratio(variance.sqrt()).and_then(finite),
        ratio(downside).and_then(finite),
    )
}

/// Statistics of every calendar year (UTC) the bars touch.
fn years_of(report: &StrategyReport, bars: &[Kline], count: usize) -> Vec<YearStats> {
    let (Some(first), Some(last)) = (bars[..count].first(), bars[..count].last()) else {
        return Vec::new();
    };
    let (first_year, ..) = civil_from_days(first.open_time.div_euclid(DAY_MS));
    let (last_year, ..) = civil_from_days(last.open_time.div_euclid(DAY_MS));
    let start_of = |year: i64| days_from_civil(year, 1, 1) * DAY_MS;
    (first_year..=last_year)
        .filter_map(|year| {
            // A year no bar falls in (a hole of more than a year) has nothing to report.
            let (from, until) = (start_of(year), start_of(year + 1));
            if !bars[..count]
                .iter()
                .any(|bar| bar.open_time >= from && bar.open_time < until)
            {
                return None;
            }
            let stats = period(
                report,
                bars,
                count,
                Some(start_of(year)),
                Some(start_of(year + 1)),
            );
            Some(YearStats {
                year: year as i32,
                return_fraction: stats.return_fraction,
                max_drawdown_fraction: stats.max_drawdown_fraction,
                net_profit: stats.net_profit,
                trades: stats.trades,
            })
        })
        .collect()
}

/// Mean of exit bar less entry bar over the closed trades.
fn avg_trade_bars(report: &StrategyReport) -> Option<f64> {
    if report.trades.is_empty() {
        return None;
    }
    let total: usize = report
        .trades
        .iter()
        .map(|trade| trade.exit_bar.saturating_sub(trade.entry_bar))
        .sum();
    finite(total as f64 / report.trades.len() as f64)
}

/// A position slice held over bars `from..to`: a closed trade runs from its entry bar up to (not
/// including) its exit bar, an open one to the last bar, both clamped to the bar count.
#[derive(Debug, Clone, Copy)]
pub(super) struct Span {
    pub from: usize,
    pub to: usize,
    pub quantity: f64,
    pub is_long: bool,
    pub entry_price: f64,
}

/// The trades of the report as the bars they are held over; `exit_inclusive` also counts the bar a
/// closed trade exits on.
pub(super) fn open_spans(report: &StrategyReport, count: usize, exit_inclusive: bool) -> Vec<Span> {
    let closed = report.trades.iter().map(|trade| Span {
        from: trade.entry_bar,
        to: (trade.exit_bar + usize::from(exit_inclusive)).min(count),
        quantity: trade.quantity.abs(),
        is_long: trade.is_long,
        entry_price: trade.entry_price,
    });
    let open = report.open_trades.iter().map(|trade| Span {
        from: trade.entry_bar,
        to: count,
        quantity: trade.quantity.abs(),
        is_long: trade.is_long,
        entry_price: trade.entry_price,
    });
    closed.chain(open).collect()
}

/// Bars holding an open position, and the largest notional over equity at any bar. Positions are
/// rebuilt from the trades (see [`open_spans`]): each span adds its quantity where it starts and
/// takes it away where it ends, so one walk over the bars holds the open quantity. Linear in bars
/// plus trades.
fn exposure_of(report: &StrategyReport, bars: &[Kline], count: usize) -> (usize, f64) {
    // By bar: the slices and quantity starting there, less those ending there.
    let mut changes = vec![(0_i64, 0.0_f64); count + 1];
    for span in open_spans(report, count, false) {
        if span.from >= span.to {
            continue;
        }
        changes[span.from].0 += 1;
        changes[span.from].1 += span.quantity;
        changes[span.to].0 -= 1;
        changes[span.to].1 -= span.quantity;
    }
    let (mut slices, mut quantity) = (0_i64, 0.0_f64);
    let mut held = 0;
    let mut leverage = 0.0_f64;
    for bar in 0..count {
        slices += changes[bar].0;
        quantity += changes[bar].1;
        if slices == 0 {
            quantity = 0.0; // No rounding residue once nothing is open.
            continue;
        }
        held += 1;
        let equity = report.equity[bar];
        if equity > 0.0
            && let Some(ratio) = finite(quantity * bars[bar].close / equity)
        {
            leverage = leverage.max(ratio);
        }
    }
    (held, leverage)
}

/// The leverage the strategy's entries asked for: see [`entry_leverage`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(super) struct EntryLeverage {
    /// The largest position after an entry over the equity before it.
    pub max: f64,
    /// An entry filled with no equity left (zero or less) before it.
    pub without_equity: bool,
}

/// A trade as the entry measure needs it.
struct Held {
    entry_bar: usize,
    /// `None` while the trade is open at the end of the run.
    exit_bar: Option<usize>,
    side: usize,
    quantity: f64,
    entry_price: f64,
    entry_commission: f64,
    /// Realised profit after commission; 0 for an open trade.
    profit: f64,
}

/// Running totals of one side's open trades.
#[derive(Clone, Copy, Default)]
struct Book {
    quantity: f64,
    cost: f64,
    commission: f64,
}

impl Book {
    fn add(&mut self, held: &Held, sign: f64) {
        self.quantity += sign * held.quantity;
        self.cost += sign * held.quantity * held.entry_price;
        self.commission += sign * held.entry_commission;
    }

    /// Open profit at `price`, net of the entry commissions; `direction` 1 for long, -1 for short.
    fn marked(&self, price: f64, direction: f64) -> f64 {
        direction * (price * self.quantity - self.cost) - self.commission
    }
}

/// At each entry fill: the position on the entry's side right after it (every entry on that side
/// still open, and every entry of the same bar, valued at the fill price) over the equity just
/// before it (initial capital, the profit of trades closed on earlier bars, and the open trades
/// marked at the fill price). Trades closed on the fill's bar count as still open, so a reversal is
/// measured against the equity it starts from. The commission split of a closed trade is not kept:
/// its entry share is taken in proportion to the entry price. Linear after sorting.
pub(super) fn entry_leverage(report: &StrategyReport) -> EntryLeverage {
    let closed = report.trades.iter().map(|trade| {
        let prices = trade.entry_price.abs() + trade.exit_price.abs();
        let entry_share = if prices > 0.0 {
            trade.entry_price.abs() / prices
        } else {
            0.5
        };
        Held {
            entry_bar: trade.entry_bar,
            exit_bar: Some(trade.exit_bar),
            side: usize::from(!trade.is_long),
            quantity: trade.quantity.abs(),
            entry_price: trade.entry_price,
            entry_commission: trade.commission * entry_share,
            profit: trade.profit,
        }
    });
    let open = report.open_trades.iter().map(|trade| Held {
        entry_bar: trade.entry_bar,
        exit_bar: None,
        side: usize::from(!trade.is_long),
        quantity: trade.quantity.abs(),
        entry_price: trade.entry_price,
        entry_commission: trade.entry_commission,
        profit: 0.0,
    });
    let held: Vec<Held> = closed.chain(open).collect();

    // Events by the first bar they apply to. `marked`: open trades valued for the equity before a
    // fill (entered on an earlier bar, not exited on an earlier bar). `position`: entries on an
    // earlier bar still open after this bar's fills (not exited on or before this bar).
    enum Event {
        MarkedIn,
        MarkedOut,
        PositionIn,
        PositionOut,
    }
    let mut events: Vec<(usize, Event, usize)> = Vec::with_capacity(held.len() * 4);
    for (index, trade) in held.iter().enumerate() {
        events.push((trade.entry_bar + 1, Event::MarkedIn, index));
        events.push((trade.entry_bar + 1, Event::PositionIn, index));
        if let Some(exit) = trade.exit_bar {
            events.push((exit + 1, Event::MarkedOut, index));
            events.push((exit.max(trade.entry_bar + 1), Event::PositionOut, index));
        }
    }
    events.sort_by_key(|(at, _, _)| *at);
    let mut entries: Vec<usize> = (0..held.len()).collect();
    entries.sort_by_key(|&index| held[index].entry_bar);

    let mut result = EntryLeverage::default();
    let mut marked = [Book::default(); 2];
    let mut position = [0.0_f64; 2];
    let mut realised = 0.0;
    let mut next_event = 0;
    let mut group = 0;
    while group < entries.len() {
        let bar = held[entries[group]].entry_bar;
        let end = group + entries[group..].partition_point(|&index| held[index].entry_bar == bar);
        while next_event < events.len() && events[next_event].0 <= bar {
            let (_, event, index) = &events[next_event];
            let trade = &held[*index];
            match event {
                Event::MarkedIn => marked[trade.side].add(trade, 1.0),
                Event::MarkedOut => {
                    marked[trade.side].add(trade, -1.0);
                    realised += trade.profit;
                }
                Event::PositionIn => position[trade.side] += trade.quantity,
                Event::PositionOut => position[trade.side] -= trade.quantity,
            }
            next_event += 1;
        }
        let mut entering = [0.0_f64; 2];
        for &index in &entries[group..end] {
            entering[held[index].side] += held[index].quantity;
        }
        for &index in &entries[group..end] {
            let trade = &held[index];
            let price = trade.entry_price;
            let equity = report.settings.initial_capital
                + realised
                + marked[0].marked(price, 1.0)
                + marked[1].marked(price, -1.0);
            let notional = (position[trade.side] + entering[trade.side]).max(0.0) * price.abs();
            if equity <= 0.0 {
                result.without_equity |= notional > 0.0;
                continue;
            }
            if let Some(leverage) = finite(notional / equity) {
                result.max = result.max.max(leverage);
            }
        }
        group = end;
    }
    result
}

/// Whether the account ran out of money: equity at or below zero at a bar's close, or before an
/// entry filled.
pub(super) fn wiped_out(report: &StrategyReport) -> bool {
    report.equity.iter().any(|equity| *equity <= 0.0) || entry_leverage(report).without_equity
}

fn max_consecutive_losses(report: &StrategyReport) -> usize {
    let mut best = 0;
    let mut run = 0;
    for trade in &report.trades {
        if trade.profit < 0.0 {
            run += 1;
            best = best.max(run);
        } else {
            run = 0;
        }
    }
    best
}

/// Statistics of the part of the run that starts at `from` and ends before `until` (open times). A
/// trade belongs to it by its entry time; its return is measured from the equity at its start.
pub(super) fn period(
    report: &StrategyReport,
    bars: &[Kline],
    count: usize,
    from: Option<i64>,
    until: Option<i64>,
) -> PeriodStats {
    let inside = |time: i64| from.is_none_or(|from| time >= from) && until.is_none_or(|u| time < u);
    let trades: Vec<_> = report
        .trades
        .iter()
        .filter(|trade| inside(trade.entry_time))
        .collect();
    let net: f64 = trades.iter().map(|trade| trade.profit).sum();
    let gross_profit: f64 = trades
        .iter()
        .filter(|t| t.profit > 0.0)
        .map(|t| t.profit)
        .sum();
    let gross_loss: f64 = -trades
        .iter()
        .filter(|t| t.profit < 0.0)
        .map(|t| t.profit)
        .sum::<f64>();

    let indices: Vec<usize> = (0..count).filter(|&i| inside(bars[i].open_time)).collect();
    let (return_fraction, max_drawdown_fraction) = match (indices.first(), indices.last()) {
        (Some(&first), Some(&last)) => {
            let start = if first == 0 {
                report.settings.initial_capital
            } else {
                report.equity[first - 1]
            };
            let mut peak = start;
            let mut worst = 0.0_f64;
            for &i in &indices {
                peak = peak.max(report.equity[i]);
                if peak > 0.0 {
                    worst = worst.max((peak - report.equity[i]) / peak);
                }
            }
            let change = (start > 0.0).then(|| report.equity[last] / start - 1.0);
            (change.and_then(finite), finite(worst))
        }
        _ => (None, None),
    };
    PeriodStats {
        net_profit: finite(net),
        return_fraction,
        max_drawdown_fraction,
        profit_factor: (gross_loss > 0.0)
            .then(|| gross_profit / gross_loss)
            .and_then(finite),
        trades: trades.len(),
    }
}
