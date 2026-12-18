//! Detail on demand for a light job (`keep_detail=false`): the job keeps what it needs to run one
//! row again (the compiled program, the inputs, the overrides, each market's bars and the
//! `request.security` factory) and rebuilds that row's report when it is asked for. The rebuilt
//! report is kept on the row, so a second read is a lookup, while the job's trade budget
//! ([`MAX_JOB_DETAILED_TRADES`]) holds it; past that each read runs the row again.

use super::job::{
    Capped, JobSpec, JobState, MAX_JOB_DETAILED_TRADES, OWN_DATA_REASON, RowSeries,
    SecurityFactory, TradeBudget, too_many_series, trim_report,
};
use super::run::run_stopping;
use crate::mcp::types::PineReportMetrics;
use crate::model::pine::strategy_properties::SettingOverrides;
use degenview_market_core::lock::lock;
use degenview_market_core::market::session::SessionMode;
use degenview_market_core::{DataSource, Kline, Timeframe};
use degenview_pine::compiler::program::{CompiledProgram, InputValue, SymbolInfo};
use degenview_pine::runtime::support::SecurityDataProvider;
use degenview_pine::strategy::StrategyReport;
use degenview_pine::strategy::magnifier::Magnifier;
use degenview_pine::syntax::token::DiagnosticCategory;
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::super::SeriesHold;

/// A row of the job: its market and parameter set.
type RowKey = (usize, usize);

/// What one row's run needs, kept by a light job once it has ended.
pub struct RerunContext {
    program: CompiledProgram,
    param_sets: Vec<HashMap<String, InputValue>>,
    overrides: SettingOverrides,
    timeframe: Timeframe,
    markets: Vec<(DataSource, String)>,
    bars: Vec<Option<Arc<Vec<Kline>>>>,
    security: SecurityFactory,
    /// Each market's bar magnifier, when the job had one: a rerun fills orders as the run did.
    magnifiers: Vec<Option<Arc<Magnifier>>>,
    /// The job's early stop: a rerun stops where the run did.
    stop_drawdown: Option<f64>,
    /// Whether the job's starter may read the user's own data, as when the job ran.
    own_data_allowed: bool,
    /// The trades the rebuilt reports kept on the rows may hold between them.
    budget: TradeBudget,
    /// One gate per row, held while the row is being rebuilt: two reads of the same row run it
    /// once, different rows rebuild in parallel.
    gates: Mutex<HashMap<RowKey, Arc<Mutex<()>>>>,
    /// Set when the job is cancelled after it ended, or the server stops: a rebuild under way
    /// stops and no further one runs.
    cancel: Arc<AtomicBool>,
}

/// A rerun's report and whether it read the user's own data.
struct Rerun {
    report: StrategyReport,
    read_own_data: bool,
}

impl RerunContext {
    pub(super) fn new(
        spec: JobSpec,
        bars: Vec<Option<Vec<Kline>>>,
        security: SecurityFactory,
        magnifiers: Vec<Option<Arc<Magnifier>>>,
    ) -> Self {
        Self {
            program: spec.program,
            param_sets: spec.param_sets,
            overrides: spec.overrides,
            timeframe: spec.timeframe,
            markets: spec.markets,
            bars: bars.into_iter().map(|bars| bars.map(Arc::new)).collect(),
            security,
            magnifiers,
            stop_drawdown: spec.stop_drawdown_fraction,
            own_data_allowed: spec.own_data_allowed,
            budget: TradeBudget::new(MAX_JOB_DETAILED_TRADES),
            gates: Mutex::new(HashMap::new()),
            cancel: Arc::default(),
        }
    }

    /// Stops the rebuild under way, if any, and every later one.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    /// A context whose rebuilt reports may keep `trades` between them, so a test can make it
    /// small.
    #[cfg(test)]
    pub(super) fn with_budget(mut self, trades: usize) -> Self {
        self.budget = TradeBudget::new(trades);
        self
    }

    fn gate(&self, market: usize, param_set: usize) -> Arc<Mutex<()>> {
        Arc::clone(lock(&self.gates).entry((market, param_set)).or_default())
    }

