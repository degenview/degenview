//! A batch of backtests: every market's candles fetched once, then each (market, parameter set)
//! run in its own session on the job's worker threads (`JobSpec::workers`).

use super::detail::thin_equity;
use super::funding::apply_funding;
use super::liquidation::{Liquidations, liquidations};
use super::magnify::{magnifier_label, magnify_market};
use super::metrics::{
    MonthReturn, RowMetrics, base_metrics, keep_raw_leverage, month_returns, row_metrics, wiped_out,
};
use super::rerun::RerunContext;
use super::robustness::{self, RobustnessOptions};
use super::run::run_stopping;
use crate::clock::now_ms;
use crate::mcp::types::{BacktestInvalidReason, PineReportMetrics};
use crate::model::pine::strategy_properties::SettingOverrides;
use crate::service::{self, provider_message, work_queue};
use degenview_market::error::ProviderError;
use degenview_market::venue::candles::CandleRequest;
use degenview_market_core::lock::lock;
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::market::session::SessionMode;
use degenview_market_core::{DataSource, FundingRate, Kline, Timeframe, VenueSymbol};
use degenview_pine::compiler::program::{CompiledProgram, InputValue, SymbolInfo};
use degenview_pine::runtime::support::{ChartSpan, SecurityDataProvider, SecurityKey};
use degenview_pine::strategy::StrategyReport;
use degenview_pine::strategy::magnifier::Magnifier;
use degenview_pine::syntax::token::DiagnosticCategory;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::super::{KlineSecurityDataProvider, SeriesHold};

/// A row keeps its full report only up to this many trades; past it the metrics stand alone.
const MAX_DETAILED_TRADES: usize = 20_000;
/// Trades the kept reports of one job hold in all, over every row. A job keeps up to 200 rows for
/// two hours, and up to eight jobs are kept: without it, rows just under [`MAX_DETAILED_TRADES`]
/// would hold millions of trades. A row whose report would pass it keeps its metrics only.
pub(super) const MAX_JOB_DETAILED_TRADES: usize = 200_000;
/// Characters a kept trade's order ids and comments keep; a script may write any length.
pub(super) const MAX_TEXT_CHARS: usize = 256;
/// The most threads one job's rows run on.
pub const MAX_WORKERS: usize = 32;
/// Threads [`default_workers`] leaves to the app's window and the rest of the machine.
const SPARE_THREADS: usize = 2;
/// The most markets a job loads at once: Binance limits how often one address may ask.
const LOAD_WORKERS: usize = 4;
const WARNING_GAPS_FRACTION: f64 = 0.01;
/// How far an entry may go past the given leverage before the row is invalid: room for the
/// commission, which the position's size does not include.
const LEVERAGE_TOLERANCE: f64 = 0.01;
/// Distinct `request.security` series one row (a market with one input set) may read.
const MAX_SECURITY_SERIES: usize = 8;
pub(super) const OWN_DATA_REASON: &str = "reads your own data, which needs data_sources.read";

/// The candles of a market that open in `[start_ms, end_ms)`: the newest `max` of them.
pub type RangeFetch = Arc<
    dyn Fn(DataSource, &str, Timeframe, i64, i64, usize) -> Result<Vec<Kline>, ProviderError>
        + Send
        + Sync,
>;

/// The funding payments of a perpetual with a time in `[start_ms, end_ms]`, oldest first.
pub type FundingFetch = Arc<
    dyn Fn(DataSource, &str, i64, i64) -> Result<Vec<FundingRate>, ProviderError> + Send + Sync,
>;

/// What serves a run's `request.security`, given the job's own hold on the series it reads.
pub type SecurityFactory =
    Arc<dyn Fn(&SeriesHold) -> Option<Box<dyn SecurityDataProvider>> + Send + Sync>;

/// The most bars a backtest tests per market; the chart's own history limits do not apply.
pub const MAX_BACKTEST_BARS: usize = 300_000;

pub fn provider_range_fetch() -> RangeFetch {
    Arc::new(|source, symbol, timeframe, start_ms, end_ms, max| {
        service::fetch_candles(&CandleRequest::between(
            &VenueSymbol::new(source, symbol),
            timeframe,
            start_ms,
            end_ms,
            max,
        ))
    })
}

