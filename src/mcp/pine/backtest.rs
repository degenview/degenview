//! The batch backtest tools: start a strategy over markets, parameter sets and a period, poll
//! the job, read one row in full, cancel. The work runs in the job registry on its own threads
//! (`mcp::backtests`); these tools check their arguments, compile the script on a worker and read
//! what the registry holds. Nothing here touches the app thread, a chart or a saved script.

use super::inputs::{InputArg, InputArgs, merge_input_changes, parse_input_args};
use super::{MAX_SOURCE_CHARS, find_script};
use crate::clock::now_ms;
use crate::host::pine::backtest::{
    JobSpec, JobState, JobStatus, MAX_BACKTEST_BARS, MAX_MAGNIFIER_BARS, MAX_MARKETS, MAX_WORKERS,
    RobustnessOptions, RowResult, compile_strategy, default_workers, job_seed, magnifier_estimate,
    magnifier_problem, rebuild_row_detail, report_detail, valid_stop_drawdown,
};
use crate::mcp::backtests::{BacktestJob, MAX_JOBS};
use crate::mcp::bridge::McpError;
use crate::mcp::chart::control::parse_timeframe;
use crate::mcp::market::tools::MarketRef;
use crate::mcp::state::ClientIdentity;
use crate::mcp::tools::{Caller, DegenViewMcp, denial_message, failure, invalid};
use crate::mcp::types::{
    BacktestJobInfo, BacktestLiquidations, BacktestRange, BacktestRowInfo, BacktestRowReport,
    BacktestStatus, CancelBacktestResult, GetBacktestResult, PinePropertiesInfo, PineReportContext,
    PineReportResult, ReportSource, ScriptStatus, StartBacktestResult,
};
use crate::model::mcp::Permission;
use crate::model::pine::script::ScriptType;
use crate::model::pine::strategy_properties::{BarMagnifier, SettingOverrides, StrategyProperties};
use crate::model::watchlist::text::market_item;
use crate::store::scripts::{ScriptStore, hash_source};
use degenview_market_core::calendar::{iso8601, parse_iso8601};
use degenview_market_core::{DataSource, Timeframe};
use degenview_pine::compiler::program::InputValue;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::model::CallToolResult;
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};

const MAX_ROWS_PER_JOB: usize = 200;
const DEFAULT_MAINTENANCE_MARGIN: f64 = 0.005;
const MAX_ROW_PAGE: usize = 200;
const DEFAULT_ROW_PAGE: usize = 50;
const MAX_TRADES_PAGE: usize = crate::host::pine::backtest::MAX_TRADES_PAGE;

/// What a job's answer says of funding, before the perpetuals that have it or lack it.
const FUNDING_INCLUDED_NOTE: &str = "Funding included from Binance funding rates for:";
const FUNDING_MISSING_NOTE: &str = "Funding not modelled for:";
/// What a row's detail says when the table's figures for it include funding.
/// How funding is applied, beside the list of the markets that include it.
const FUNDING_TIMING_NOTE: &str = "Funding is timed to the bar: a position pays every funding \
     event from the open of the bar it filled in, and the equity curve moves from the event's \
     bar. Liquidation is checked on the run before funding, so funding draining the margin does \
     not make a row liquidated.";
const DETAIL_FUNDING_NOTE: &str = "This report excludes funding; the table's figures include it.";
/// What a light job's row detail says when its rebuilt report is not what the table says.
const DIFFERS_NOTE: &str = "This report was rebuilt by running the row again and differs from the \
     table: the run did not come out the same again (request.security data that changed since, or \
     a script that reads the clock or other changing state).";
/// The same, when the job was given a leverage.
const MARK_PRICE_NOTE: &str =
    "Liquidation is checked on last (candle) prices, not on the exchange's mark price.";

/// How a strategy sizes its orders, for `overrides`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BacktestQuantity {
    /// A number of contracts or units.
    Fixed,
    /// An amount of money per order.
    Cash,
    /// A percentage of equity; 300 is a position three times the capital, which fills only where
    /// the script's `margin_long` and `margin_short` allow it (33 or less; 100 unless declared).
    PercentOfEquity,
}

