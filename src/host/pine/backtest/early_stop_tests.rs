use super::super::job::{
    FundingFetch, JobSpec, JobState, JobStatus, RangeFetch, RowOutcome, run_job,
};
use super::super::run::{compile_strategy, run_one, run_stopping};
use super::*;
use crate::mcp::types::BacktestInvalidReason;
use crate::model::pine::strategy_properties::SettingOverrides;
use degenview_market_core::market::session::SessionMode;
use degenview_market_core::{DataSource, Kline, Timeframe};
use degenview_pine::compiler::program::SymbolInfo;
use degenview_pine::strategy::{QuantityType, StrategyReport};
use degenview_pine::syntax::token::{Diagnostic, DiagnosticCategory, Limits};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const START_MS: i64 = 1_700_000_000_000;
const SPACING_MS: i64 = 15 * 60_000;

/// Buys with all the equity on the first bar and holds.
const HOLD: &str = "//@version=6\n\
strategy(\"hold\", overlay=true, initial_capital=1000, commission_value=0, \
default_qty_type=strategy.percent_of_equity, default_qty_value=100)\n\
if bar_index == 0\n    strategy.entry(\"L\", strategy.long)\n";

/// Bars whose close moves by `step` a bar from 100, never below 1.
fn trending(count: usize, step: f64) -> Vec<Kline> {
    (0..count)
        .map(|index| {
            let price = |i: usize| (100.0 + step * i as f64).max(1.0);
            let close = price(index);
            let open = if index == 0 { close } else { price(index - 1) };
            Kline {
                open_time: START_MS + index as i64 * SPACING_MS,
                close_time: START_MS + (index as i64 + 1) * SPACING_MS,
                open,
                high: open.max(close),
                low: open.min(close),
                close,
                volume: 100.0,
            }
        })
        .collect()
}

fn symbol() -> SymbolInfo {
    SymbolInfo::of_market(DataSource::Binance, "BTCUSDT", SessionMode::default())
}

fn run(
    source: &str,
    bars: &[Kline],
    stop: Option<f64>,
    cancel: bool,
) -> Result<(StrategyReport, usize), Diagnostic> {
    let program = compile_strategy(source)?;
    run_stopping(
        &program,
        HashMap::new(),
        symbol(),
        Timeframe::MINUTE_15,
        bars,
        &SettingOverrides::default(),
        None,
        Arc::new(AtomicBool::new(cancel)),
        stop,
        None,
    )
    .map(|(run, ran)| (run.report, ran))
}

/// The largest fall from the running peak (the initial capital at first) over `equity`.
fn drawdowns(initial: f64, equity: &[f64]) -> Vec<f64> {
    let mut peak = initial;
    equity
        .iter()
        .map(|value| {
            peak = peak.max(*value);
            (peak - value) / peak
        })
        .collect()
}

#[test]
fn only_fractions_above_zero_up_to_one_are_valid() {
    for fraction in [0.0001, 0.2, 0.5, 1.0] {
        assert!(valid_fraction(fraction), "{fraction}");
    }
    for fraction in [0.0, -0.1, 1.0001, 2.0, f64::NAN, f64::INFINITY] {
        assert!(!valid_fraction(fraction), "{fraction}");
    }
}

#[test]
fn a_history_stop_ends_the_replay_after_its_bar() {
    let program = degenview_pine::compiler::compile(
        "//@version=6\nindicator(\"count\")\nplot(bar_index)\n",
        Limits::default(),
        &crate::store::scripts::registry::LibraryRegistry,
    );
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        symbol(),
        None,
        None,
    );
    let asked = Arc::new(Mutex::new(0usize));
    let seen = Arc::clone(&asked);
    // Ends the replay after its tenth bar.
    session.set_history_stop(Box::new(move |_: &Session| {
        let mut asked = seen.lock().unwrap();
        *asked += 1;
        *asked >= 10
    }));
    let states = session
        .load_history(&trending(100, 0.1), None, None)
        .expect("runs");
    assert_eq!(states.len(), 10);
    assert_eq!(*asked.lock().unwrap(), 10);
    // The script itself ran on ten bars only.
    assert_eq!(session.output().bar_count, 10);
}

#[test]
fn a_losing_run_stops_just_past_the_threshold() {
    let bars = trending(1_000, -0.05);
    let (report, ran) = run(HOLD, &bars, Some(0.2), false).expect("runs");
    assert!(ran < bars.len(), "ran {ran}");
    assert!(ran > 300, "stopped too soon: {ran}");
    // One equity point per bar the runtime ran: none past the stop.
    assert_eq!(report.equity.len(), ran);
    let falls = drawdowns(1000.0, &report.equity);
    assert!(falls[ran - 1] > 0.2, "{}", falls[ran - 1]);
    assert!(falls[ran - 2] <= 0.2, "{}", falls[ran - 2]);
}

#[test]
fn a_profitable_run_is_unaffected() {
    let bars = trending(1_000, 0.05);
    let (stopped, ran) = run(HOLD, &bars, Some(0.2), false).expect("runs");
    assert_eq!(ran, bars.len());
    let (plain, plain_ran) = run(HOLD, &bars, None, false).expect("runs");
    assert_eq!(plain_ran, bars.len());
    assert_eq!(stopped, plain);
}

#[test]
fn without_a_stop_the_run_is_run_one() {
    let bars = trending(500, -0.05);
    let program = compile_strategy(HOLD).unwrap();
    let whole = run_one(
        &program,
        HashMap::new(),
        symbol(),
        Timeframe::MINUTE_15,
        &bars,
        &SettingOverrides::default(),
        None,
        Arc::default(),
    )
    .unwrap()
    .report;
    let (report, ran) = run(HOLD, &bars, None, false).unwrap();
    assert_eq!(ran, bars.len());
    assert_eq!(report, whole);
}