pub fn provider_funding_fetch() -> FundingFetch {
    Arc::new(service::fetch_funding_rates)
}

/// Threads a job's rows run on when none are asked for: the machine's threads but
/// [`SPARE_THREADS`], 1 to [`MAX_WORKERS`]. A row is one script run over its bars, which cannot be
/// split, so more threads help only a job of several rows.
pub fn default_workers() -> usize {
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    threads.saturating_sub(SPARE_THREADS).clamp(1, MAX_WORKERS)
}

/// Whether funding rates exist for the market: a Binance perpetual.
fn has_funding(source: DataSource, symbol: &str) -> bool {
    service::binance_perpetual_pair(source, symbol).is_some()
}

/// The production factory: series are fetched over the run and pinned while the job's hold lives.
pub fn kline_security_factory() -> SecurityFactory {
    Arc::new(|hold| Some(Box::new(KlineSecurityDataProvider::holding(hold.clone()))))
}

pub struct JobSpec {
    pub program: CompiledProgram,
    pub script_id: Option<String>,
    pub script_name: String,
    pub source_hash: String,
    pub markets: Vec<(DataSource, String)>,
    pub timeframe: Timeframe,
    pub from_ms: i64,
    pub to_ms: i64,
    pub param_sets: Vec<HashMap<String, InputValue>>,
    pub param_json: Vec<BTreeMap<String, serde_json::Value>>,
    pub overrides: SettingOverrides,
    pub leverage: Option<f64>,
    pub maintenance_margin_rate: f64,
    pub split_at: Option<i64>,
    /// Whether the credential that started the job may read the user's own data
    /// (`data_sources.read`). Without it a row whose script reaches own data fails.
    pub own_data_allowed: bool,
    /// Load the history from the provider again and rewrite the disk cache's copy
    /// (`degenview_start_backtest`'s `refresh_history`); the fetch reads it, the runner does not.
    pub refresh_history: bool,
    /// Whether the table's figures include the funding of Binance perpetuals.
    pub funding: bool,
    /// Whether a finished row keeps its report. Without it a row keeps its metrics only and its
    /// detail is rebuilt on demand (see `rerun`).
    pub keep_detail: bool,
    /// Stop a row's run once its equity falls by more than this fraction (above 0, at most 1)
    /// from its peak, or to zero; `None` runs every row to the end.
    pub stop_drawdown_fraction: Option<f64>,
    /// Walk-forward windows and Monte Carlo to compute for each row, and the Monte Carlo's seed.
    pub robustness: RobustnessOptions,
    /// The bar magnifier's timeframe: orders fill inside each bar along its candles, fetched over
    /// the period. `None` fills along the path assumed for the bar itself.
    pub magnifier: Option<Timeframe>,
    /// Threads the rows run on at once, 1 to [`MAX_WORKERS`]; never more than the job has rows or
    /// the machine has threads.
    /// The rows' results do not depend on it.
    pub workers: usize,
    /// What the job warns of before it runs: its first warnings.
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobStatus {
    Queued,
    LoadingData,
    Running,
    Done,
    Failed,
    Cancelled,
}

pub struct RowOutcome {
    pub metrics: RowMetrics,
    pub liquidations: Option<Liquidations>,
    pub valid: bool,
    /// Why the row is invalid; empty for a valid row.
    pub invalid_reasons: Vec<BacktestInvalidReason>,
    /// What is worth knowing about the row that leaves it valid.
    pub warnings: Vec<String>,
    /// The report, its equity curve thinned to what the detail shows and its ids and comments cut
    /// to [`MAX_TEXT_CHARS`]; `None` past [`MAX_DETAILED_TRADES`] trades, or once the job's
    /// [`MAX_JOB_DETAILED_TRADES`] are taken by other rows.
    pub report: Option<Arc<StrategyReport>>,
    /// Points the equity curve had before it was thinned: one per bar.
    pub equity_points_total: usize,
    /// The report's own figures before funding: what the row's detail shows, as the chart would.
    pub raw_base: PineReportMetrics,
    /// Whether the table's figures include funding.
    pub funding_applied: bool,
    /// The return of each calendar month of the raw report (before funding, as the row's detail
    /// shows it), taken before the equity curve was thinned.
    pub months: Vec<MonthReturn>,
    /// The report was left out only because the job keeps no detail: it can be rebuilt by running
    /// the row again. False for a row whose report is kept, and for one with too many trades.
    pub rebuildable: bool,
    /// A rebuilt detail does not match the table's figures for the row (see `rerun`).
    pub detail_differs: bool,
    /// The bar (counted from 0 in the market's bars) the run stopped after, when it stopped early
    /// (`JobSpec::stop_drawdown_fraction`); the metrics cover the bars up to it.
    pub stopped_at_bar: Option<usize>,
    /// The bar magnifier's timeframe, when the row's orders filled along its candles.
    pub magnifier: Option<String>,
}

pub struct RowResult {
    pub market: usize,
    pub param_set: usize,
    pub outcome: Result<RowOutcome, String>,
}

pub struct JobState {
    pub status: JobStatus,
    /// Rows finished, whether they came out or failed.
    pub done: usize,
    pub total: usize,
    pub rows: Vec<RowResult>,
    pub warnings: Vec<String>,
    /// Whether a row of the job kept values read from the user's own data through
    /// `request.security`; such a job's rows are shown only to a credential with
    /// `data_sources.read`. A row whose run reached own data without that grant keeps only the
    /// reason it failed, so it does not set this.
    pub reads_own_data: bool,
    /// Per market, whether funding rates were loaded for it, so its rows include funding. Filled
    /// once every market's history is in; empty before.
    pub funded_markets: Vec<bool>,
    /// What rebuilds a row's detail; set when a job that keeps no detail has ended.
    pub rerun: Option<Arc<RerunContext>>,
}

/// The `request.security` series one row has read. Each row counts its own: input sets of a
/// market may read series of their own (a timeframe input), and the cap is on what one run reads.
#[derive(Default)]
pub(super) struct RowSeries {
    keys: Mutex<HashSet<SecurityKey>>,
    /// The run asked for a series past [`MAX_SECURITY_SERIES`], so the row fails.
    pub(super) over: AtomicBool,
}

/// Serves a run's `request.security` while it has read at most [`MAX_SECURITY_SERIES`] distinct
/// series; a series past them gets nothing and marks the row.
pub(super) struct Capped {
    pub(super) inner: Box<dyn SecurityDataProvider>,
    pub(super) series: Arc<RowSeries>,
}

impl Capped {
    fn admits(&self, key: &SecurityKey) -> bool {
        let mut keys = lock(&self.series.keys);
        if keys.contains(key) {
            return true;
        }
        if keys.len() < MAX_SECURITY_SERIES {
            keys.insert(key.clone());
            return true;
        }
        self.series.over.store(true, Ordering::SeqCst);
        false
    }
}

pub(super) fn too_many_series() -> String {
    format!("uses more than {MAX_SECURITY_SERIES} request.security series")
}

impl SecurityDataProvider for Capped {
    fn candles(&self, key: &SecurityKey) -> Option<Vec<Kline>> {
        if self.admits(key) {
            self.inner.candles(key)
        } else {
            None
        }
    }