/// Settings that replace what the script's own `strategy(...)` call declares.
#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BacktestOverrides {
    pub initial_capital: Option<f64>,
    /// Give it with `quantity_value`.
    pub quantity_type: Option<BacktestQuantity>,
    pub quantity_value: Option<f64>,
    /// Commission as a percentage of an order's value (0.1 is 0.1%).
    pub commission_percent: Option<f64>,
    pub slippage_ticks: Option<u32>,
    pub pyramiding: Option<u32>,
    pub process_orders_on_close: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StartBacktestParams {
    /// A saved script's id from `degenview_list_pine_scripts` (its saved text is tested; needs
    /// the pine.scripts.read permission too). Give this or `source`, not both.
    #[schemars(length(min = 1, max = 64))]
    pub script_id: Option<String>,
    /// Pine source of a strategy, tested as given and saved nowhere. Give this or `script_id`.
    #[schemars(length(min = 1, max = 1_000_000))]
    pub source: Option<String>,
    /// 1 to 8 markets, for example `{"source": "binance", "symbol": "BTCUSDT.P"}`.
    #[schemars(length(min = 1, max = 8))]
    pub markets: Vec<MarketRef>,
    /// The bar length: a count and a unit (s seconds, m minutes, h hours, D days, W weeks, M
    /// months, or 1Y), for example 15m, 4h, 1D.
    #[schemars(length(min = 1, max = 16))]
    pub timeframe: String,
    /// Start of the period, ISO-8601 with a zone: `2024-01-01T00:00:00Z`.
    #[schemars(length(min = 1, max = 40))]
    pub from: String,
    /// End of the period (exclusive). Default: now.
    #[schemars(length(min = 1, max = 40))]
    pub to: Option<String>,
    /// Input values by input id, one object per run, as for `degenview_add_pine_script_to_chart`.
    /// Default: one run with the script's own defaults. `markets` times `param_sets` is at most
    /// 200.
    #[schemars(length(min = 1, max = 200))]
    pub param_sets: Option<Vec<InputArgs>>,
    /// Settings that replace the script's own `strategy(...)` ones.
    pub overrides: Option<BacktestOverrides>,
    /// The leverage set on the exchange, 1 to 125, to check for liquidations. It does not change
    /// the position size (the strategy's order size does that) nor what the run itself lets an
    /// account hold: as on the chart, an entry past the script's own `margin_long` or
    /// `margin_short` (100 % unless declared) does not fill. Without it no check is made. A
    /// position is checked against each bar's low (long) or high (short); on its entry bar only
    /// when it filled at the bar's open, else from the next bar, since a fill at the close or
    /// partway through the bar did not see the part of the bar before it.
    #[schemars(range(min = 1, max = 125))]
    pub leverage: Option<f64>,
    /// Maintenance margin as a fraction of position value, above 0 and below 1. Default 0.005.
    #[schemars(extend("exclusiveMinimum" = 0, "exclusiveMaximum" = 1))]
    pub maintenance_margin_rate: Option<f64>,
    /// Also measure the period before and after this ISO-8601 time on its own (in-sample and
    /// out-of-sample).
    #[schemars(length(min = 1, max = 40))]
    pub split_at: Option<String>,
    /// History a backtest loaded is kept on disk, and a later job over the same period reads it
    /// from there (only missing older or newer bars are fetched). true loads the period from the
    /// provider again and rewrites the kept copy. Default false.
    pub refresh_history: Option<bool>,
    /// Whether the figures of Binance perpetuals (`.P`) include their funding payments, from
    /// Binance's funding rates. Default true. Each row says how much funding it paid or received.
    pub funding: Option<bool>,
    /// Keep each finished row's report (default true). With false the job keeps only the metrics,
    /// which saves memory on big sweeps; a row's full report is then rebuilt by running that row
    /// again when `degenview_get_backtest` is called with its `row`. A light job keeps each
    /// market's bars in memory while the job is retained (up to 2 hours; about 17 MB per market
    /// at the 300000-bar cap), and lets them go when no row can be rebuilt. If the run does not
    /// come out the same again (request.security data changed since, a script that reads the
    /// clock), the rebuilt detail may differ from the table; the answer's notes say so.
    pub keep_detail: Option<bool>,
    /// Stop a row's run early once its equity, marked to market at each bar's close, falls by
    /// more than this fraction (above 0, at most 1) from its peak (the initial capital at first),
    /// or to zero. The bars after are not run, which makes a wide search cheaper; such a row is
    /// invalid, measured over the bars it ran, with `stopped_at`. The equity watched is the
    /// script's own, before funding (see `funding`). Without it every row runs to the end.
    #[schemars(extend("exclusiveMinimum" = 0, "maximum" = 1))]
    pub stop_drawdown_fraction: Option<f64>,
    /// Also cut the run into this many equal consecutive time windows (2 to 24) and measure each
    /// the way in-sample / out-of-sample are measured: a strategy that is profitable in few
    /// windows is likely fitted to one stretch. Adds `windows`, `profitable_windows` and
    /// `worst_window_return` to each row's metrics.
    #[schemars(range(min = 2, max = 24))]
    pub windows: Option<u32>,
    /// Resample each row's closed trades this many times (100 to 10000) with replacement, in random
    /// order, to see how bad luck in the order of trades could be. Adds `mc_*` figures to each
    /// row's metrics (drawdown, return, ruin probability). Deterministic: seeded from what the job
    /// is (script, markets, period, inputs) and the row number. At most 20000000 trades are drawn
    /// per row: a row of many trades gets fewer resamples (`mc_resamples`). Default: off.
    #[schemars(range(min = 100, max = 10000))]
    pub monte_carlo: Option<u32>,
    /// The bar magnifier, like TradingView's `use_bar_magnifier`: a shorter timeframe that divides
    /// `timeframe` evenly (1m for 15m). Its candles are loaded over the period (at most 3000000 per
    /// job, shared by its markets) and orders fill inside each bar along the path they took, so a
    /// bar that reaches both a stop and a take-profit fills the one price reached first. The script
    /// still runs once per bar. Rows that used it name it in `magnifier`. Binance keeps no second
    /// history for its perpetuals (`.P`): a magnifier in seconds (1s, 5s) on one takes its spot
    /// pair's candles (`BTCUSDT` for `BTCUSDT.P`), mapped onto each bar's own range (a bar they do
    /// not cover whole is not magnified), and its rows say `1s spot BTCUSDT`. A bar whose own
    /// candles miss part of it (do not reach its high and low) fills along its assumed path.
    /// Default: none.
    #[schemars(length(min = 1, max = 16))]
    pub magnifier: Option<String>,
    /// Threads the rows run on at once (1 to 32). Default: the machine's threads minus two. Each
    /// row runs on one thread, so a job never uses more threads than it has rows, nor more than
    /// the machine has; the results do not depend on it.
    #[schemars(range(min = 1, max = 32))]
    pub workers: Option<u32>,
}

/// What a row can be ordered by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BacktestSortKey {
    NetProfit,
    GrossProfit,
    GrossLoss,
    ClosedTrades,
    WinRate,
    ProfitFactor,
    AverageTrade,
    FinalEquity,
    ReturnFraction,
    MaxDrawdown,
    MaxDrawdownFraction,
    AnnualizedReturn,
    WorstMonthReturn,
    BestMonthReturn,
    LongTrades,
    ShortTrades,
    LongNetProfit,
    ShortNetProfit,
    MaxConsecutiveLosses,
    Exposure,
    MaxEffectiveLeverage,
    MaxEntryLeverage,
    Bars,
    Gaps,
    GapsFraction,
    SharpeRatio,
    SortinoRatio,
    CalmarRatio,
    OmegaRatio,
    AnnualizedVolatility,
    RecoveryFactor,
    PayoffRatio,
}

