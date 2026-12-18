//! The batch backtest jobs of this server: one registry in `McpShared`, a single runner thread
//! that takes queued jobs one at a time, and the jobs' shared state the tools read.
//!
//! A job holds its rows in completion order (`host::pine::backtest::JobState`); the tools put
//! them in order. Nothing here touches the UI thread, the app's scripts or any chart.
//!
//! Jobs outlive the tool call that started them on purpose: the client polls them. They are
//! stopped when the server stops (`McpServer::stop` calls [`BacktestRegistry::cancel_all`]).

use crate::clock::now_ms;
use crate::host::pine::backtest::{
    CACHE_UNAVAILABLE, FundingFetch, HistoryCache, JobSpec, JobState, JobStatus, RangeFetch,
    SecurityFactory, cached_range_fetch, kline_security_factory, provider_funding_fetch,
    provider_range_fetch, run_job,
};
use crate::mcp::bridge::McpError;
use crate::service::work_queue;
use degenview_market_core::lock::{lock, read};
use degenview_market_core::{DataSource, Timeframe};
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant};

/// Jobs kept at once, finished ones included.
pub const MAX_JOBS: usize = 8;
/// How long a finished job stays readable.
const RETENTION: Duration = Duration::from_secs(2 * 60 * 60);

/// One backtest job: what was asked, and its live state.
pub struct BacktestJob {
    pub id: String,
    /// The id of the client that started the job: only it may cancel the job.
    owner: String,
    pub created_ms: i64,
    pub script_id: Option<String>,
    pub script_name: String,
    pub source_hash: String,
    pub markets: Vec<(DataSource, String)>,
    pub timeframe: Timeframe,
    pub from_ms: i64,
    pub to_ms: i64,
    /// The leverage the job checks liquidations and positions against, if one was given.
    pub leverage: Option<f64>,
    /// The inputs each parameter set was given, as the client wrote them.
    pub param_json: Vec<BTreeMap<String, serde_json::Value>>,
    state: Arc<Mutex<JobState>>,
    cancel: Arc<AtomicBool>,
    /// When the runner was done with the job; `None` while it is queued or running.
    finished: Mutex<Option<Instant>>,
}

impl BacktestJob {
    #[cfg(test)]
    pub fn status(&self) -> JobStatus {
        self.state().status
    }

    /// The state itself, for work that outlives a borrow of the job (a row rebuilt off-thread).
    pub fn state_handle(&self) -> Arc<Mutex<JobState>> {
        self.state.clone()
    }

    pub fn state(&self) -> MutexGuard<'_, JobState> {
        lock(&self.state)
    }

    fn is_finished(&self) -> bool {
        lock(&self.finished).is_some()
    }

    fn finish(&self) {
        *lock(&self.finished) = Some(Instant::now());
    }
}

struct Entry {
    job: Arc<BacktestJob>,
    /// What the runner will take; gone once it has, or once the job was cancelled while queued.
    spec: Option<JobSpec>,
}

#[derive(Default)]
struct Inner {
    jobs: Vec<Entry>,
    runner_started: bool,
    shutdown: bool,
}

struct Core {
    inner: Mutex<Inner>,
    wake: Condvar,
    fetch: RwLock<RangeFetch>,
    /// The disk cache every job's history is read through; `None` loads straight from `fetch`.
    history: RwLock<Option<HistoryCache>>,
    funding: RwLock<FundingFetch>,
    security: RwLock<SecurityFactory>,
    retention: Duration,
    next_id: AtomicU64,
}

pub struct BacktestRegistry {
    core: Arc<Core>,
}

impl Default for BacktestRegistry {
    fn default() -> Self {
        Self::with_retention(RETENTION)
    }
}

impl BacktestRegistry {
    pub fn with_retention(retention: Duration) -> Self {
        Self {
            core: Arc::new(Core {
                inner: Mutex::new(Inner::default()),
                wake: Condvar::new(),
                fetch: RwLock::new(provider_range_fetch()),
                history: RwLock::new(app_history_cache()),
                funding: RwLock::new(provider_funding_fetch()),
                security: RwLock::new(kline_security_factory()),
                retention,
                next_id: AtomicU64::new(1),
            }),
        }
    }

