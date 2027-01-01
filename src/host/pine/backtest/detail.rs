//! A strategy report as the MCP tools show it: metrics, settings, a page of closed trades, open
//! trades and a thinned equity curve. Shared by the chart's `get_pine_report` and a backtest row's
//! detail, so the two cannot drift apart.

use super::metrics::base_metrics;
use crate::mcp::types::{
    CommissionKind, PineOpenTradeInfo, PineReportMetrics, PineStrategySettingsInfo, PineTradeInfo,
    QuantityKind, TradeDirection,
};
use degenview_market_core::calendar::iso8601;
use degenview_pine::strategy::{CommissionType, QuantityType, StrategyReport};

/// Report trades returned per call at most.
pub const MAX_TRADES_PAGE: usize = 200;

/// Equity points returned at most; longer curves are thinned evenly.
pub const MAX_EQUITY_POINTS: usize = 200;

/// `equity` thinned evenly to at most [`MAX_EQUITY_POINTS`], first and last points kept. A curve
/// already that short comes back as it is, so thinning twice changes nothing.
pub fn thin_equity(equity: &[f64]) -> Vec<f64> {
    let total = equity.len();
    if total <= MAX_EQUITY_POINTS {
        equity.to_vec()
    } else {
        (0..MAX_EQUITY_POINTS)
            .map(|index| equity[index * (total - 1) / (MAX_EQUITY_POINTS - 1)])
            .collect()
    }
}

/// What a report holds beyond who produced it and on what.
pub struct ReportDetail {
    pub metrics: PineReportMetrics,
    pub settings: PineStrategySettingsInfo,
    pub trades: Vec<PineTradeInfo>,
    pub trades_total: usize,
    pub open_trades: Vec<PineOpenTradeInfo>,
    pub equity_curve: Vec<f64>,
    pub equity_points_total: usize,
}

fn direction(is_long: bool) -> TradeDirection {
    if is_long {
        TradeDirection::Long
    } else {
        TradeDirection::Short
    }
}

/// `limit` is clamped to `1..=MAX_TRADES_PAGE`; the equity curve is left out unless asked for.
pub fn report_detail(
    report: &StrategyReport,
    offset: usize,
    limit: usize,
    include_equity: bool,
) -> ReportDetail {
    let limit = limit.clamp(1, MAX_TRADES_PAGE);
    let settings = &report.settings;
    let equity: Vec<f64> = if include_equity {
        thin_equity(&report.equity)
    } else {
        Vec::new()
    };
    ReportDetail {
        metrics: base_metrics(report),
        settings: PineStrategySettingsInfo {
            initial_capital: settings.initial_capital,
            quantity_type: match settings.quantity_type {
                QuantityType::Fixed => QuantityKind::Fixed,
                QuantityType::Cash => QuantityKind::Cash,
                QuantityType::PercentOfEquity => QuantityKind::PercentOfEquity,
            },
            quantity_value: settings.quantity_value,
            commission_type: match settings.commission_type {
                CommissionType::Percent => CommissionKind::Percent,
                CommissionType::CashPerOrder => CommissionKind::CashPerOrder,
                CommissionType::CashPerContract => CommissionKind::CashPerContract,
            },
            commission_value: settings.commission_value,
            slippage_ticks: settings.slippage,
            pyramiding: settings.pyramiding,
            currency: settings.currency.clone(),
            process_orders_on_close: settings.process_orders_on_close,
            calc_on_every_tick: settings.calc_on_every_tick,
        },
        trades: report
            .trades
            .iter()
            .skip(offset)
            .take(limit)
            .map(|trade| PineTradeInfo {
                id: trade.id,
                entry_id: trade.entry_id.clone(),
                exit_id: trade.exit_id.clone(),
                direction: direction(trade.is_long),
                quantity: trade.quantity,
                entry_bar: trade.entry_bar,
                entry_time: iso8601(trade.entry_time),
                entry_price: trade.entry_price,
                exit_bar: trade.exit_bar,
                exit_time: iso8601(trade.exit_time),
                exit_price: trade.exit_price,
                commission: trade.commission,
                profit: trade.profit,
                entry_comment: trade.entry_comment.clone(),
                exit_comment: trade.exit_comment.clone(),
                max_runup: trade.max_runup,
                max_drawdown: trade.max_drawdown,
            })
            .collect(),
        trades_total: report.trades.len(),
        open_trades: report
            .open_trades
            .iter()
            .take(MAX_TRADES_PAGE)
            .map(|trade| PineOpenTradeInfo {
                entry_id: trade.entry_id.clone(),
                entry_comment: trade.entry_comment.clone(),
                direction: direction(trade.is_long),
                quantity: trade.quantity,
                entry_bar: trade.entry_bar,
                entry_time: iso8601(trade.entry_time),
                entry_price: trade.entry_price,
            })
            .collect(),
        equity_points_total: report.equity.len(),
        equity_curve: equity,
    }
}