    fn replay_started(&self) {
        self.inner.replay_started();
    }

    fn replay_finished(&self) {
        self.inner.replay_finished();
    }

    fn candles_over(&self, key: &SecurityKey, chart: ChartSpan) -> Option<Vec<Kline>> {
        if self.admits(key) {
            self.inner.candles_over(key, chart)
        } else {
            None
        }
    }

    fn data_delay_ms(&self, symbol: &str) -> i64 {
        self.inner.data_delay_ms(symbol)
    }

    fn point_in_time(&self, symbol: &str) -> bool {
        self.inner.point_in_time(symbol)
    }

    fn unserved_reason(&self, key: &SecurityKey) -> Option<String> {
        self.inner.unserved_reason(key)
    }

    fn grid(&self, symbol: &str) -> Grid {
        self.inner.grid(symbol)
    }
}

/// A row whose run is over, waiting for the rows before it (see `run_job_within`).
struct Finished {
    market: usize,
    param_set: usize,
    outcome: Result<(RowOutcome, StrategyReport), String>,
    keeps_own_data: bool,
}

/// What is left of a job's trade budget ([`MAX_JOB_DETAILED_TRADES`]). A job spends it on its rows
/// in (market, parameter set) order; rebuilt details spend it as they are asked for.
pub(super) struct TradeBudget(AtomicUsize);

impl TradeBudget {
    pub(super) fn new(trades: usize) -> Self {
        Self(AtomicUsize::new(trades))
    }