    /// Queues a job for the client `owner` and returns its id. At `MAX_JOBS` held jobs the oldest
    /// finished one makes room; refused only when every one is still queued or running.
    pub fn start(&self, spec: JobSpec, owner: &str) -> Result<String, McpError> {
        let mut inner = lock(&self.core.inner);
        self.prune(&mut inner);
        if inner.jobs.len() >= MAX_JOBS {
            let Some(oldest) = inner.jobs.iter().position(|entry| entry.job.is_finished()) else {
                return Err(McpError::ResourceLimit(format!(
                    "{MAX_JOBS} backtest jobs are queued or running; cancel one or wait for one \
                     to finish"
                )));
            };
            inner.jobs.remove(oldest);
        }
        if !inner.runner_started {
            let core = self.core.clone();
            std::thread::Builder::new()
                .name("mcp-backtests".into())
                .spawn(move || run_loop(core))
                .map_err(|_| {
                    McpError::AppUnavailable("Could not start the backtest runner".into())
                })?;
            inner.runner_started = true;
        }
        let id = format!("bt-{}", self.core.next_id.fetch_add(1, Ordering::SeqCst));
        let total = spec.markets.len() * spec.param_sets.len();
        let job = Arc::new(BacktestJob {
            id: id.clone(),
            owner: owner.to_owned(),
            created_ms: now_ms(),
            script_id: spec.script_id.clone(),
            script_name: spec.script_name.clone(),
            source_hash: spec.source_hash.clone(),
            markets: spec.markets.clone(),
            timeframe: spec.timeframe,
            from_ms: spec.from_ms,
            to_ms: spec.to_ms,
            leverage: spec.leverage,
            param_json: spec.param_json.clone(),
            state: Arc::new(Mutex::new(JobState {
                status: JobStatus::Queued,
                done: 0,
                total,
                rows: Vec::new(),
                warnings: spec.warnings.clone(),
                reads_own_data: false,
                funded_markets: Vec::new(),
                rerun: None,
            })),
            cancel: Arc::new(AtomicBool::new(false)),
            finished: Mutex::new(None),
        });
        inner.jobs.push(Entry {
            job,
            spec: Some(spec),
        });
        self.core.wake.notify_all();
        Ok(id)
    }

    pub fn get(&self, id: &str) -> Option<Arc<BacktestJob>> {
        let mut inner = lock(&self.core.inner);
        self.prune(&mut inner);
        inner
            .jobs
            .iter()
            .find(|entry| entry.job.id == id)
            .map(|entry| entry.job.clone())
    }

    /// The held jobs, oldest first.
    pub fn list(&self) -> Vec<Arc<BacktestJob>> {
        let mut inner = lock(&self.core.inner);
        self.prune(&mut inner);
        inner.jobs.iter().map(|entry| entry.job.clone()).collect()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.list().len()
    }

    /// Stops the job `id` that the client `owner` started: one still queued is cancelled at once,
    /// a running one at its next step. Rows already finished stay readable. A job that has ended
    /// is left as it is. Another client's job is `None`, as an unknown id is.
    pub fn cancel(&self, id: &str, owner: &str) -> Option<Arc<BacktestJob>> {
        let mut inner = lock(&self.core.inner);
        self.prune(&mut inner);
        let entry = inner
            .jobs
            .iter_mut()
            .find(|entry| entry.job.id == id && entry.job.owner == owner)?;
        cancel_entry(entry);
        Some(entry.job.clone())
    }

    /// Cancels every job that has not ended. Called when the MCP server stops.
    pub fn cancel_all(&self) {
        let mut inner = lock(&self.core.inner);
        inner.jobs.iter_mut().for_each(cancel_entry);
    }

    /// Points history loading somewhere else (tests serve canned bars).
    #[cfg(test)]
    pub fn set_range_fetch(&self, fetch: RangeFetch) {
        *degenview_market_core::lock::write(&self.core.fetch) = fetch;
    }

    /// Points the history cache somewhere else, or nowhere.
    #[cfg(test)]
    pub fn set_history_cache(&self, cache: Option<HistoryCache>) {
        *degenview_market_core::lock::write(&self.core.history) = cache;
    }

    /// Points funding loading somewhere else (tests serve canned rates).
    #[cfg(test)]
    pub fn set_funding_fetch(&self, fetch: FundingFetch) {
        *degenview_market_core::lock::write(&self.core.funding) = fetch;
    }

    /// Points `request.security` somewhere else (tests serve none).
    #[cfg(test)]
    pub fn set_security_factory(&self, factory: SecurityFactory) {
        *degenview_market_core::lock::write(&self.core.security) = factory;
    }

    fn prune(&self, inner: &mut Inner) {
        let retention = self.core.retention;
        inner.jobs.retain(|entry| {
            lock(&entry.job.finished).is_none_or(|finished| finished.elapsed() < retention)
        });
    }
}

/// The app's history cache (`HistoryCache::app`). Tests start with none, so they never touch the
/// app's cache folder; they set one where they need it.
fn app_history_cache() -> Option<HistoryCache> {
    if cfg!(test) {
        None
    } else {
        HistoryCache::app()
    }
}

