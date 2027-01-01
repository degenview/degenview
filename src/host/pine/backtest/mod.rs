//! Headless strategy backtests: a strategy script run over a series of bars with no chart, no UI
//! thread and no side effects, its declared settings replaceable per run.

mod detail;
mod early_stop;
mod funding;
mod history_cache;
#[cfg(test)]
mod light_tests;
mod liquidation;
mod magnify;
mod metrics;
mod rerun;
mod robustness;
mod run;
#[cfg(test)]
mod tests;

#[cfg(test)]
pub use detail::MAX_EQUITY_POINTS;
pub use detail::{MAX_TRADES_PAGE, report_detail};
#[cfg(test)]
pub use liquidation::{Liquidations, liquidations};
pub use metrics::{MonthReturn, RowMetrics};
#[cfg(test)]
pub use metrics::{PeriodStats, base_metrics, month_returns, row_metrics};
mod job;
pub use early_stop::valid_fraction as valid_stop_drawdown;
pub use history_cache::{CACHE_UNAVAILABLE, HistoryCache, cached_range_fetch};
pub use job::{
    FundingFetch, JobSpec, JobState, JobStatus, MAX_BACKTEST_BARS, MAX_WORKERS, RangeFetch,
    RowResult, SecurityFactory, default_workers, kline_security_factory, provider_funding_fetch,
    provider_range_fetch, run_job,
};
pub use magnify::{
    MAX_MAGNIFIER_BARS, MAX_MARKETS, magnifier_estimate, magnifier_problem, spot_proxy,
};
pub use rerun::rebuild_row_detail;
pub use robustness::{RobustnessOptions, job_seed};
pub use run::compile_strategy;
#[cfg(test)]
pub use run::run_one;
