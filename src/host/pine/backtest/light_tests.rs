//! Light jobs (`keep_detail=false`): the table is the same, the detail is run again on demand.

use super::job::{
    FundingFetch, JobSpec, JobState, JobStatus, RangeFetch, SecurityFactory, run_job,
};
use super::rebuild_row_detail;
use super::run::compile_strategy;
use crate::model::pine::strategy_properties::SettingOverrides;
use degenview_market_core::{DataSource, Kline, Timeframe};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const START_MS: i64 = 1_700_000_000_000;
const SPACING_MS: i64 = 15 * 60_000;
const COUNT: usize = 400;

const CROSS: &str = "//@version=6\n\
strategy(\"cross\", overlay=true, initial_capital=1000, commission_value=0)\n\
fast = ta.sma(close, 5)\n\
slow = ta.sma(close, 20)\n\
if ta.crossover(fast, slow)\n    strategy.entry(\"L\", strategy.long)\n\
if ta.crossunder(fast, slow)\n    strategy.entry(\"S\", strategy.short)\n";

fn bars(count: usize) -> Vec<Kline> {
    (0..count)
        .map(|index| {
            let close = 100.0 + 10.0 * (index as f64 / 12.0).sin();
            let open = 100.0 + 10.0 * (index.saturating_sub(1) as f64 / 12.0).sin();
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

fn spec(markets: &[&str], sets: usize, keep_detail: bool) -> JobSpec {
    JobSpec {
        program: compile_strategy(CROSS).expect("compiles"),
        script_id: None,
        script_name: "test".into(),
        source_hash: "hash".into(),
        markets: markets
            .iter()
            .map(|name| (DataSource::Binance, name.to_string()))
            .collect(),
        timeframe: Timeframe::MINUTE_15,
        from_ms: START_MS,
        to_ms: START_MS + COUNT as i64 * SPACING_MS,
        param_sets: vec![HashMap::new(); sets],
        param_json: vec![Default::default(); sets],
        overrides: SettingOverrides {
            commission_percent: Some(0.1),
            ..Default::default()
        },
        leverage: Some(5.0),
        maintenance_margin_rate: 0.005,
        split_at: Some(START_MS + 200 * SPACING_MS),
        own_data_allowed: false,
        refresh_history: false,
        funding: false,
        keep_detail,
        stop_drawdown_fraction: None,
        robustness: Default::default(),
        magnifier: None,
        workers: 2,
        warnings: Vec::new(),
    }
}

fn state() -> Arc<Mutex<JobState>> {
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

fn fetch() -> RangeFetch {
    Arc::new(|_, _, _, _, _, _| Ok(bars(COUNT)))
}

fn no_funding() -> FundingFetch {
    Arc::new(|_, _, _, _| Ok(Vec::new()))
}

fn counting_security(runs: Arc<AtomicUsize>) -> SecurityFactory {
    Arc::new(move |_| {
        runs.fetch_add(1, Ordering::SeqCst);
        None
    })
}

fn run(spec: JobSpec, security: SecurityFactory, cancel: Arc<AtomicBool>) -> Arc<Mutex<JobState>> {
    let state = state();
    run_job(
        spec,
        fetch(),
        no_funding(),
        security,
        Arc::clone(&state),
        cancel,
    );
    state
}

fn by_row(state: &Mutex<JobState>) -> Vec<(usize, usize)> {
    let mut keys: Vec<_> = state
        .lock()
        .unwrap()
        .rows
        .iter()
        .map(|row| (row.market, row.param_set))
        .collect();
    keys.sort();
    keys
}

#[test]
fn the_table_is_the_same_with_and_without_detail() {
    let heavy = run(
        spec(&["A", "B"], 3, true),
        counting_security(Arc::default()),
        Arc::default(),
    );
    let light = run(
        spec(&["A", "B"], 3, false),
        counting_security(Arc::default()),
        Arc::default(),
    );
    let (heavy, light) = (heavy.lock().unwrap(), light.lock().unwrap());
    assert_eq!(heavy.rows.len(), 6);
    assert_eq!(light.rows.len(), 6);
    for key in (0..2).flat_map(|m| (0..3).map(move |p| (m, p))) {
        let find = |state: &JobState| {
            state
                .rows
                .iter()
                .find(|row| (row.market, row.param_set) == key)
                .and_then(|row| row.outcome.as_ref().ok())
                .map(|outcome| {
                    (
                        outcome.metrics.clone(),
                        outcome.liquidations,
                        outcome.valid,
                        outcome.invalid_reasons.clone(),
                        outcome.warnings.clone(),
                        outcome.equity_points_total,
                    )
                })
                .expect("row ok")
        };
        assert_eq!(find(&heavy), find(&light), "row {key:?}");
    }
    // The light rows keep no report; the heavy ones do.
    for row in &light.rows {
        let outcome = row.outcome.as_ref().unwrap();
        assert!(outcome.report.is_none() && outcome.rebuildable);
    }
    for row in &heavy.rows {
        let outcome = row.outcome.as_ref().unwrap();
        assert!(outcome.report.is_some() && !outcome.rebuildable);
    }
}

#[test]
fn a_rebuilt_detail_equals_the_kept_one_and_is_built_once() {
    let runs = Arc::new(AtomicUsize::new(0));
    let heavy = run(
        spec(&["A", "B"], 2, true),
        counting_security(Arc::default()),
        Arc::default(),
    );
    let light = run(
        spec(&["A", "B"], 2, false),
        counting_security(runs.clone()),
        Arc::default(),
    );
    let after_job = runs.load(Ordering::SeqCst);
    assert_eq!(after_job, 4);
    for (market, param_set) in by_row(&light) {
        let kept = rebuild_row_detail(&heavy, market, param_set)
            .expect("kept report")
            .report;
        let rebuilt = rebuild_row_detail(&light, market, param_set)
            .expect("rebuilt")
            .report;
        assert_eq!(*kept, *rebuilt, "row {market}/{param_set}");
        assert!(!rebuilt.trades.is_empty());
    }
    // One run per row, none for the kept ones.
    assert_eq!(runs.load(Ordering::SeqCst), after_job + 4);
    // A second read of every row is a lookup.
    for (market, param_set) in by_row(&light) {
        rebuild_row_detail(&light, market, param_set).expect("cached");
    }
    assert_eq!(runs.load(Ordering::SeqCst), after_job + 4);
}

#[test]
fn a_failed_or_unknown_row_has_no_detail_to_rebuild() {
    let light = run(
        spec(&["A"], 1, false),
        counting_security(Arc::default()),
        Arc::default(),
    );
    let unknown = rebuild_row_detail(&light, 3, 0).err().unwrap();
    assert!(unknown.contains("not finished"), "{unknown}");
    light.lock().unwrap().rows[0].outcome = Err("boom".into());
    let failed = rebuild_row_detail(&light, 0, 0).err().unwrap();
    assert!(
        failed.contains("failed") && failed.contains("boom"),
        "{failed}"
    );
}

#[test]
fn a_job_that_has_not_ended_cannot_rebuild_yet() {
    let light = run(
        spec(&["A"], 1, false),
        counting_security(Arc::default()),
        Arc::default(),
    );
    light.lock().unwrap().rerun = None;
    let early = rebuild_row_detail(&light, 0, 0).err().unwrap();
    assert!(early.contains("once the job has ended"), "{early}");
}

#[test]
fn a_cancelled_job_still_rebuilds_the_rows_it_finished() {
    let cancel = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(AtomicUsize::new(0));
    let (flag, seen) = (Arc::clone(&cancel), Arc::clone(&calls));
    // Cancels when the third run starts: at least one row has finished by then.
    let security: SecurityFactory = Arc::new(move |_| {
        if seen.fetch_add(1, Ordering::SeqCst) == 2 {
            flag.store(true, Ordering::SeqCst);
        }
        None
    });
    let light = run(spec(&["A"], 8, false), security, cancel);
    assert_eq!(light.lock().unwrap().status, JobStatus::Cancelled);
    let mut rebuilt = 0;
    for param_set in 0..8 {
        let finished = {
            let state = light.lock().unwrap();
            state
                .rows
                .iter()
                .find(|row| row.param_set == param_set)
                .map(|row| row.outcome.is_ok())
        };
        match (finished, rebuild_row_detail(&light, 0, param_set)) {
            (Some(true), Ok(detail)) => {
                rebuilt += 1;
                assert!(!detail.report.trades.is_empty());
                assert!(!detail.differs);
            }
            (Some(false), Err(reason)) => assert!(reason.contains("failed"), "{reason}"),
            (None, Err(reason)) => assert!(reason.contains("not finished"), "{reason}"),
            (finished, other) => panic!("row {param_set}: {finished:?} then {other:?}"),
        }
    }
    assert!(rebuilt >= 1);
}

/// Serves a close of 50, or of 70 once `raised` is set: what a script's trades depend on.
struct Moving {
    raised: Arc<AtomicBool>,
}

impl degenview_pine::runtime::support::SecurityDataProvider for Moving {
    fn candles(&self, _key: &degenview_pine::runtime::support::SecurityKey) -> Option<Vec<Kline>> {
        const HOUR_MS: i64 = 3_600_000;
        let close = if self.raised.load(Ordering::SeqCst) {
            70.0
        } else {
            50.0
        };
        let first = START_MS - START_MS % HOUR_MS - 2 * HOUR_MS;
        Some(
            (0..120)
                .map(|index| {
                    let open_time = first + index * HOUR_MS;
                    Kline {
                        open_time,
                        close_time: open_time + HOUR_MS,
                        open: close,
                        high: close + 1.0,
                        low: close - 1.0,
                        close,
                        volume: 1.0,
                    }
                })
                .collect(),
        )
    }
}

#[test]
fn a_rebuilt_detail_that_differs_from_the_table_is_flagged_and_stays_flagged() {
    let source = "//@version=6\n\
strategy(\"sec\", overlay=true, initial_capital=1000)\n\
s = request.security(syminfo.tickerid, \"60\", close)\n\
if s > 60 and bar_index % 40 == 0\n    strategy.entry(\"L\", strategy.long)\n\
if bar_index % 40 == 20\n    strategy.close(\"L\")\n";
    let raised = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&raised);
    let security: SecurityFactory = Arc::new(move |_| {
        Some(Box::new(Moving {
            raised: Arc::clone(&flag),
        }))
    });
    let mut light_spec = spec(&["A"], 1, false);
    light_spec.program = compile_strategy(source).expect("compiles");
    let light = run(light_spec, security, Arc::default());
    assert_eq!(light.lock().unwrap().rows.len(), 1);
    // The data moved after the run: the rerun trades where the run did not.
    raised.store(true, Ordering::SeqCst);
    let rebuilt = rebuild_row_detail(&light, 0, 0).expect("rebuilt");
    assert!(!rebuilt.report.trades.is_empty());
    assert!(rebuilt.differs);
    assert!(rebuild_row_detail(&light, 0, 0).expect("cached").differs);
}

#[test]
fn bars_are_let_go_when_no_row_can_be_rebuilt() {
    let mut failing = spec(&["A"], 1, false);
    failing.keep_detail = false;
    let fetch: RangeFetch = Arc::new(|_, _, _, _, _, _| Ok(Vec::new()));
    let state = state();
    run_job(
        failing,
        fetch,
        no_funding(),
        counting_security(Arc::default()),
        Arc::clone(&state),
        Arc::default(),
    );
    assert!(state.lock().unwrap().rerun.is_none());
}

#[test]
fn a_rebuilt_detail_of_a_funded_stopped_row_matches_the_table() {
    let mut light = spec(&["A.P"], 1, false);
    light.funding = true;
    light.stop_drawdown_fraction = Some(0.001);
    let rates: FundingFetch = Arc::new(|_, _, start, end| {
        const EIGHT_HOURS: i64 = 8 * 3_600_000;
        Ok((0..)
            .map(|index: i64| start + index * EIGHT_HOURS)
            .take_while(|time| *time <= end)
            .map(|time_ms| degenview_market_core::FundingRate {
                time_ms,
                rate: 0.001,
                mark_price: None,
            })
            .collect())
    });
    let state = state();
    run_job(
        light,
        fetch(),
        rates,
        counting_security(Arc::default()),
        Arc::clone(&state),
        Arc::default(),
    );
    {
        let state = state.lock().unwrap();
        let outcome = state.rows[0].outcome.as_ref().expect("row ran");
        assert!(outcome.funding_applied);
        assert!(
            outcome.stopped_at_bar.is_some(),
            "the run should stop early"
        );
    }
    // The detail is the raw report, as the chart would show it: it matches the table's raw figures.
    let rebuilt = rebuild_row_detail(&state, 0, 0).expect("rebuilt");
    assert!(!rebuilt.differs, "a funded, stopped row rebuilds as it ran");
}

#[test]
fn a_rebuilt_detail_past_the_jobs_budget_is_not_kept() {
    let runs = Arc::new(AtomicUsize::new(0));
    let light = run(
        spec(&["A"], 2, false),
        counting_security(runs.clone()),
        Arc::default(),
    );
    let after_job = runs.load(Ordering::SeqCst);
    // Room for no trade at all: every read runs the row again.
    {
        let mut state = light.lock().unwrap();
        let context = state.rerun.take().expect("a light job keeps its context");
        let context = Arc::into_inner(context).expect("held once").with_budget(0);
        state.rerun = Some(Arc::new(context));
    }
    let first = rebuild_row_detail(&light, 0, 0).expect("rebuilt");
    let second = rebuild_row_detail(&light, 0, 0).expect("rebuilt again");
    assert_eq!(*first.report, *second.report);
    assert_eq!(runs.load(Ordering::SeqCst), after_job + 2);
    assert!(light.lock().unwrap().rows.iter().all(|row| {
        row.outcome
            .as_ref()
            .is_ok_and(|outcome| outcome.report.is_none())
    }));
}

#[test]
fn a_rebuilt_detail_that_reads_own_data_follows_the_jobs_grant() {
    let source = "//@version=6\n\
strategy(\"own\", overlay=true, initial_capital=1000)\n\
s = request.security(syminfo.tickerid, \"60\", close)\n\
if bar_index % 40 == 0\n    strategy.entry(\"L\", strategy.long)\n\
if bar_index % 40 == 20\n    strategy.close(\"L\")\n";
    // Own data shows up only after the job ran, as when a series is swapped for the user's own.
    let own = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&own);
    let security: SecurityFactory = Arc::new(move |hold| {
        if flag.load(Ordering::SeqCst) {
            hold.mark_own_data_for_tests();
        }
        Some(Box::new(Moving {
            raised: Arc::default(),
        }))
    });
    for allowed in [false, true] {
        let mut light_spec = spec(&["A"], 1, false);
        light_spec.program = compile_strategy(source).expect("compiles");
        light_spec.own_data_allowed = allowed;
        own.store(false, Ordering::SeqCst);
        let light = run(light_spec, security.clone(), Arc::default());
        assert!(!light.lock().unwrap().reads_own_data);
        own.store(true, Ordering::SeqCst);
        let rebuilt = rebuild_row_detail(&light, 0, 0);
        if allowed {
            assert!(rebuilt.is_ok(), "{rebuilt:?}");
            assert!(light.lock().unwrap().reads_own_data);
        } else {
            let reason = rebuilt.err().unwrap();
            assert!(reason.contains("data_sources.read"), "{reason}");
            assert!(!light.lock().unwrap().reads_own_data);
        }
    }
}

#[test]
fn a_cancelled_rerun_context_rebuilds_nothing() {
    let light = run(
        spec(&["A"], 1, false),
        counting_security(Arc::default()),
        Arc::default(),
    );
    let rerun = light
        .lock()
        .unwrap()
        .rerun
        .clone()
        .expect("a light job keeps its context");
    rerun.cancel();
    let error = rebuild_row_detail(&light, 0, 0).err().unwrap();
    assert!(error.contains("cancelled"), "{error}");
}