impl BacktestSortKey {
    fn value(self, metrics: &crate::host::pine::backtest::RowMetrics) -> Option<f64> {
        let base = &metrics.base;
        match self {
            Self::NetProfit => base.net_profit,
            Self::GrossProfit => base.gross_profit,
            Self::GrossLoss => base.gross_loss,
            Self::ClosedTrades => Some(base.closed_trades as f64),
            Self::WinRate => base.win_rate,
            Self::ProfitFactor => base.profit_factor,
            Self::AverageTrade => base.average_trade,
            Self::FinalEquity => base.final_equity,
            Self::ReturnFraction => base.return_fraction,
            Self::MaxDrawdown => base.max_drawdown,
            Self::MaxDrawdownFraction => base.max_drawdown_fraction,
            Self::AnnualizedReturn => base.annualized_return,
            Self::WorstMonthReturn => metrics.worst_month_return,
            Self::BestMonthReturn => metrics.best_month_return,
            Self::LongTrades => Some(metrics.long_trades as f64),
            Self::ShortTrades => Some(metrics.short_trades as f64),
            Self::LongNetProfit => Some(metrics.long_net_profit),
            Self::ShortNetProfit => Some(metrics.short_net_profit),
            Self::MaxConsecutiveLosses => Some(metrics.max_consecutive_losses as f64),
            Self::Exposure => Some(metrics.exposure),
            Self::MaxEffectiveLeverage => Some(metrics.max_effective_leverage),
            Self::MaxEntryLeverage => Some(metrics.max_entry_leverage),
            Self::Bars => Some(metrics.bars as f64),
            Self::Gaps => Some(metrics.gaps as f64),
            Self::GapsFraction => Some(metrics.gaps_fraction),
            Self::SharpeRatio => base.sharpe_ratio,
            Self::SortinoRatio => base.sortino_ratio,
            Self::CalmarRatio => base.calmar_ratio,
            Self::OmegaRatio => base.omega_ratio,
            Self::AnnualizedVolatility => base.annualized_volatility,
            Self::RecoveryFactor => base.recovery_factor,
            Self::PayoffRatio => base.payoff_ratio,
        }
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetBacktestParams {
    /// A job id from `degenview_start_backtest`. Without it, the jobs held are listed.
    #[schemars(length(min = 1, max = 32))]
    pub job_id: Option<String>,
    /// Order rows by this metric, largest first unless `ascending` (rows without a value last
    /// either way). Default: by market, then parameter set. Invalid rows and failed rows come after
    /// the valid ones in any order.
    pub sort_by: Option<BacktestSortKey>,
    /// With `sort_by`: smallest first. Default false (largest first).
    pub ascending: Option<bool>,
    /// Rows to skip. Default 0.
    #[schemars(range(min = 0, max = 100000))]
    pub offset: Option<u32>,
    /// Rows to return, 1 to 200. Default 50.
    #[schemars(range(min = 1, max = 200))]
    pub limit: Option<u32>,
    /// A row number from the table: return that row's full report (the shape of
    /// `degenview_get_pine_report`, `context.kind` `on_demand`) instead of the table.
    #[schemars(range(min = 0, max = 100000))]
    pub row: Option<u32>,
    /// With `row`: closed trades to skip. Default 0.
    #[schemars(range(min = 0, max = 1000000))]
    pub trades_offset: Option<u32>,
    /// With `row`: closed trades to return, 1 to 200. Default 50.
    #[schemars(range(min = 1, max = 200))]
    pub trades_limit: Option<u32>,
    /// With `row`: include the equity curve (at most 200 points). Default false.
    pub include_equity: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CancelBacktestParams {
    /// A job id from `degenview_start_backtest`.
    #[schemars(length(min = 1, max = 32))]
    pub job_id: String,
}

/// What a start request tests: a saved script, by its id, or Pine text given with the call.
enum StrategyRef {
    Saved(String),
    Source(String),
}

/// The strategy to compile: a saved script as read from the library, or the Pine text given.
enum StrategyText {
    Saved(SavedStrategy),
    Source(String),
}

/// Everything about a start request that can be checked without reading a script.
struct StartPlan {
    markets: Vec<(DataSource, String)>,
    timeframe: Timeframe,
    from_ms: i64,
    to_ms: i64,
    bars_estimate: usize,
    param_sets: Vec<InputArgs>,
    overrides: SettingOverrides,
    leverage: Option<f64>,
    maintenance_margin_rate: f64,
    split_at: Option<i64>,
    refresh_history: bool,
    funding: bool,
    keep_detail: bool,
    stop_drawdown_fraction: Option<f64>,
    windows: Option<u32>,
    monte_carlo: Option<u32>,
    magnifier: Option<Timeframe>,
    workers: usize,
    warnings: Vec<String>,
}

/// Runs times bars past which a job that keeps every row's report hints at `keep_detail=false`.
const LARGE_SWEEP_BARS: usize = 20_000_000;

fn time_arg(name: &str, text: &str) -> Result<i64, McpError> {
    parse_iso8601(text).ok_or_else(|| {
        McpError::InvalidArgument(format!(
            "{name} is not an ISO-8601 time with a zone, like 2024-01-15T00:00:00Z"
        ))
    })
}

fn positive(name: &str, value: f64) -> Result<f64, McpError> {
    if value.is_finite() && value > 0.0 && value <= 1e15 {
        Ok(value)
    } else {
        Err(McpError::InvalidArgument(format!(
            "{name} must be a positive number"
        )))
    }
}

/// A strategy's properties on a chart, for `degenview_update_pine_instance`: every setting it
/// names replaces the script's, the rest run as the script declares them.
#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PinePropertiesArgs {
    pub initial_capital: Option<f64>,
    /// Give it with `quantity_value`.
    pub quantity_type: Option<BacktestQuantity>,
    pub quantity_value: Option<f64>,
    /// Commission as a percentage of an order's value (0.1 is 0.1%).
    pub commission_percent: Option<f64>,
    /// Ticks each market and stop order fills against the strategy.
    pub slippage_ticks: Option<u32>,
    /// The most entries in one direction, 1 to 100.
    pub pyramiding: Option<u32>,
    /// Fill orders at the close of the bar that placed them (TradingView's "On bar close").
    pub process_orders_on_close: Option<bool>,
    /// `off` (default), `auto` (the longest shorter timeframe that divides the chart's evenly), or
    /// such a timeframe, like `1m` on a 15m chart. Its candles are loaded over the chart's bars, at
    /// most 375000 of the newest.
    #[schemars(length(min = 1, max = 16))]
    pub bar_magnifier: Option<String>,
}

/// The properties `given` asks for, checked as a backtest's overrides are; the magnifier's
/// timeframe is checked against the chart by the app.
pub fn strategy_properties(given: PinePropertiesArgs) -> Result<StrategyProperties, McpError> {
    let magnifier = match given.bar_magnifier.as_deref() {
        None | Some("off") => BarMagnifier::default(),
        Some("auto") => BarMagnifier {
            enabled: true,
            timeframe: None,
        },
        Some(text) => BarMagnifier {
            enabled: true,
            timeframe: Some(Timeframe::parse(text).map_err(|error| {
                McpError::InvalidArgument(format!(
                    "properties.bar_magnifier {text:?} is not off, auto or a timeframe: {error}"
                ))
            })?),
        },
    };
    // The engine holds at least one entry in a direction, whatever is asked.
    if given.pyramiding == Some(0) {
        return Err(McpError::InvalidArgument(
            "properties.pyramiding must be from 1 to 100".into(),
        ));
    }
    let overrides = setting_overrides(
        Some(BacktestOverrides {
            initial_capital: given.initial_capital,
            quantity_type: given.quantity_type,
            quantity_value: given.quantity_value,
            commission_percent: given.commission_percent,
            slippage_ticks: given.slippage_ticks,
            pyramiding: given.pyramiding,
            process_orders_on_close: given.process_orders_on_close,
        }),
        "properties",
    )?;
    Ok(StrategyProperties {
        overrides,
        magnifier,
    })
}

/// `properties` as `degenview_get_pine_instance` shows them; `None` when they are the script's own.
pub fn properties_info(properties: &StrategyProperties) -> Option<PinePropertiesInfo> {
    if properties.is_default() {
        return None;
    }
    let overrides = &properties.overrides;
    let magnifier = &properties.magnifier;
    Some(PinePropertiesInfo {
        initial_capital: overrides.initial_capital,
        quantity_type: overrides.quantity.map(|(kind, _)| {
            match kind {
                degenview_pine::strategy::QuantityType::Fixed => "fixed",
                degenview_pine::strategy::QuantityType::Cash => "cash",
                degenview_pine::strategy::QuantityType::PercentOfEquity => "percent_of_equity",
            }
            .to_owned()
        }),
        quantity_value: overrides.quantity.map(|(_, value)| value),
        commission_percent: overrides.commission_percent,
        slippage_ticks: overrides.slippage_ticks,
        pyramiding: overrides.pyramiding,
        process_orders_on_close: overrides.process_orders_on_close,
        bar_magnifier: match (magnifier.enabled, magnifier.timeframe) {
            (false, _) => "off".to_owned(),
            (true, None) => "auto".to_owned(),
            (true, Some(timeframe)) => timeframe.label(),
        },
    })
}

/// `given` checked; `name` is the argument it came in (`overrides`, `properties`), for the errors.
fn setting_overrides(
    given: Option<BacktestOverrides>,
    name: &str,
) -> Result<SettingOverrides, McpError> {
    let given = given.unwrap_or_default();
    let quantity = match (given.quantity_type, given.quantity_value) {
        (None, None) => None,
        (Some(kind), Some(value)) => Some((
            match kind {
                BacktestQuantity::Fixed => degenview_pine::strategy::QuantityType::Fixed,
                BacktestQuantity::Cash => degenview_pine::strategy::QuantityType::Cash,
                BacktestQuantity::PercentOfEquity => {
                    degenview_pine::strategy::QuantityType::PercentOfEquity
                }
            },
            positive(&format!("{name}.quantity_value"), value)?,
        )),
        _ => {
            return Err(McpError::InvalidArgument(format!(
                "{name}.quantity_type and {name}.quantity_value go together"
            )));
        }
    };
    if given
        .commission_percent
        .is_some_and(|percent| !percent.is_finite() || !(0.0..=100.0).contains(&percent))
    {
        return Err(McpError::InvalidArgument(format!(
            "{name}.commission_percent must be between 0 and 100"
        )));
    }
    if given.slippage_ticks.is_some_and(|ticks| ticks > 10_000) {
        return Err(McpError::InvalidArgument(format!(
            "{name}.slippage_ticks must be at most 10000"
        )));
    }
    if given.pyramiding.is_some_and(|pyramiding| pyramiding > 100) {
        return Err(McpError::InvalidArgument(format!(
            "{name}.pyramiding must be at most 100"
        )));
    }
    Ok(SettingOverrides {
        initial_capital: given
            .initial_capital
            .map(|capital| positive(&format!("{name}.initial_capital"), capital))
            .transpose()?,
        quantity,
        commission_percent: given.commission_percent,
        slippage_ticks: given.slippage_ticks.map(|ticks| ticks as usize),
        pyramiding: given.pyramiding.map(|pyramiding| pyramiding as usize),
        process_orders_on_close: given.process_orders_on_close,
    })
}

fn plan_start(
    params: StartBacktestParams,
    now: i64,
) -> Result<(StrategyRef, StartPlan), CallToolResult> {
    let strategy = match (params.script_id, params.source) {
        (Some(_), Some(_)) | (None, None) => {
            return Err(invalid(
                "give exactly one of script_id (a saved script) and source (Pine text)",
            ));
        }
        (_, Some(source)) if source.chars().count() > MAX_SOURCE_CHARS => {
            return Err(invalid(format!(
                "source is over {MAX_SOURCE_CHARS} characters"
            )));
        }
        (Some(id), None) => StrategyRef::Saved(id),
        (None, Some(source)) => StrategyRef::Source(source),
    };
    if params.markets.is_empty() || params.markets.len() > MAX_MARKETS {
        return Err(invalid(format!(
            "give at least 1 and at most {MAX_MARKETS} markets"
        )));
    }
    let timeframe = parse_timeframe(&params.timeframe)?;
    let step = timeframe.nominal_ms();
    let to_ms = match &params.to {
        Some(to) => time_arg("to", to).map_err(|error| failure(&error))?,
        None => now,
    };
    // A period cannot reach past now: there are no bars there to test.
    let to_ms = to_ms.min(now);
    let from_ms = time_arg("from", &params.from).map_err(|error| failure(&error))?;
    if from_ms >= to_ms {
        return Err(invalid("from must be before to"));
    }
    let bars_estimate = if step > 0 {
        ((to_ms - from_ms) / step) as usize
    } else {
        0
    };
    if bars_estimate == 0 {
        return Err(invalid("the period is shorter than one bar"));
    }
    if bars_estimate > MAX_BACKTEST_BARS {
        return Err(invalid(format!(
            "the period holds about {bars_estimate} bars at {}; at most {MAX_BACKTEST_BARS} per \
             market are tested. Shorten the period or use a longer timeframe",
            timeframe.label()
        )));
    }
    let magnifier = params
        .magnifier
        .as_deref()
        .map(parse_timeframe)
        .transpose()?;
    if let Some(magnifier) = magnifier {
        if let Some(problem) = magnifier_problem(timeframe, magnifier) {
            return Err(invalid(problem));
        }
        let candles = magnifier_estimate(magnifier, from_ms, to_ms);
        let markets = params.markets.len().max(1);
        if candles.saturating_mul(markets) > MAX_MAGNIFIER_BARS {
            return Err(invalid(format!(
                "the period holds about {candles} magnifier candles at {} per market, {markets} \
                 markets; at most {MAX_MAGNIFIER_BARS} are loaded per job. Shorten the period, \
                 use fewer markets or a longer magnifier timeframe",
                magnifier.label()
            )));
        }
    }
    let split_at = params
        .split_at
        .as_deref()
        .map(|at| time_arg("split_at", at))
        .transpose()
        .map_err(|error| failure(&error))?;
    if split_at.is_some_and(|at| at <= from_ms || at >= to_ms) {
        return Err(invalid("split_at must lie inside the period"));
    }
    if params.windows.is_some_and(|n| !(2..=24).contains(&n)) {
        return Err(invalid("windows must be between 2 and 24"));
    }
    if params
        .monte_carlo
        .is_some_and(|n| !(100..=10_000).contains(&n))
    {
        return Err(invalid("monte_carlo must be between 100 and 10000"));
    }
    let workers = match params.workers {
        None => default_workers(),
        Some(n) if (1..=MAX_WORKERS as u32).contains(&n) => n as usize,
        Some(_) => {
            return Err(invalid(format!(
                "workers must be between 1 and {MAX_WORKERS}"
            )));
        }
    };
    if params
        .leverage
        .is_some_and(|leverage| !leverage.is_finite() || !(1.0..=125.0).contains(&leverage))
    {
        return Err(invalid("leverage must be between 1 and 125"));
    }
    let maintenance_margin_rate = params
        .maintenance_margin_rate
        .unwrap_or(DEFAULT_MAINTENANCE_MARGIN);
    if !(maintenance_margin_rate > 0.0 && maintenance_margin_rate < 1.0) {
        return Err(invalid(
            "maintenance_margin_rate must be a fraction between 0 and 1",
        ));
    }
    if params
        .stop_drawdown_fraction
        .is_some_and(|fraction| !valid_stop_drawdown(fraction))
    {
        return Err(invalid(
            "stop_drawdown_fraction must be a fraction above 0 and at most 1",
        ));
    }
    let mut seen = HashSet::new();
    let mut markets = Vec::new();
    for market in &params.markets {
        let source = market.source.data_source();
        if matches!(source, DataSource::Formula | DataSource::Custom) {
            return Err(invalid(
                "backtests run on a provider's own history: formula and custom markets are not supported",
            ));
        }
        let instrument = market_item(source, &market.symbol)
            .map_err(|reason| {
                invalid(format!(
                    "{} {}: {reason}",
                    market.symbol,
                    crate::mcp::market::source_id(source)
                ))
            })?
            .instrument;
        if seen.insert(instrument.key()) {
            markets.push((source, instrument.symbol.clone()));
        }
    }
    let param_sets = params.param_sets.unwrap_or_else(|| vec![InputArgs::new()]);
    if param_sets.is_empty() {
        return Err(invalid(
            "param_sets is empty; leave it out for the defaults",
        ));
    }
    let rows = markets.len() * param_sets.len();
    if rows > MAX_ROWS_PER_JOB {
        return Err(invalid(format!(
            "{} markets times {} parameter sets is {rows} runs; at most {MAX_ROWS_PER_JOB} per job",
            markets.len(),
            param_sets.len()
        )));
    }
    let mut warnings = Vec::new();
    // Every row's report is kept while the rows run on many threads at once: a big sweep that
    // did not choose may want to keep only the metrics.
    if params.keep_detail.is_none() && rows.saturating_mul(bars_estimate) > LARGE_SWEEP_BARS {
        warnings.push(format!(
            "large sweep ({rows} runs of about {bars_estimate} bars): consider keep_detail=false \
             to save memory"
        ));
    }
    let plan = StartPlan {
        markets,
        timeframe,
        from_ms,
        to_ms,
        bars_estimate,
        param_sets,
        overrides: setting_overrides(params.overrides, "overrides")
            .map_err(|error| failure(&error))?,
        leverage: params.leverage,
        maintenance_margin_rate,
        split_at,
        refresh_history: params.refresh_history.unwrap_or(false),
        funding: params.funding.unwrap_or(true),
        keep_detail: params.keep_detail.unwrap_or(true),
        stop_drawdown_fraction: params.stop_drawdown_fraction,
        windows: params.windows,
        monte_carlo: params.monte_carlo,
        magnifier,
        workers,
        warnings,
    };
    Ok((strategy, plan))
}

/// An input as the client wrote it, for the row's `inputs`.
fn arg_json(arg: &InputArg) -> serde_json::Value {
    match arg {
        InputArg::Bool(flag) => serde_json::json!(flag),
        InputArg::Number(number) => serde_json::Value::Number(number.clone()),
        InputArg::Text(text) => serde_json::json!(text),
    }
}

/// A saved script to test: its id, source and name.
struct SavedStrategy {
    id: String,
    source: String,
    name: String,
}

/// Reads the saved script `id` from the library. Blocking.
fn read_strategy(store: &mut ScriptStore, id: &str) -> Result<SavedStrategy, McpError> {
    let script = find_script(store, id)?;
    if script.script_type == ScriptType::Library {
        return Err(McpError::Unsupported(format!(
            "'{}' is a library, not a strategy",
            script.name
        )));
    }
    if script.source.chars().count() > MAX_SOURCE_CHARS {
        return Err(McpError::ResourceLimit(format!(
            "The source is over {MAX_SOURCE_CHARS} characters"
        )));
    }
    Ok(SavedStrategy {
        id: script.id,
        source: script.source,
        name: script.name,
    })
}

/// The compiled job: compiles the strategy and checks every parameter set against its inputs.
/// Blocking; needs no script library.
fn build_spec(
    plan: StartPlan,
    strategy: StrategyText,
    own_data_allowed: bool,
) -> Result<JobSpec, McpError> {
    let (script_id, source, name) = match strategy {
        StrategyText::Saved(saved) => (Some(saved.id), saved.source, Some(saved.name)),
        StrategyText::Source(source) => (None, source, None),
    };
    let program = compile_strategy(&source).map_err(|diagnostic| {
        if diagnostic.code == "BACKTEST001" {
            return McpError::InvalidArgument(diagnostic.message);
        }
        McpError::CompilationFailed(format!(
            "The script does not compile (first error: {} at line {}: {}). Compile it for the full list",
            diagnostic.code, diagnostic.range.start.line, diagnostic.message
        ))
    })?;
    let mut param_sets: Vec<HashMap<String, InputValue>> = Vec::new();
    let mut param_json = Vec::new();
    for (index, args) in plan.param_sets.iter().enumerate() {
        let changes =
            parse_input_args(&program.input_schema, args).map_err(|error| match error {
                McpError::InvalidArgument(message) => {
                    McpError::InvalidArgument(format!("param_sets[{index}]: {message}"))
                }
                other => other,
            })?;
        let mut inputs = HashMap::new();
        merge_input_changes(&program.input_schema, &mut inputs, changes);
        param_sets.push(inputs);
        param_json.push(
            args.iter()
                .filter_map(|(id, arg)| arg.as_ref().map(|arg| (id.clone(), arg_json(arg))))
                .collect::<BTreeMap<_, _>>(),
        );
    }
    let script_name = name.unwrap_or_else(|| program.declaration.title.clone());
    let source_hash = hash_source(&source);
    // The Monte Carlo's seed: what the job is, so the same job draws the same figures.
    let seed = job_seed(&format!(
        "{source_hash}|{:?}|{}|{}|{}|{}|{param_json:?}",
        plan.markets,
        plan.timeframe.label(),
        plan.from_ms,
        plan.to_ms,
        plan.split_at.unwrap_or(0),
    ));
    Ok(JobSpec {
        source_hash,
        program,
        script_id,
        script_name,
        markets: plan.markets,
        timeframe: plan.timeframe,
        from_ms: plan.from_ms,
        to_ms: plan.to_ms,
        param_sets,
        param_json,
        overrides: plan.overrides,
        leverage: plan.leverage,
        maintenance_margin_rate: plan.maintenance_margin_rate,
        split_at: plan.split_at,
        own_data_allowed,
        refresh_history: plan.refresh_history,
        funding: plan.funding,
        keep_detail: plan.keep_detail,
        stop_drawdown_fraction: plan.stop_drawdown_fraction,
        robustness: RobustnessOptions {
            windows: plan.windows,
            monte_carlo: plan.monte_carlo,
            seed,
        },
        magnifier: plan.magnifier,
        workers: plan.workers,
        warnings: plan.warnings,
    })
}

fn status_of(status: JobStatus) -> BacktestStatus {
    match status {
        JobStatus::Queued => BacktestStatus::Queued,
        JobStatus::LoadingData => BacktestStatus::LoadingData,
        JobStatus::Running => BacktestStatus::Running,
        JobStatus::Done => BacktestStatus::Done,
        JobStatus::Failed => BacktestStatus::Failed,
        JobStatus::Cancelled => BacktestStatus::Cancelled,
    }
}

fn market_label(source: DataSource, symbol: &str) -> String {
    market_item(source, symbol)
        .map(|item| item.instrument.key())
        .unwrap_or_else(|_| format!("{}:{symbol}", crate::mcp::market::source_id(source)))
}

/// A row's number in the table: markets in the order given, parameter sets within each.
fn row_number(job: &BacktestJob, row: &RowResult) -> usize {
    row.market * job.param_json.len() + row.param_set
}

/// Valid rows, then invalid ones, then failed ones.
fn class(row: &RowResult) -> u8 {
    match &row.outcome {
        Ok(outcome) if outcome.valid => 0,
        Ok(_) => 1,
        Err(_) => 2,
    }
}

fn metric_of(row: &RowResult, key: BacktestSortKey) -> Option<f64> {
    row.outcome
        .as_ref()
        .ok()
        .and_then(|outcome| key.value(&outcome.metrics))
}

/// The rows in the order a table shows them. The state keeps them as they finished, which
/// depends on timing.
fn ordered<'a>(
    job: &BacktestJob,
    state: &'a JobState,
    sort_by: Option<BacktestSortKey>,
    ascending: bool,
) -> Vec<&'a RowResult> {
    let mut rows: Vec<&RowResult> = state.rows.iter().collect();
    rows.sort_by(|a, b| {
        class(a)
            .cmp(&class(b))
            .then_with(|| match sort_by {
                None => Ordering::Equal,
                Some(key) => match (metric_of(a, key), metric_of(b, key)) {
                    (Some(a), Some(b)) if ascending => a.total_cmp(&b),
                    (Some(a), Some(b)) => b.total_cmp(&a),
                    (Some(_), None) => Ordering::Less,
                    (None, Some(_)) => Ordering::Greater,
                    (None, None) => Ordering::Equal,
                },
            })
            .then_with(|| row_number(job, a).cmp(&row_number(job, b)))
    });
    rows
}