#[test]
fn cancellation_still_stops_a_run_with_a_stop() {
    let error = run(HOLD, &trending(1_000, -0.05), Some(0.2), true).unwrap_err();
    assert_eq!(error.category, DiagnosticCategory::Cancellation);
}

fn spec(source: &str, count: usize, stop: Option<f64>) -> JobSpec {
    JobSpec {
        program: compile_strategy(source).expect("compiles"),
        script_id: None,
        script_name: "test".into(),
        source_hash: "hash".into(),
        markets: vec![(DataSource::Binance, "BTCUSDT".into())],
        timeframe: Timeframe::MINUTE_15,
        from_ms: START_MS,
        to_ms: START_MS + count as i64 * SPACING_MS,
        param_sets: vec![HashMap::new()],
        param_json: vec![Default::default()],
        overrides: SettingOverrides::default(),
        leverage: None,
        maintenance_margin_rate: 0.005,
        split_at: None,
        own_data_allowed: false,
        refresh_history: false,
        funding: false,
        keep_detail: true,
        stop_drawdown_fraction: stop,
        robustness: Default::default(),
        magnifier: None,
        workers: 2,
        warnings: Vec::new(),
    }
}

fn run_rows(spec: JobSpec, bars: Vec<Kline>, cancel: Arc<AtomicBool>) -> Arc<Mutex<JobState>> {
    let fetch: RangeFetch = Arc::new(move |_, _, _, _, _, _| Ok(bars.clone()));
    let state = Arc::new(Mutex::new(JobState {
        status: JobStatus::Queued,
        done: 0,
        total: 0,
        rows: Vec::new(),
        warnings: Vec::new(),
        reads_own_data: false,
        funded_markets: Vec::new(),
        rerun: None,
    }));
    run_job(
        spec,
        fetch,
        no_funding(),
        Arc::new(|_| None),
        Arc::clone(&state),
        cancel,
    );
    state
}

fn no_funding() -> FundingFetch {
    Arc::new(|_, _, _, _| Ok(Vec::new()))
}

fn first(state: &JobState) -> &RowOutcome {
    state.rows[0].outcome.as_ref().expect("row is ok")
}

#[test]
fn a_stopped_row_is_invalid_and_measured_over_the_bars_it_ran() {
    let state = run_rows(
        spec(HOLD, 1_000, Some(0.2)),
        trending(1_000, -0.05),
        Arc::default(),
    );
    let state = state.lock().unwrap();
    let row = first(&state);
    let at = row.stopped_at_bar.expect("stopped");
    assert!(at < 999, "{at}");
    assert_eq!(row.metrics.bars, at + 1);
    assert_eq!(row.equity_points_total, at + 1);
    assert_eq!(row.metrics.last_bar_time, START_MS + at as i64 * SPACING_MS);
    assert!(!row.valid);
    assert_eq!(
        row.invalid_reasons,
        vec![BacktestInvalidReason::StoppedEarly]
    );
}

#[test]
fn a_row_that_runs_to_the_end_is_not_marked() {
    let state = run_rows(
        spec(HOLD, 1_000, Some(0.2)),
        trending(1_000, 0.05),
        Arc::default(),
    );
    let state = state.lock().unwrap();
    let row = first(&state);
    assert_eq!(row.stopped_at_bar, None);
    assert_eq!(row.metrics.bars, 1_000);
    assert!(row.valid, "{:?}", row.invalid_reasons);
}

#[test]
fn a_wiped_out_account_stops_with_that_reason() {
    // Thirty times the equity on a falling market: wiped out long before the end.
    // The account is asked for no margin, so the orders fill and no loss calls them.
    let source = HOLD.replace(
        "initial_capital=1000",
        "initial_capital=1000, margin_long=0",
    );
    let mut spec = spec(&source, 1_000, Some(1.0));
    spec.overrides.quantity = Some((QuantityType::PercentOfEquity, 3000.0));
    let state = run_rows(spec, trending(1_000, -0.05), Arc::default());
    let state = state.lock().unwrap();
    let row = first(&state);
    let at = row.stopped_at_bar.expect("stopped");
    assert!(at < 999, "{at}");
    assert_eq!(
        row.invalid_reasons,
        vec![BacktestInvalidReason::AccountWipedOut],
        "{:?}",
        row.invalid_reasons
    );
}

#[test]
fn a_job_with_a_stop_can_still_be_cancelled() {
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&cancel);
    let bars = trending(1_000, 0.05);
    let fetch: RangeFetch = Arc::new(move |_, _, _, _, _, _| {
        // Cancelled while the candles load: no row runs to the end.
        flag.store(true, Ordering::SeqCst);
        Ok(bars.clone())
    });
    let state = Arc::new(Mutex::new(JobState {
        status: JobStatus::Queued,
        done: 0,
        total: 0,
        rows: Vec::new(),
        warnings: Vec::new(),
        reads_own_data: false,
        funded_markets: Vec::new(),
        rerun: None,
    }));
    let mut spec = spec(HOLD, 1_000, Some(0.2));
    spec.param_sets = vec![HashMap::new(); 4];
    spec.param_json = vec![Default::default(); 4];
    run_job(
        spec,
        fetch,
        no_funding(),
        Arc::new(|_| None),
        Arc::clone(&state),
        cancel,
    );
    let state = state.lock().unwrap();
    assert_eq!(state.status, JobStatus::Cancelled);
    assert!(state.rows.is_empty());
}