    /// Takes `trades` from what is left; false, taking nothing, when that is not enough.
    pub(super) fn take(&self, trades: usize) -> bool {
        self.0
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                left.checked_sub(trades)
            })
            .is_ok()
    }
}

/// Whether the market trades around the clock, so that a hole in its bars is missing data. A
/// market with sessions, weekends or holidays (a stock, a currency pair, a future) has holes for
/// its closed hours, which say nothing about the data: they make no row invalid. The rule is the
/// app's own model of the market's hours: its bars close on the UTC clock
/// ([`DataSource::bar_clock`] is `Grid::Utc`), as on every crypto exchange. `bar_clock` is `None`
/// for a currency market that shuts at weekends and for a line of figures. Yahoo and Alpaca list
/// stocks, ETFs, indices, futures and currency pairs only (Yahoo's search drops its crypto
/// quotes): a crypto ticker typed there anyway (`BTC-USD`) is charted on a stock's session, as
/// everywhere in the app, so its gaps make no row invalid either.
pub(super) fn trades_around_the_clock(source: DataSource, symbol: &str) -> bool {
    source.bar_clock(symbol) == Some(Grid::Utc)
}

/// What loading one market came to.
#[derive(Default)]
struct MarketLoad {
    /// The market's closed bars; `None` when its rows fail with `failure`, or the job was
    /// cancelled before they loaded.
    bars: Option<Vec<Kline>>,
    rates: Option<Vec<FundingRate>>,
    magnifier: Option<Arc<Magnifier>>,
    /// Why every row of the market fails.
    failure: Option<String>,
    /// About its candles and funding, in that order.
    warnings: Vec<String>,
    magnifier_warning: Option<String>,
}

/// Loads market `market`: its candles, then its funding rates and magnifier candles when the job
/// asks for them. A cancelled job asks for nothing further.
fn load_market(
    spec: &JobSpec,
    market: usize,
    fetch: &RangeFetch,
    funding_fetch: &FundingFetch,
    cancel: &AtomicBool,
) -> MarketLoad {
    let (source, symbol) = &spec.markets[market];
    let mut load = MarketLoad::default();
    // A venue that reaches back less than the cap is asked for what it reaches.
    let asked = service::request_reach(*source)
        .map_or(MAX_BACKTEST_BARS, |reach| reach.min(MAX_BACKTEST_BARS));
    let fetched = fetch(
        *source,
        symbol,
        spec.timeframe,
        spec.from_ms,
        spec.to_ms,
        asked,
    );
    let limited = matches!(&fetched, Ok(bars) if bars.len() >= asked);
    // A bar that has not closed yet is still moving: the run stops before it.
    let fetched = fetched.map(|mut bars| {
        let now = now_ms();
        let step = spec.timeframe.nominal_ms();
        while bars.last().is_some_and(|bar| bar.open_time + step > now) {
            bars.pop();
        }
        bars
    });
    let bars = match fetched {
        Ok(bars) if !bars.is_empty() => bars,
        other => {
            load.failure = Some(match other {
                Ok(_) => "no candles in the period".to_string(),
                Err(error) if error.is_unknown_symbol() => "unknown symbol".to_string(),
                Err(error) => format!("candles not loaded: {}", provider_message::message(&error)),
            });
            return load;
        }
    };
    if limited {
        load.warnings.push(format!(
            "{symbol}: the period reaches the limit of {asked} bars; only the newest {asked} are \
             tested"
        ));
    }
    if spec.funding && has_funding(*source, symbol) && !cancel.load(Ordering::SeqCst) {
        let first = bars.first().map_or(0, |bar| bar.open_time);
        let end = bars.last().map_or(0, |bar| bar.open_time) + spec.timeframe.nominal_ms();
        match funding_fetch(*source, symbol, first, end) {
            Ok(rates) => load.rates = Some(rates),
            Err(error) => load.warnings.push(format!(
                "{symbol}: funding rates not loaded: {}",
                provider_message::message(&error)
            )),
        }
    }
    if !cancel.load(Ordering::SeqCst) {
        match magnify_market(spec, fetch, market, &bars) {
            Ok(magnifier) => load.magnifier = magnifier,
            Err(warning) => load.magnifier_warning = Some(warning),
        }
    }
    load.bars = Some(bars);
    load
}