fn row_info(job: &BacktestJob, row: &RowResult) -> BacktestRowInfo {
    let (source, symbol) = &job.markets[row.market];
    let common = |valid, reasons, warnings, metrics, liquidations, error| BacktestRowInfo {
        row: row_number(job, row),
        market: market_label(*source, symbol),
        param_set: row.param_set,
        inputs: job.param_json[row.param_set].clone(),
        valid,
        invalid_reasons: reasons,
        warnings,
        metrics,
        liquidations,
        error,
        stopped_at_bar: None,
        stopped_at: None,
        magnifier: row
            .outcome
            .as_ref()
            .ok()
            .and_then(|outcome| outcome.magnifier.clone()),
    };
    let mut info = match &row.outcome {
        Ok(outcome) => common(
            outcome.valid,
            outcome.invalid_reasons.clone(),
            outcome.warnings.clone(),
            Some(outcome.metrics.clone()),
            outcome.liquidations.map(|found| BacktestLiquidations {
                count: found.count,
                first_time: found.first_time.map(iso8601),
            }),
            None,
        ),
        Err(reason) => common(
            false,
            Vec::new(),
            Vec::new(),
            None,
            None,
            Some(reason.clone()),
        ),
    };
    if let Ok(outcome) = &row.outcome
        && let Some(bar) = outcome.stopped_at_bar
    {
        info.stopped_at_bar = Some(bar);
        // The metrics cover the bars up to the one the run stopped after.
        info.stopped_at = Some(iso8601(outcome.metrics.last_bar_time));
    }
    info
}