/// `fetch` read through `cache` for `job`: a cache error becomes one warning of the job, the
/// history still loads from `fetch`.
fn through_cache(
    cache: HistoryCache,
    fetch: RangeFetch,
    job: &BacktestJob,
    refresh: bool,
) -> RangeFetch {
    let state = job.state.clone();
    let warn = Arc::new(move |warning: String| {
        let mut state = lock(&state);
        if !state
            .warnings
            .iter()
            .any(|known| known.starts_with(CACHE_UNAVAILABLE))
        {
            state.warnings.push(warning);
        }
    });
    cached_range_fetch(cache.reporting_to(warn), fetch, refresh)
}

fn cancel_entry(entry: &mut Entry) {
    if entry.job.is_finished() {
        // A light job's rebuilds of its rows' details stop too.
        let rerun = entry.job.state().rerun.clone();
        if let Some(rerun) = rerun {
            rerun.cancel();
        }
        return;
    }
    entry.job.cancel.store(true, Ordering::SeqCst);
    if entry.spec.take().is_some() {
        // Never taken by the runner: nothing will ever run, so it ends here.
        entry.job.state().status = JobStatus::Cancelled;
        entry.job.finish();
    }
}

impl Drop for BacktestRegistry {
    fn drop(&mut self) {
        let mut inner = lock(&self.core.inner);
        inner.jobs.iter_mut().for_each(cancel_entry);
        inner.shutdown = true;
        self.core.wake.notify_all();
    }
}