/// Runs the whole job on the calling thread and `spec.workers` workers; returns when it is
/// finished or cancelled. Rows that finished stay in `state`; a cancelled job starts no further row.
pub fn run_job(
    spec: JobSpec,
    fetch: RangeFetch,
    funding_fetch: FundingFetch,
    security: SecurityFactory,
    state: Arc<Mutex<JobState>>,
    cancel: Arc<AtomicBool>,
) {
    let budget = TradeBudget::new(MAX_JOB_DETAILED_TRADES);
    run_job_within(spec, fetch, funding_fetch, security, state, cancel, &budget);
}

/// [`run_job`] with the trade budget given, so a test can make it small.
pub(super) fn run_job_within(
    spec: JobSpec,
    fetch: RangeFetch,
    funding_fetch: FundingFetch,
    security: SecurityFactory,
    state: Arc<Mutex<JobState>>,
    cancel: Arc<AtomicBool>,
    budget: &TradeBudget,
) {
    let sets = spec.param_sets.len();
    {
        let mut state = lock(&state);
        state.status = JobStatus::LoadingData;
        state.total = spec.markets.len() * sets;
    }
    // Each market's candles, funding and magnifier, loaded on threads of their own; kept by
    // market, so nothing after depends on which finished first.
    let loads: Vec<Mutex<Option<MarketLoad>>> =
        spec.markets.iter().map(|_| Mutex::new(None)).collect();
    let next_market = AtomicUsize::new(0);
    let budget_leave = work_queue::pass_on_budget_leave();
    std::thread::scope(|scope| {
        for _ in 0..LOAD_WORKERS.min(spec.markets.len()) {
            scope.spawn(|| {
                budget_leave();
                service::system::thread::lower_priority();
                while !cancel.load(Ordering::SeqCst) {
                    let market = next_market.fetch_add(1, Ordering::SeqCst);
                    let Some(slot) = loads.get(market) else {
                        break;
                    };
                    let load = load_market(&spec, market, &fetch, &funding_fetch, &cancel);
                    *lock(slot) = Some(load);
                }
            });
        }
    });
    let loads: Vec<Option<MarketLoad>> = loads.into_iter().map(|slot| lock(&slot).take()).collect();
    let all_markets_attempted = loads.iter().all(Option::is_some);
    let mut loaded: Vec<Option<Vec<Kline>>> = Vec::with_capacity(loads.len());
    // Per market, the funding rates over its bars, applied to each of its rows.
    let mut funding_rates: Vec<Option<Vec<FundingRate>>> = Vec::with_capacity(loads.len());
    let mut magnifiers: Vec<Option<Arc<Magnifier>>> = Vec::with_capacity(loads.len());
    let mut magnifier_warnings = Vec::new();
    {
        // In market order, whatever order they loaded in: the warnings of the candles and
        // funding, then those of the magnifier, as one market after another would give them.
        let mut state = lock(&state);
        for (market, load) in loads.into_iter().enumerate() {
            let load = load.unwrap_or_default();
            state.warnings.extend(load.warnings);
            magnifier_warnings.extend(load.magnifier_warning);
            if let Some(reason) = load.failure {
                for param_set in 0..sets {
                    state.rows.push(RowResult {
                        market,
                        param_set,
                        outcome: Err(reason.clone()),
                    });
                    state.done += 1;
                }
            }
            loaded.push(load.bars);
            funding_rates.push(load.rates);
            magnifiers.push(load.magnifier);
        }
        state.funded_markets = funding_rates.iter().map(Option::is_some).collect();
    }
    if all_markets_attempted && loaded.iter().all(Option::is_none) {
        lock(&state).status = if cancel.load(Ordering::SeqCst) {
            JobStatus::Cancelled
        } else {
            JobStatus::Failed
        };
        return;
    }
    lock(&state).warnings.extend(magnifier_warnings);
    lock(&state).status = JobStatus::Running;

    let work: Vec<(usize, usize)> = loaded
        .iter()
        .enumerate()
        .filter(|(_, bars)| bars.is_some())
        .flat_map(|(market, _)| (0..sets).map(move |param_set| (market, param_set)))
        .collect();
    // One hold for the job: the series its scripts read stay pinned until the job ends.
    // Each row reads through a hold of its own, so what one run read (own data above all) is known
    // per row; every row's hold is kept until the job ends, pinning the series for later rows.
    let holds: Mutex<Vec<SeriesHold>> = Mutex::new(Vec::new());
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    let workers = spec
        .workers
        .clamp(1, MAX_WORKERS)
        .min(threads)
        .min(work.len())
        .max(1);
    // Rows done but not yet given to the job, by their place in `work`: the trade budget is
    // spent in that order whichever thread finished first, so the rows that keep a report are
    // the same on any number of threads. A row waits here only while an earlier one still runs.
    let finished: Mutex<(usize, BTreeMap<usize, Finished>)> = Mutex::new((0, BTreeMap::new()));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                budget_leave();
                // Rows on every core must not slow the app's window.
                service::system::thread::lower_priority();
                while !cancel.load(Ordering::SeqCst) {
                    let place = next.fetch_add(1, Ordering::SeqCst);
                    let Some(&(market, param_set)) = work.get(place) else {
                        break;
                    };
                    let bars = loaded[market].as_deref().unwrap_or_default();
                    let rates = funding_rates[market].as_deref();
                    let hold = SeriesHold::default();
                    let outcome = catch_unwind(AssertUnwindSafe(|| {
                        let security = Security {
                            factory: &security,
                            hold: &hold,
                        };
                        let magnifier = magnifiers.get(market).cloned().flatten();
                        run_row(
                            &spec, market, param_set, bars, rates, security, &cancel, magnifier,
                        )
                    }))
                    .unwrap_or_else(|payload| Err(panic_message(payload.as_ref())));
                    // A run that reached own data is not kept for a credential that may not
                    // read it; the other rows are this one's no concern. Only a row kept as it
                    // came out (values, or a script's own error, which may quote them) marks the
                    // job: one replaced by the reason shows nothing of own data, and its starter
                    // must be able to read why it failed.
                    let own = hold.read_own_data();
                    let keeps_own_data = own && spec.own_data_allowed;
                    let outcome = if own && !spec.own_data_allowed {
                        Err(OWN_DATA_REASON.to_string())
                    } else {
                        outcome
                    };
                    lock(&holds).push(hold);
                    let mut finished = lock(&finished);
                    finished.1.insert(
                        place,
                        Finished {
                            market,
                            param_set,
                            outcome,
                            keeps_own_data,
                        },
                    );
                    // Every row from the next one due on, in order, as far as they are done.
                    loop {
                        let due = finished.0;
                        let Some(row) = finished.1.remove(&due) else {
                            break;
                        };
                        finished.0 += 1;
                        let outcome = row.outcome.map(|(outcome, report)| {
                            keep_detail(outcome, report, budget, spec.keep_detail)
                        });
                        let mut state = lock(&state);
                        state.reads_own_data |= row.keeps_own_data;
                        state.rows.push(RowResult {
                            market: row.market,
                            param_set: row.param_set,
                            outcome,
                        });
                        state.done += 1;
                    }
                }
            });
        }
    });
    drop(holds);

    // A light job keeps what reruns its rows; with nothing to rebuild (every row failed or was
    // too big to keep) the bars are let go.
    let any_rebuildable = lock(&state).rows.iter().any(|row| {
        row.outcome
            .as_ref()
            .is_ok_and(|outcome| outcome.rebuildable)
    });
    set_neighbour_shares(&mut lock(&state), &spec);
    if !spec.keep_detail && any_rebuildable {
        let rerun = RerunContext::new(spec, loaded, security, magnifiers);
        lock(&state).rerun = Some(Arc::new(rerun));
    }

    let mut state = lock(&state);
    state.status = if cancel.load(Ordering::SeqCst) {
        JobStatus::Cancelled
    } else {
        JobStatus::Done
    };
}