fn not_found_job(id: &str) -> McpError {
    McpError::NotFound(format!(
        "No backtest job {id} is held (jobs are kept for two hours and at most {MAX_JOBS} at a \
         time). degenview_get_backtest without a job_id lists them"
    ))
}

fn unavailable(reason: &str, job_id: &str, row: usize, offset: usize) -> PineReportResult {
    PineReportResult {
        workspace_id: String::new(),
        chart_id: job_id.to_owned(),
        instance_id: row.to_string(),
        available: false,
        reason: Some(reason.to_owned()),
        context: None,
        metrics: None,
        settings: None,
        trades: Vec::new(),
        trades_total: 0,
        trades_offset: offset,
        open_trades: Vec::new(),
        equity_curve: Vec::new(),
        equity_points_total: 0,
    }
}

impl DegenViewMcp {
    fn still_allowed_backtests(
        &self,
        client: &ClientIdentity,
        permission: Permission,
    ) -> Result<(), CallToolResult> {
        if self.shared.allows(&client.id, permission) {
            Ok(())
        } else {
            Err(failure(&McpError::PermissionDenied(denial_message(
                permission,
                self.shared.missing_in(&client.id, permission),
            ))))
        }
    }

    /// A job whose runs reached the user's own data is shown only to a credential that may read
    /// it, whoever started the job. `reads_own_data` must come from the same lock of the job's
    /// state as the rows shown, so a row that reached own data is never shown unchecked.
    fn may_see_rows(
        &self,
        client: &ClientIdentity,
        reads_own_data: bool,
    ) -> Result<(), CallToolResult> {
        let permission = Permission::DataSourcesRead;
        if !reads_own_data || self.shared.allows(&client.id, permission) {
            return Ok(());
        }
        Err(failure(&McpError::PermissionDenied(format!(
            "This job's script reads your own data through request.security. {}",
            denial_message(permission, self.shared.missing_in(&client.id, permission))
        ))))
    }