    /// Runs the row again exactly as the job did, its report trimmed as a kept report is.
    fn run(&self, market: usize, param_set: usize) -> Result<Rerun, String> {
        let bars = self
            .bars
            .get(market)
            .and_then(Option::as_ref)
            .ok_or_else(|| "the market's candles are not held".to_string())?;
        let (source, symbol) = &self.markets[market];
        let hold = SeriesHold::default();
        let series = Arc::new(RowSeries::default());
        let provider = (self.security)(&hold).map(|inner| {
            Box::new(Capped {
                inner,
                series: Arc::clone(&series),
            }) as Box<dyn SecurityDataProvider>
        });
        let run = catch_unwind(AssertUnwindSafe(|| {
            run_stopping(
                &self.program,
                self.param_sets[param_set].clone(),
                SymbolInfo::of_market(*source, symbol, SessionMode::default()),
                self.timeframe,
                bars,
                &self.overrides,
                provider,
                Arc::clone(&self.cancel),
                self.stop_drawdown,
                self.magnifiers.get(market).cloned().flatten(),
            )
        }))
        .map_err(|_| "the run panicked".to_string())?;
        let read_own_data = hold.read_own_data();
        // The job's rules hold for a rerun: one that reached own data its starter may not read
        // shows nothing of it, and one past the series cap fails.
        if read_own_data && !self.own_data_allowed {
            return Err(OWN_DATA_REASON.to_string());
        }
        if series.over.load(Ordering::SeqCst) {
            return Err(too_many_series());
        }
        let mut report = run
            .map_err(|diagnostic| {
                if diagnostic.category == DiagnosticCategory::Cancellation {
                    "cancelled".to_string()
                } else {
                    diagnostic.message
                }
            })?
            .0
            .report;
        trim_report(&mut report);
        Ok(Rerun {
            report,
            read_own_data,
        })
    }
}

/// A row's report and whether it differs from what the table says of the row.
#[derive(Debug)]
pub struct RebuiltDetail {
    pub report: Arc<StrategyReport>,
    /// The rebuilt trades count or net profit is not the table's: the data the run read
    /// (`request.security`) changed since.
    pub differs: bool,
}

/// Whether a rebuilt report's trades or net profit are not the table's raw figures for the row.
fn differs_from_table(report: &StrategyReport, base: &PineReportMetrics) -> bool {
    let profit = |value: Option<f64>| value.unwrap_or(0.0);
    let (rebuilt, table) = (profit(Some(report.net_profit())), profit(base.net_profit));
    report.trades.len() != base.closed_trades
        || (rebuilt - table).abs() > 1e-9 * rebuilt.abs().max(table.abs()).max(1.0)
}

/// The report of a light job's row: the kept one, or the row run again (and kept while the job's
/// trade budget allows). Blocking (a run of the row's bars); callers keep it off the async
/// threads. A rerun that read the user's own data marks the job as reading it, so whoever reads
/// the answer is checked for `data_sources.read` again.
pub fn rebuild_row_detail(
    state: &Mutex<JobState>,
    market: usize,
    param_set: usize,
) -> Result<RebuiltDetail, String> {
    type Found = (Option<Arc<StrategyReport>>, bool, Option<Arc<RerunContext>>);
    let kept = |state: &Mutex<JobState>| -> Result<Found, String> {
        let state = lock(state);
        let row = state
            .rows
            .iter()
            .find(|row| row.market == market && row.param_set == param_set);
        match row.map(|row| &row.outcome) {
            Some(Ok(outcome)) => Ok((
                outcome.report.clone(),
                outcome.detail_differs,
                state.rerun.clone(),
            )),
            Some(Err(reason)) => Err(format!("this row failed: {reason}")),
            None => Err("the row has not finished".to_string()),
        }
    };
    let (report, differs, context) = kept(state)?;
    if let Some(report) = report {
        return Ok(RebuiltDetail { report, differs });
    }
    let context = context.ok_or_else(|| {
        "the detail of a job that keeps none is built once the job has ended".to_string()
    })?;
    let gate = context.gate(market, param_set);
    let _gate = lock(&gate);
    // Another read may have built it while this one waited.
    if let (Some(report), differs, _) = kept(state)? {
        return Ok(RebuiltDetail { report, differs });
    }
    let rerun = context.run(market, param_set)?;
    let report = Arc::new(rerun.report);
    let mut state = lock(state);
    state.reads_own_data |= rerun.read_own_data;
    let mut differs = false;
    if let Some(Ok(outcome)) = state
        .rows
        .iter_mut()
        .find(|row| row.market == market && row.param_set == param_set)
        .map(|row| &mut row.outcome)
    {
        differs = differs_from_table(&report, &outcome.raw_base);
        outcome.detail_differs = differs;
        if context.budget.take(report.trades.len()) {
            outcome.report = Some(Arc::clone(&report));
        }
    }
    Ok(RebuiltDetail { report, differs })
}