/// Fills each finished row's `neighbour_profitable_share` once the job has ended: the rows of one
/// market are each other's neighbours (see [`robustness::neighbour_shares`]). Computed once at the
/// end of the job, so a job still running shows null.
fn set_neighbour_shares(state: &mut JobState, spec: &JobSpec) {
    let sets = spec.param_sets.len();
    for market in 0..spec.markets.len() {
        let mut profitable = vec![None; sets];
        for row in state.rows.iter().filter(|row| row.market == market) {
            if let Ok(outcome) = &row.outcome {
                // An invalid row (liquidated, gapped, stopped early) is no profitable neighbour.
                profitable[row.param_set] = Some(
                    outcome.valid && outcome.metrics.base.net_profit.is_some_and(|net| net > 0.0),
                );
            }
        }
        let shares = robustness::neighbour_shares(&spec.param_json, &profitable);
        for row in state.rows.iter_mut().filter(|row| row.market == market) {
            if let Ok(outcome) = &mut row.outcome {
                outcome.metrics.robustness.neighbour_profitable_share = shares[row.param_set];
            }
        }
    }
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    let detail = payload
        .downcast_ref::<&str>()
        .map(|text| text.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown".to_string());
    format!("the run panicked: {detail}")
}

/// What serves a row's `request.security`: the job's factory and the row's hold.
struct Security<'a> {
    factory: &'a SecurityFactory,
    hold: &'a SeriesHold,
}