    /// The job's script as `client` may see it: a saved script's id and name only with
    /// pine.scripts.list (they name something in the library); else no id, an empty name and,
    /// in a row's report, `script_status` `unknown`. The
    /// title of Pine text given with the call is shown to every reader of the job.
    fn script_shown(&self, client: &ClientIdentity, job: &BacktestJob) -> (Option<String>, String) {
        if job.script_id.is_none() || self.shared.allows(&client.id, Permission::PineScriptsList) {
            (job.script_id.clone(), job.script_name.clone())
        } else {
            (None, String::new())
        }
    }

    /// The report of one finished row, built outside the job's lock.
    async fn row_report(
        &self,
        client: &ClientIdentity,
        job: &BacktestJob,
        row: usize,
        params: &GetBacktestParams,
    ) -> Result<BacktestRowReport, CallToolResult> {
        let sets = job.param_json.len();
        let (market, param_set) = (row / sets, row % sets);
        let trades_limit = params.trades_limit.map_or(DEFAULT_ROW_PAGE, |n| n as usize);
        if !(1..=MAX_TRADES_PAGE).contains(&trades_limit) {
            return Err(invalid(format!(
                "trades_limit must be between 1 and {MAX_TRADES_PAGE}"
            )));
        }
        let trades_offset = params.trades_offset.unwrap_or(0) as usize;
        let (outcome, total, status) = {
            let state = job.state();
            self.may_see_rows(client, state.reads_own_data)?;
            let found = state
                .rows
                .iter()
                .find(|candidate| candidate.market == market && candidate.param_set == param_set)
                .map(|candidate| match &candidate.outcome {
                    Ok(outcome) => Ok((
                        (
                            outcome.report.clone(),
                            outcome.equity_points_total,
                            outcome.raw_base.clone(),
                            outcome.months.clone(),
                            outcome.funding_applied,
                            outcome.rebuildable,
                        ),
                        outcome.metrics.bars,
                        outcome.metrics.first_bar_time,
                        outcome.metrics.last_bar_time,
                    )),
                    Err(reason) => Err(reason.clone()),
                });
            (found, state.total, state.status)
        };
        let range = |first: i64, last: i64| BacktestRange {
            from: iso8601(first),
            to: iso8601(last),
        };
        let empty_range = range(job.from_ms, job.to_ms);
        let wrap =
            |report: PineReportResult, range: BacktestRange, bars: usize| BacktestRowReport {
                report,
                range,
                bar_count: bars,
                funding_applied: false,
                detail_differs: false,
                months: None,
            };
        let (report, bars, first, last) = match outcome {
            None if row < total => {
                let reason = match status {
                    JobStatus::Cancelled => "the job was cancelled",
                    JobStatus::Failed => "the job failed",
                    JobStatus::Done => "the job ended without it",
                    _ => {
                        return Err(failure(&McpError::NotFound(format!(
                            "Row {row} has not finished yet; poll the job"
                        ))));
                    }
                };
                return Err(failure(&McpError::NotFound(format!(
                    "Row {row} did not run: {reason}"
                ))));
            }
            None => {
                return Err(failure(&McpError::NotFound(format!(
                    "The job has rows 0 to {}",
                    total.saturating_sub(1)
                ))));
            }
            Some(Err(reason)) => {
                return Ok(wrap(
                    unavailable(
                        &format!("This row failed: {reason}"),
                        &job.id,
                        row,
                        trades_offset,
                    ),
                    empty_range,
                    0,
                ));
            }
            Some(Ok(found)) => found,
        };
        let (report, equity_points_total, metrics, months, funding_applied, rebuildable) = report;
        // A light job's row has no report kept: run it again (off the async threads, under the
        // script-job limit), keeping the result on the row for the next read.
        let mut detail_differs = false;
        let report = match report {
            None if rebuildable => {
                let state = job.state_handle();
                let rebuilt = self
                    .pine_task(client, Permission::PineBacktestsRun, move || {
                        Ok(rebuild_row_detail(&state, market, param_set))
                    })
                    .await?;
                // The rerun may have read the user's own data: check again for what is shown.
                self.may_see_rows(client, job.state().reads_own_data)?;
                match rebuilt {
                    Ok(rebuilt) => {
                        detail_differs = rebuilt.differs;
                        Some(rebuilt.report)
                    }
                    Err(reason) => {
                        return Ok(BacktestRowReport {
                            months: Some(months),
                            ..wrap(
                                unavailable(
                                    &format!("The detail could not be rebuilt: {reason}"),
                                    &job.id,
                                    row,
                                    trades_offset,
                                ),
                                range(first, last),
                                bars,
                            )
                        });
                    }
                }
            }
            other => other,
        };
        let Some(report) = report else {
            return Ok(BacktestRowReport {
                months: Some(months),
                ..wrap(
                    unavailable(
                        "Too many trades to keep this row's report (for the row or the job); its metrics stand",
                        &job.id,
                        row,
                        trades_offset,
                    ),
                    range(first, last),
                    bars,
                )
            });
        };
        let detail = report_detail(
            &report,
            trades_offset,
            trades_limit,
            params.include_equity.unwrap_or(false),
        );
        let (source, symbol) = &job.markets[market];
        let (script_id, script_name) = self.script_shown(client, job);
        // A hidden saved script's status would tell whether it was edited or deleted since.
        let script_status = if job.script_id.is_some() && script_id.is_none() {
            ScriptStatus::Unknown
        } else {
            self.script_status(
                client,
                Permission::PineBacktestsRun,
                script_id.clone(),
                job.source_hash.clone(),
            )
            .await
        };
        let context = PineReportContext {
            kind: ReportSource::OnDemand,
            script_id,
            script_name,
            source_hash: job.source_hash.clone(),
            script_status,
            instrument: market_label(*source, symbol),
            timeframe: job.timeframe.label(),
            bar_count: bars,
            inputs: job.param_json[param_set].clone(),
        };
        let report = PineReportResult {
            available: true,
            reason: None,
            context: Some(context),
            // The stored report's equity is thinned; its figures were taken from the whole curve
            // when the row finished, as the table shows them.
            metrics: Some(metrics),
            settings: Some(detail.settings),
            trades: detail.trades,
            trades_total: detail.trades_total,
            open_trades: detail.open_trades,
            equity_curve: detail.equity_curve,
            // The stored curve was thinned when the row finished; this is its length before.
            equity_points_total,
            ..unavailable("", &job.id, row, trades_offset)
        };
        Ok(BacktestRowReport {
            funding_applied,
            detail_differs,
            months: Some(months),
            ..wrap(report, range(first, last), bars)
        })
    }
}