fn run_loop(core: Arc<Core>) {
    // A job asks for hundreds of pages: they wait for the provider's budget, which a chart needs too.
    work_queue::set_this_thread_aside();
    loop {
        let (job, spec) = {
            let mut inner = lock(&core.inner);
            loop {
                if inner.shutdown {
                    return;
                }
                if let Some(taken) = inner
                    .jobs
                    .iter_mut()
                    .find_map(|entry| entry.spec.take().map(|spec| (entry.job.clone(), spec)))
                {
                    break taken;
                }
                inner = core
                    .wake
                    .wait(inner)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
        };
        let fetch = read(&core.fetch).clone();
        let fetch = match read(&core.history).clone() {
            Some(cache) => through_cache(cache, fetch, &job, spec.refresh_history),
            None => fetch,
        };
        let funding = read(&core.funding).clone();
        let security = read(&core.security).clone();
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            run_job(
                spec,
                fetch,
                funding,
                security,
                job.state.clone(),
                job.cancel.clone(),
            );
        }));
        if outcome.is_err() {
            let mut state = job.state();
            state.status = JobStatus::Failed;
            state.warnings.push("The job stopped unexpectedly".into());
        }
        job.finish();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::pine::backtest::compile_strategy;
    use crate::model::pine::strategy_properties::SettingOverrides;
    use degenview_market_core::Kline;

    fn spec() -> JobSpec {
        JobSpec {
            program: compile_strategy(
                "//@version=6\nstrategy(\"S\")\nif bar_index == 3\n    strategy.entry(\"L\", strategy.long)\n",
            )
            .unwrap(),
            script_id: None,
            script_name: "S".into(),
            source_hash: String::new(),
            markets: vec![(DataSource::Binance, "BTCUSDT".into())],
            timeframe: Timeframe::MINUTE_15,
            from_ms: 0,
            to_ms: 100 * 900_000,
            param_sets: vec![Default::default()],
            param_json: vec![BTreeMap::new()],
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

    fn registry(retention: Duration) -> BacktestRegistry {
        let registry = BacktestRegistry::with_retention(retention);
        registry.set_range_fetch(Arc::new(|_, _, _, start, _, _| {
            Ok((0..50)
                .map(|n| Kline {
                    open_time: start + n * 900_000,
                    close_time: start + (n + 1) * 900_000,
                    open: 100.0,
                    high: 101.0,
                    low: 99.0,
                    close: 100.0,
                    volume: 1.0,
                })
                .collect())
        }));
        registry.set_security_factory(Arc::new(|_| None));
        registry
    }

    fn wait_until_finished(registry: &BacktestRegistry, id: &str) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while registry.get(id).is_some_and(|job| !job.is_finished()) {
            assert!(Instant::now() < deadline, "{id} never finished");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn expired_jobs_make_room_and_unexpired_ones_do_not() {
        let kept = registry(Duration::from_secs(3600));
        for _ in 0..MAX_JOBS {
            let id = kept.start(spec(), "c").unwrap();
            wait_until_finished(&kept, &id);
        }
        // All eight are finished and unexpired: the oldest makes room.
        let first = kept.list()[0].id.clone();
        kept.start(spec(), "c").unwrap();
        assert_eq!(kept.len(), MAX_JOBS);
        assert!(kept.get(&first).is_none());

        let expiring = registry(Duration::ZERO);
        for _ in 0..(MAX_JOBS + 3) {
            let id = expiring.start(spec(), "c").unwrap();
            wait_until_finished(&expiring, &id);
        }
        assert!(expiring.len() <= MAX_JOBS);
    }

    #[test]
    fn a_job_waits_for_the_providers_budget_and_its_rows_too() {
        let registry = registry(Duration::from_secs(3600));
        let waits = Arc::new(Mutex::new(Vec::new()));
        let (loading, reading) = (waits.clone(), waits.clone());
        let inner = read(&registry.core.fetch).clone();
        registry.set_range_fetch(Arc::new(move |a, b, c, d, e, f| {
            lock(&loading).push(work_queue::may_wait_for_budget());
            inner(a, b, c, d, e, f)
        }));
        registry.set_security_factory(Arc::new(move |_| {
            lock(&reading).push(work_queue::may_wait_for_budget());
            None
        }));
        let id = registry.start(spec(), "c").unwrap();
        wait_until_finished(&registry, &id);
        assert_eq!(*lock(&waits), [true, true]);
    }

    #[test]
    fn a_queued_job_cancelled_before_it_starts_never_runs() {
        let registry = registry(Duration::from_secs(3600));
        // The first job holds the runner until the second has been cancelled.
        let release = Arc::new(AtomicBool::new(false));
        let gate = release.clone();
        let inner = read(&registry.core.fetch).clone();
        registry.set_range_fetch(Arc::new(move |a, b, c, d, e, f| {
            while !gate.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(2));
            }
            inner(a, b, c, d, e, f)
        }));
        let first = registry.start(spec(), "c").unwrap();
        let second = registry.start(spec(), "c").unwrap();
        // Another client cannot cancel it: to it the job is not there.
        assert!(registry.cancel(&second, "other").is_none());
        let job = registry.cancel(&second, "c").unwrap();
        assert_eq!(job.status(), JobStatus::Cancelled);
        release.store(true, Ordering::SeqCst);
        wait_until_finished(&registry, &first);
        let state = job.state();
        assert_eq!((state.status, state.done), (JobStatus::Cancelled, 0));
        assert!(state.rows.is_empty());
    }

    fn counting_registry(calls: Arc<AtomicU64>) -> BacktestRegistry {
        let registry = registry(Duration::from_secs(3600));
        let inner = read(&registry.core.fetch).clone();
        registry.set_range_fetch(Arc::new(move |a, b, c, d, e, f| {
            calls.fetch_add(1, Ordering::SeqCst);
            inner(a, b, c, d, e, f)
        }));
        registry
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("dv-bt-registry-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_history_cache_serves_the_next_job_and_refresh_refetches() {
        let calls = Arc::new(AtomicU64::new(0));
        let registry = counting_registry(calls.clone());
        registry.set_history_cache(Some(
            HistoryCache::new(temp_dir("cache")).paging_whole_by(Arc::new(|_| true)),
        ));
        let run = |spec: JobSpec| {
            let id = registry.start(spec, "c").unwrap();
            wait_until_finished(&registry, &id);
            let job = registry.get(&id).unwrap();
            let state = job.state();
            assert_eq!(state.status, JobStatus::Done, "{:?}", state.warnings);
            assert!(state.warnings.is_empty(), "{:?}", state.warnings);
        };
        run(spec());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        run(spec());
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "the second job reached the provider"
        );
        let mut refresh = spec();
        refresh.refresh_history = true;
        run(refresh);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_broken_history_cache_warns_once_and_the_job_still_runs() {
        let blocker = temp_dir("broken");
        std::fs::write(&blocker, b"in the way").unwrap();
        let calls = Arc::new(AtomicU64::new(0));
        let registry = counting_registry(calls.clone());
        registry.set_history_cache(Some(
            HistoryCache::new(blocker.join("backtest")).paging_whole_by(Arc::new(|_| true)),
        ));
        let mut two = spec();
        two.markets.push((DataSource::Binance, "ETHUSDT".into()));
        let id = registry.start(two, "c").unwrap();
        wait_until_finished(&registry, &id);
        let job = registry.get(&id).unwrap();
        let state = job.state();
        assert_eq!(state.status, JobStatus::Done);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert!(state.rows.iter().all(|row| row.outcome.is_ok()));
        let cache_warnings: Vec<_> = state
            .warnings
            .iter()
            .filter(|warning| warning.starts_with("history cache unavailable: "))
            .collect();
        assert_eq!(cache_warnings.len(), 1, "{:?}", state.warnings);
        let _ = std::fs::remove_file(&blocker);
    }
}