/// One row's run and its checks. The report comes back beside the outcome, whose `report` is
/// still `None`: [`keep_detail`] decides what of it is kept.
#[allow(clippy::too_many_arguments)]
fn run_row(
    spec: &JobSpec,
    market: usize,
    param_set: usize,
    bars: &[Kline],
    rates: Option<&[FundingRate]>,
    security: Security<'_>,
    cancel: &Arc<AtomicBool>,
    magnifier: Option<Arc<Magnifier>>,
) -> Result<(RowOutcome, StrategyReport), String> {
    let (source, symbol) = &spec.markets[market];
    let magnified = magnifier
        .as_ref()
        .and(spec.magnifier)
        .map(|timeframe| magnifier_label(*source, symbol, timeframe));
    let series = Arc::new(RowSeries::default());
    let provider = (security.factory)(security.hold).map(|inner| {
        Box::new(Capped {
            inner,
            series: Arc::clone(&series),
        }) as Box<dyn SecurityDataProvider>
    });
    let report = run_stopping(
        &spec.program,
        spec.param_sets[param_set].clone(),
        SymbolInfo::of_market(*source, symbol, SessionMode::default()),
        spec.timeframe,
        bars,
        &spec.overrides,
        provider,
        Arc::clone(cancel),
        spec.stop_drawdown_fraction,
        magnifier,
    );
    if series.over.load(Ordering::SeqCst) {
        return Err(too_many_series());
    }
    let (run, ran) = report.map_err(|diagnostic| {
        if diagnostic.category == DiagnosticCategory::Cancellation {
            "cancelled".to_string()
        } else {
            diagnostic.message
        }
    })?;
    // A run stopped early is measured over the bars it ran.
    let stopped_at_bar = (ran < bars.len()).then(|| ran.saturating_sub(1));
    let bars = &bars[..ran.min(bars.len())];
    let (report, point_value) = (run.report, run.point_value);
    let timeframe_ms = spec.timeframe.nominal_ms();
    let raw_base = base_metrics(&report);
    // With funding, every figure but exposure and leverage comes from the funded run; the stored
    // report stays raw, as the chart would show it.
    let funded = rates.map(|rates| apply_funding(&report, bars, timeframe_ms, rates));
    let measured = funded.as_ref().map_or(&report, |funded| &funded.report);
    let mut metrics = row_metrics(measured, bars, timeframe_ms, point_value, spec.split_at);
    if let Some(funded) = &funded {
        keep_raw_leverage(&mut metrics, &report, bars, point_value);
        metrics.funding = Some(funded.total);
        metrics.funding_events = funded.events;
        metrics.net_profit_without_funding = raw_base.net_profit;
    }
    // Robustness is measured on the run the table shows: with funding when it was applied.
    metrics.robustness = robustness::measure(
        &spec.robustness,
        market * spec.param_sets.len() + param_set,
        measured,
        bars,
        timeframe_ms,
        cancel,
    );
    let found = spec.leverage.map(|leverage| {
        liquidations(
            &report,
            bars,
            leverage,
            spec.maintenance_margin_rate,
            run.mintick,
            point_value,
        )
    });
    let mut reasons = Vec::new();
    if found.is_some_and(|found| found.count > 0) {
        reasons.push(BacktestInvalidReason::Liquidation);
    }
    if trades_around_the_clock(*source, symbol) && metrics.gaps_fraction > WARNING_GAPS_FRACTION {
        reasons.push(BacktestInvalidReason::HistoryGaps);
    }
    if spec
        .leverage
        .is_some_and(|leverage| metrics.max_entry_leverage > leverage * (1.0 + LEVERAGE_TOLERANCE))
    {
        reasons.push(BacktestInvalidReason::PositionAboveLeverage);
    }
    if wiped_out(measured, point_value) {
        reasons.push(BacktestInvalidReason::AccountWipedOut);
    }
    // A run stopped at zero equity was wiped out, which says it already.
    if stopped_at_bar.is_some() && report.equity.last().is_some_and(|equity| *equity > 0.0) {
        reasons.push(BacktestInvalidReason::StoppedEarly);
    }
    // The months go with the detail, which is the raw report: before funding, as the chart.
    let months = month_returns(&report, bars);
    let funding_applied = funded.is_some();
    drop(funded);
    let outcome = RowOutcome {
        metrics,
        liquidations: found,
        valid: reasons.is_empty(),
        invalid_reasons: reasons,
        warnings: Vec::new(),
        report: None,
        equity_points_total: report.equity.len(),
        months,
        raw_base,
        funding_applied,
        rebuildable: false,
        detail_differs: false,
        stopped_at_bar,
        magnifier: magnified,
    };
    Ok((outcome, report))
}