/// What the job's numbers say of funding and leave out: which perpetual futures (`.P`) include
/// their funding and which do not, once their history is in (`funded`, per market), and mark price
/// when it was given a leverage.
fn notes(job: &BacktestJob, funded: &[bool]) -> Vec<String> {
    let perpetuals = || {
        job.markets
            .iter()
            .zip(funded)
            .filter(|((source, symbol), _)| {
                crate::service::binance_perpetual_pair(*source, symbol).is_some()
            })
    };
    let named = |with: bool| {
        perpetuals()
            .filter(|(_, funded)| **funded == with)
            .map(|((_, symbol), _)| symbol.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let (included, missing) = (named(true), named(false));
    [
        (!included.is_empty()).then(|| format!("{FUNDING_INCLUDED_NOTE} {included}.")),
        (!included.is_empty()).then(|| FUNDING_TIMING_NOTE.to_owned()),
        (!missing.is_empty()).then(|| format!("{FUNDING_MISSING_NOTE} {missing}.")),
        job.leverage.map(|_| MARK_PRICE_NOTE.to_owned()),
    ]
    .into_iter()
    .flatten()
    .collect()
}

impl GetBacktestResult {
    fn empty() -> Self {
        Self {
            jobs: None,
            job_id: None,
            status: None,
            done: None,
            total: None,
            warnings: None,
            notes: Some(Vec::new()),
            rows: None,
            rows_total: None,
            row_report: None,
        }
    }
}

#[tool_router(router = backtest_router, vis = "pub(in crate::mcp)")]
impl DegenViewMcp {
    #[tool(
        name = "degenview_start_backtest",
        description = "Run a Pine strategy headlessly, in the background, over 1 to 8 markets and a list of input sets for a period, with no chart. Returns a job_id at once; poll degenview_get_backtest for the table of metrics (one row per market and input set), then read one row in full with its `row`. History is loaded from the provider (up to 300000 bars per market) and kept on disk, so a later job over the same period fetches only the bars it lacks (`refresh_history` loads it again); the run touches no chart, saved script, paper account or alert. markets times param_sets is at most 200. `keep_detail=false` keeps only each row's metrics, which saves memory on big sweeps; a row's report is then rebuilt on request by running it again (the job keeps each market's bars in memory while it is retained, up to 2 hours, and its notes warn if the rebuilt detail differs from the table). `stop_drawdown_fraction` ends a row's run once its equity falls that fraction from its peak, or to zero (equity before funding), so a wide search skips the rest of hopeless rows; such a row is invalid (stopped_early), measured over the bars it ran, and says where it stopped. `magnifier` (a shorter timeframe, like 1m for 15m) fills orders inside each bar along its candles, as TradingView's bar magnifier does, and rows that used it name it; for a Binance perpetual a magnifier in seconds uses its spot pair's candles. `windows` (2 to 24 walk-forward windows) and `monte_carlo` (100 to 10000 resamples of each row's trades, seeded from the job's script, markets, period and inputs and the row, so the same job gives the same figures; at most 20000000 trade draws per row) add robustness figures to each row's metrics, and once the job ends every row gets neighbour_profitable_share, the share of its nearest numeric parameter sets that are profitable. `leverage` is the exchange's leverage: rows that would be liquidated at it, or whose entries take a position larger than it allows, are invalid; so are rows whose account is wiped out, and rows of a market that trades around the clock (crypto) whose history has gaps (other markets' closed hours are no gaps); invalid rows sort last. On its entry bar a position is checked for liquidation only when it filled at the bar's open. One row (a market with one input set) may read at most 8 distinct request.security series (past that, that row fails), and a script that reads the user's own data needs data_sources.read. Binance perpetuals (.P) include their funding payments from Binance's funding rates unless `funding` is false; each row gives its `funding` and `net_profit_without_funding`, and a row's detail stays the raw report the chart would show. Funding is timed to the bar (a position pays the events from the open of the bar it filled in), and liquidation is checked before funding. Liquidation uses last prices, not mark price; the job's notes say which markets include funding and what is left out. Rows run on up to `workers` threads at once (default: the machine's threads minus two); the results do not depend on it. One job runs at a time; up to 8 jobs are kept, finished ones for two hours. Saved scripts need pine.scripts.read too.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    async fn start_backtest(
        &self,
        Caller(client): Caller,
        Parameters(params): Parameters<StartBacktestParams>,
    ) -> Result<Json<StartBacktestResult>, CallToolResult> {
        let (strategy, plan) = plan_start(params, now_ms())?;
        let (total_rows, bars_estimate) = (
            plan.markets.len() * plan.param_sets.len(),
            plan.bars_estimate,
        );
        // A saved script is read from the library, which needs its own grant; `pine_job` asks
        // for it again once the read is done.
        let permission = match strategy {
            StrategyRef::Saved(_) => Permission::PineScriptsRead,
            StrategyRef::Source(_) => Permission::PineBacktestsRun,
        };
        self.still_allowed_backtests(&client, permission)?;
        let own_data_allowed = self.shared.allows(&client.id, Permission::DataSourcesRead);
        let spec = match strategy {
            StrategyRef::Saved(id) => {
                self.pine_job(&client, permission, move |store| {
                    let saved = read_strategy(store, &id)?;
                    build_spec(plan, StrategyText::Saved(saved), own_data_allowed)
                })
                .await?
            }
            // Pine text needs no library: the start works while it is unavailable.
            StrategyRef::Source(source) => {
                self.pine_task(&client, permission, move || {
                    build_spec(plan, StrategyText::Source(source), own_data_allowed)
                })
                .await?
            }
        };
        // The credential may have lost its grant while the script compiled.
        self.still_allowed_backtests(&client, Permission::PineBacktestsRun)?;
        let job_id = self
            .shared
            .backtests()
            .start(spec, &client.id)
            .map_err(|error| failure(&error))?;
        Ok(Json(StartBacktestResult {
            job_id,
            total_rows,
            bars_estimate_per_market: bars_estimate,
        }))
    }

    #[tool(
        name = "degenview_get_backtest",
        description = "Read backtest jobs. Without job_id: the jobs held. With job_id: the job's status (queued, loading_data, running, done, failed, cancelled), progress, warnings, notes (which perpetuals include funding and which do not, and mark price with a leverage) and a table of rows, one per market and input set, with metrics (those of degenview_get_pine_report, stats per calendar year and more), valid, invalid_reasons and warnings, liquidations (when a leverage was given) or the error that failed the row. Rows are ordered by market, then input set, or by `sort_by` largest first (smallest with `ascending`); invalid rows and failed rows always come after valid ones. A job whose script read the user's own data is shown only to a credential with data_sources.read, and a saved script's id and name only to one with pine.scripts.list. Rows appear as they finish, so poll until the status is done. With job_id and row: that row's full report in the shape of degenview_get_pine_report (context.kind on_demand) plus the return of each calendar month, with a page of trades and optionally the equity curve. Nothing is run by this call, except that a row of a job started with keep_detail=false is run again to rebuild its report, which may load request.security data from the provider (once while the job's memory budget holds it; the notes say when the rebuilt report differs from the table; if too many script requests are running the call fails and can be repeated).",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn get_backtest(
        &self,
        Caller(client): Caller,
        Parameters(params): Parameters<GetBacktestParams>,
    ) -> Result<Json<GetBacktestResult>, CallToolResult> {
        let registry = self.shared.backtests();
        let Some(job_id) = params.job_id.as_deref() else {
            if params.row.is_some() {
                return Err(invalid("row needs a job_id"));
            }
            let jobs = registry
                .list()
                .iter()
                .map(|job| {
                    let (script_id, script_name) = self.script_shown(&client, job);
                    let state = job.state();
                    BacktestJobInfo {
                        job_id: job.id.clone(),
                        status: status_of(state.status),
                        done: state.done,
                        total: state.total,
                        created_at: iso8601(job.created_ms),
                        script_id,
                        script_name,
                        markets: job.markets.len(),
                    }
                })
                .collect();
            return Ok(Json(GetBacktestResult {
                jobs: Some(jobs),
                ..GetBacktestResult::empty()
            }));
        };
        let limit = params.limit.map_or(DEFAULT_ROW_PAGE, |n| n as usize);
        if !(1..=MAX_ROW_PAGE).contains(&limit) {
            return Err(invalid(format!(
                "limit must be between 1 and {MAX_ROW_PAGE}"
            )));
        }
        let job = registry
            .get(job_id.trim())
            .ok_or_else(|| failure(&not_found_job(job_id)))?;
        if let Some(row) = params.row {
            let report = self
                .row_report(&client, &job, row as usize, &params)
                .await?;
            let funded = job.state().funded_markets.clone();
            let mut notes = notes(&job, &funded);
            if report.funding_applied {
                notes.push(DETAIL_FUNDING_NOTE.to_owned());
            }
            if report.detail_differs {
                notes.push(DIFFERS_NOTE.to_owned());
            }
            return Ok(Json(GetBacktestResult {
                row_report: Some(report),
                notes: Some(notes),
                ..GetBacktestResult::empty()
            }));
        }
        let offset = params.offset.unwrap_or(0) as usize;
        let state = job.state();
        self.may_see_rows(&client, state.reads_own_data)?;
        let ascending = params.ascending.unwrap_or(false);
        let rows: Vec<BacktestRowInfo> = ordered(&job, &state, params.sort_by, ascending)
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|row| row_info(&job, row))
            .collect();
        Ok(Json(GetBacktestResult {
            job_id: Some(job.id.clone()),
            status: Some(status_of(state.status)),
            done: Some(state.done),
            total: Some(state.total),
            warnings: Some(state.warnings.clone()),
            rows_total: Some(state.rows.len()),
            rows: Some(rows),
            notes: Some(notes(&job, &state.funded_markets)),
            ..GetBacktestResult::empty()
        }))
    }

    #[tool(
        name = "degenview_cancel_backtest",
        description = "Stop a backtest job this credential started; another credential's job answers as not found. Rows already finished stay readable with degenview_get_backtest; no further row starts. A market whose history is being loaded finishes loading first, then the job stops. A job that has already ended keeps its table; a light job's (keep_detail=false) rebuilds of row details stop, and its rows' details are no longer rebuilt. Safe to repeat.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn cancel_backtest(
        &self,
        Caller(client): Caller,
        Parameters(params): Parameters<CancelBacktestParams>,
    ) -> Result<Json<CancelBacktestResult>, CallToolResult> {
        let job = self
            .shared
            .backtests()
            .cancel(params.job_id.trim(), &client.id)
            .ok_or_else(|| failure(&not_found_job(&params.job_id)))?;
        let state = job.state();
        Ok(Json(CancelBacktestResult {
            job_id: job.id.clone(),
            status: status_of(state.status),
            done: state.done,
            total: state.total,
            notes: notes(&job, &state.funded_markets),
        }))
    }
}