/// Keeps the row's report when it is within [`MAX_DETAILED_TRADES`] and the job's budget still
/// holds its trades, trimmed by [`trim_report`]. Otherwise the metrics stand alone and a warning
/// says why. A light job (`keep`=false) keeps none and marks the row as one to rebuild.
fn keep_detail(
    mut outcome: RowOutcome,
    mut report: StrategyReport,
    budget: &TradeBudget,
    keep: bool,
) -> RowOutcome {
    let trades = report.trades.len();
    if trades > MAX_DETAILED_TRADES {
        outcome.warnings.push(format!(
            "{trades} closed trades: too many trades to keep the report (at most \
             {MAX_DETAILED_TRADES}); the metrics stand"
        ));
        return outcome;
    }
    if !keep {
        // The metrics only; the detail is run again when it is asked for.
        outcome.rebuildable = true;
        return outcome;
    }
    if !budget.take(trades) {
        outcome.warnings.push(format!(
            "{trades} closed trades: too many trades to keep the report (the job keeps at most \
             {MAX_JOB_DETAILED_TRADES} over all its rows); the metrics stand"
        ));
        return outcome;
    }
    trim_report(&mut report);
    outcome.report = Some(Arc::new(report));
    outcome
}

/// What a kept report holds: its equity curve thinned to what the detail shows, its ids and
/// comments cut to [`MAX_TEXT_CHARS`].
pub(super) fn trim_report(report: &mut StrategyReport) {
    report.equity = thin_equity(&report.equity);
    for trade in &mut report.trades {
        for text in [
            &mut trade.entry_id,
            &mut trade.exit_id,
            &mut trade.entry_comment,
            &mut trade.exit_comment,
        ] {
            cut_text(text);
        }
    }
    for trade in &mut report.open_trades {
        cut_text(&mut trade.entry_id);
        cut_text(&mut trade.entry_comment);
    }
}

/// Cuts `text` to [`MAX_TEXT_CHARS`] characters, on a character boundary.
pub(super) fn cut_text(text: &mut String) {
    if let Some((end, _)) = text.char_indices().nth(MAX_TEXT_CHARS) {
        text.truncate(end);
    }
}
