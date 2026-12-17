//! The batch backtest tools over a real loopback socket. Candles come from a canned fetch, so
//! nothing here reaches the network.

use super::{Harness, call, error_code, script_store_at};
use crate::host::pine::backtest::{FundingFetch, JobStatus, RangeFetch};
use crate::model::mcp::Permission;
use degenview_market::error::{ErrorKind, ProviderError};
use degenview_market_core::{DataSource, FundingRate, Kline};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const RUN: &[Permission] = &[Permission::PineBacktestsRun];
const RUN_AND_READ: &[Permission] = &[Permission::PineBacktestsRun, Permission::PineScriptsRead];

const CROSS: &str = "//@version=6\n\
strategy(\"Cross\", overlay=true, initial_capital=1000, commission_value=0)\n\
fast = input.int(5, \"fast\", minval=1)\n\
slow = input.int(20, \"slow\", minval=2)\n\
f = ta.sma(close, fast)\n\
s = ta.sma(close, slow)\n\
if ta.crossover(f, s)\n    strategy.entry(\"L\", strategy.long)\n\
if ta.crossunder(f, s)\n    strategy.entry(\"S\", strategy.short)\n";

const INDICATOR: &str = "//@version=6\nindicator(\"Ind\")\nplot(close)\n";

const FROM: &str = "2024-01-01T00:00:00Z";
const TO: &str = "2024-01-04T00:00:00Z";

/// A sine wave of 15-minute (or any timeframe's) bars over the asked range. `GAPPYUSDT` loses
/// every fifth bar; `NOPEUSDT` is unknown to the provider.
fn bars_between(symbol: &str, step: i64, start_ms: i64, end_ms: i64, max: usize) -> Vec<Kline> {
    let first = start_ms.div_euclid(step) * step;
    let mut bars: Vec<Kline> = (0..)
        .map(|index: i64| (index, first + index * step))
        .take_while(|(_, time)| *time < end_ms)
        .filter(|(index, _)| symbol != "GAPPYUSDT" || index % 5 != 4)
        .map(|(index, time)| {
            let close = 100.0 + 10.0 * (index as f64 / 12.0).sin();
            let open = 100.0 + 10.0 * ((index - 1) as f64 / 12.0).sin();
            Kline {
                open_time: time,
                close_time: time + step,
                open,
                high: open.max(close) + 0.5,
                low: open.min(close) - 0.5,
                close,
                volume: 100.0,
            }
        })
        .collect();
    let excess = bars.len().saturating_sub(max);
    bars.drain(..excess);
    bars
}

fn canned_fetch(calls: Arc<AtomicUsize>) -> RangeFetch {
    Arc::new(move |_, symbol, timeframe, start_ms, end_ms, max| {
        calls.fetch_add(1, Ordering::SeqCst);
        if symbol == "NOPEUSDT" {
            return Err(ProviderError::new(
                DataSource::Binance,
                ErrorKind::UnknownSymbol,
            ));
        }
        Ok(bars_between(
            symbol,
            timeframe.nominal_ms(),
            start_ms,
            end_ms,
            max,
        ))
    })
}

/// Funding every 8 hours at 0.01 % with no mark price; `FAILUSDT.P` fails to load.
fn canned_funding() -> FundingFetch {
    const EIGHT_HOURS: i64 = 8 * 3_600_000;
    Arc::new(|_, symbol, start_ms, end_ms| {
        if symbol == "FAILUSDT.P" {
            return Err(ProviderError::new(
                DataSource::Binance,
                ErrorKind::RateLimited,
            ));
        }
        let first = (start_ms + EIGHT_HOURS - 1).div_euclid(EIGHT_HOURS) * EIGHT_HOURS;
        Ok((0..)
            .map(|index: i64| first + index * EIGHT_HOURS)
            .take_while(|time| *time <= end_ms)
            .map(|time_ms| FundingRate {
                time_ms,
                rate: 0.0001,
                mark_price: None,
            })
            .collect())
    })
}

/// A harness whose provider is the canned one; the second value counts the fetches it served.
fn harness(grants: &[Permission]) -> (Harness, Arc<AtomicUsize>) {
    let harness = Harness::start(&[("c", "tok", grants)]);
    let calls = Arc::new(AtomicUsize::new(0));
    harness.shared.set_range_fetch(canned_fetch(calls.clone()));
    harness.shared.set_funding_fetch(canned_funding());
    harness.shared.set_security_factory(Arc::new(|_| None));
    (harness, calls)
}

fn market(symbol: &str) -> Value {
    json!({"source": "binance", "symbol": symbol})
}

fn start_args(extra: Value) -> Value {
    let mut args = json!({
        "source": CROSS,
        "markets": [market("BTCUSDT")],
        "timeframe": "15m",
        "from": FROM,
        "to": TO,
    });
    for (key, value) in extra.as_object().unwrap() {
        args[key] = value.clone();
    }
    args
}

fn start(harness: &Harness, args: Value) -> Value {
    call(&harness.url(), "tok", "degenview_start_backtest", args)
}

fn get(harness: &Harness, args: Value) -> Value {
    call(&harness.url(), "tok", "degenview_get_backtest", args)
}

fn wait_for_end(harness: &Harness, job_id: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let answer = get(harness, json!({"job_id": job_id, "limit": 200}));
        assert_eq!(answer["isError"], json!(false), "{answer}");
        let status = answer["structuredContent"]["status"].as_str().unwrap();
        if ["done", "failed", "cancelled"].contains(&status) {
            return answer["structuredContent"].clone();
        }
        assert!(Instant::now() < deadline, "the job never ended: {answer}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn seed_strategy(harness: &Harness, source: &str) -> String {
    use crate::model::pine::script::ScriptType;
    let mut store = script_store_at(&harness.scripts_root);
    store
        .create("Cross", ScriptType::Strategy, Some(source), true)
        .unwrap()
        .id
}

#[test]
fn start_backtest_rejects_bad_arguments() {
    let (harness, fetches) = harness(RUN);
    let nine: Vec<Value> = (0..9).map(|n| market(&format!("COIN{n}USDT"))).collect();
    let sets_201: Vec<Value> = (0..201).map(|n| json!({"fast": 1 + n % 5})).collect();
    let cases = [
        (
            "both script_id and source",
            start_args(json!({"script_id": "abc"})),
            "script_id",
        ),
        (
            "neither script_id nor source",
            json!({"markets": [market("BTCUSDT")], "timeframe": "15m", "from": FROM, "to": TO}),
            "script_id",
        ),
        (
            "nine markets",
            start_args(json!({"markets": nine})),
            "at most 8",
        ),
        (
            "201 combinations",
            start_args(json!({"param_sets": sets_201})),
            "200",
        ),
        (
            "an unknown input key",
            start_args(json!({"param_sets": [{"fats": 3}]})),
            "fast",
        ),
        (
            "a period over the bar ceiling",
            start_args(
                json!({"timeframe": "1m", "from": "2024-01-01T00:00:00Z", "to": "2024-08-01T00:00:00Z"}),
            ),
            "306720",
        ),
        ("leverage 0", start_args(json!({"leverage": 0})), "leverage"),
        (
            "leverage 126",
            start_args(json!({"leverage": 126})),
            "leverage",
        ),
        (
            "an indicator",
            start_args(json!({"source": INDICATOR})),
            "strategy",
        ),
        (
            "a period that ends before it starts",
            start_args(json!({"from": TO, "to": FROM})),
            "from",
        ),
        (
            "a timeframe that is none",
            start_args(json!({"timeframe": "banana"})),
            "timeframe",
        ),
    ];
    for (what, args, mentions) in cases {
        let result = start(&harness, args);
        assert_eq!(error_code(&result), "INVALID_ARGUMENT", "{what}: {result}");
        let message = result["structuredContent"]["message"].as_str().unwrap();
        assert!(message.contains(mentions), "{what}: {message}");
    }
    // Nothing was fetched and nothing was queued.
    assert_eq!(fetches.load(Ordering::SeqCst), 0);
    let listed = get(&harness, json!({}));
    assert_eq!(listed["structuredContent"]["jobs"], json!([]), "{listed}");
}

#[test]
fn a_period_over_the_cap_is_refused_with_its_estimate() {
    let (harness, fetches) = harness(RUN);
    let result = start(
        &harness,
        start_args(json!({"from": "2015-01-01T00:00:00Z", "to": "2024-01-01T00:00:00Z"})),
    );
    assert_eq!(error_code(&result), "INVALID_ARGUMENT", "{result}");
    let text = result.to_string();
    assert!(text.contains("315552"), "{text}");
    assert!(text.contains("300000"), "{text}");
    assert_eq!(fetches.load(Ordering::SeqCst), 0);
}

#[test]
fn four_years_of_15m_is_accepted() {
    let (harness, _) = harness(RUN);
    let started = start(
        &harness,
        start_args(json!({"from": "2020-01-01T00:00:00Z", "to": "2024-01-01T00:00:00Z"})),
    );
    assert_eq!(started["isError"], json!(false), "{started}");
    assert_eq!(
        started["structuredContent"]["bars_estimate_per_market"],
        json!(140_256)
    );
}

#[test]
fn start_then_poll_returns_rows() {
    let (harness, _) = harness(RUN);
    let started = start(
        &harness,
        start_args(json!({
            "markets": [market("BTCUSDT"), market("GAPPYUSDT")],
            "param_sets": [{"fast": 5, "slow": 20}, {"fast": 3, "slow": 30}],
        })),
    );
    assert_eq!(started["isError"], json!(false), "{started}");
    let started = &started["structuredContent"];
    assert_eq!(started["total_rows"], json!(4));
    assert_eq!(started["bars_estimate_per_market"], json!(288));
    let job_id = started["job_id"].as_str().unwrap().to_owned();
    assert!(job_id.starts_with("bt-"), "{job_id}");

    let done = wait_for_end(&harness, &job_id);
    assert_eq!(done["status"], "done", "{done}");
    assert_eq!(
        (done["done"].clone(), done["total"].clone()),
        (json!(4), json!(4))
    );
    // No perpetual and no leverage: nothing for the notes to say.
    assert_eq!(done["notes"], json!([]), "{done}");

    let sorted = get(&harness, json!({"job_id": job_id, "sort_by": "net_profit"}));
    let sorted = &sorted["structuredContent"];
    assert_eq!(sorted["rows_total"], json!(4));
    let rows = sorted["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    // The clean market's rows lead; the gappy market's rows are invalid and come last.
    let validity: Vec<bool> = rows
        .iter()
        .map(|row| row["valid"].as_bool().unwrap())
        .collect();
    assert_eq!(validity, [true, true, false, false], "{sorted}");
    assert!(
        rows[2]["invalid_reasons"]
            .to_string()
            .contains("history_gaps")
    );
    for pair in [(0, 1), (2, 3)] {
        let profit = |index: usize| rows[index]["metrics"]["net_profit"].as_f64().unwrap();
        assert!(profit(pair.0) >= profit(pair.1), "{sorted}");
    }
    assert_eq!(rows[0]["inputs"].as_object().unwrap().len(), 2);
    assert_eq!(rows[0]["warnings"], json!([]), "{sorted}");

    // `ascending` turns the metric's order around; invalid rows still come last.
    let rising = get(
        &harness,
        json!({"job_id": job_id, "sort_by": "net_profit", "ascending": true}),
    );
    let rising = rising["structuredContent"]["rows"]
        .as_array()
        .unwrap()
        .clone();
    let validity: Vec<bool> = rising
        .iter()
        .map(|row| row["valid"].as_bool().unwrap())
        .collect();
    assert_eq!(validity, [true, true, false, false]);
    for pair in [(0, 1), (2, 3)] {
        let profit = |index: usize| rising[index]["metrics"]["net_profit"].as_f64().unwrap();
        assert!(profit(pair.0) <= profit(pair.1), "{rising:?}");
    }
    let row = |rows: &[Value], index: usize| rows[index]["row"].clone();
    if rows[0]["metrics"]["net_profit"] != rows[1]["metrics"]["net_profit"] {
        assert_eq!(row(&rising, 0), row(rows, 1));
        assert_eq!(row(&rising, 1), row(rows, 0));
    }

    // Without a sort the rows follow (market, parameter set), invalid ones still last.
    let plain = get(&harness, json!({"job_id": job_id}));
    let order: Vec<(String, u64)> = plain["structuredContent"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["market"].as_str().unwrap().to_owned(),
                row["param_set"].as_u64().unwrap(),
            )
        })
        .collect();
    let clean = order[0].0.clone();
    assert!(clean.ends_with("BTCUSDT"), "{order:?}");
    assert_eq!(order[0].1, 0);
    assert_eq!(order[1], (clean, 1));
    assert!(order[2].0.ends_with("GAPPYUSDT"), "{order:?}");

    let paged = get(&harness, json!({"job_id": job_id, "offset": 3, "limit": 5}));
    assert_eq!(
        paged["structuredContent"]["rows"].as_array().unwrap().len(),
        1
    );
    let listed = get(&harness, json!({}));
    let jobs = listed["structuredContent"]["jobs"].as_array().unwrap();
    assert_eq!(
        (jobs.len(), jobs[0]["job_id"].as_str()),
        (1, Some(job_id.as_str()))
    );
}

#[test]
fn a_market_that_fails_to_load_fails_only_its_rows() {
    let (harness, _) = harness(RUN);
    let started = start(
        &harness,
        start_args(json!({"markets": [market("NOPEUSDT"), market("BTCUSDT")]})),
    );
    let job_id = started["structuredContent"]["job_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let done = wait_for_end(&harness, &job_id);
    assert_eq!(done["status"], "done", "{done}");
    let rows = done["rows"].as_array().unwrap();
    // The good market first, the failed row last whatever the order asked.
    assert_eq!(rows[0]["valid"], json!(true));
    assert_eq!(rows[1]["error"], "unknown symbol", "{done}");
    assert!(rows[1]["metrics"].is_null());
}

#[test]
fn row_detail_matches_the_report_shape() {
    let (harness, _) = harness(RUN);
    let started = start(&harness, start_args(json!({})));
    let job_id = started["structuredContent"]["job_id"]
        .as_str()
        .unwrap()
        .to_owned();
    wait_for_end(&harness, &job_id);

    let detail = get(
        &harness,
        json!({"job_id": job_id, "row": 0, "trades_limit": 5, "include_equity": true}),
    );
    assert_eq!(detail["isError"], json!(false), "{detail}");
    let report = &detail["structuredContent"];
    assert_eq!(report["available"], json!(true), "{report}");
    assert_eq!(report["context"]["kind"], "on_demand");
    assert_eq!(report["context"]["timeframe"], "15m");
    assert_eq!(report["context"]["bar_count"], json!(288));
    assert_eq!(report["bar_count"], json!(288));
    assert!(
        report["range"]["from"]
            .as_str()
            .unwrap()
            .starts_with("2024-01-01T00:00:00")
    );
    assert!(
        report["range"]["to"]
            .as_str()
            .unwrap()
            .starts_with("2024-01-03T23:45")
    );
    let trades = report["trades"].as_array().unwrap();
    assert!(!trades.is_empty() && trades.len() <= 5, "{report}");
    assert!(report["trades_total"].as_u64().unwrap() >= trades.len() as u64);
    assert!(report["metrics"]["net_profit"].is_number());
    assert_eq!(report["settings"]["initial_capital"], json!(1000.0));
    assert!(!report["equity_curve"].as_array().unwrap().is_empty());

    let missing = get(&harness, json!({"job_id": job_id, "row": 7}));
    assert_eq!(error_code(&missing), "NOT_FOUND", "{missing}");
    let unknown = get(&harness, json!({"job_id": "bt-99"}));
    assert_eq!(error_code(&unknown), "NOT_FOUND", "{unknown}");
}

#[test]
fn permission_is_required_and_rechecked() {
    let harness = Harness::start(&[("none", "none-tok", &[]), ("c", "tok", RUN)]);
    harness.shared.set_range_fetch(canned_fetch(Arc::default()));
    harness.shared.set_security_factory(Arc::new(|_| None));
    for tool in [
        "degenview_start_backtest",
        "degenview_get_backtest",
        "degenview_cancel_backtest",
    ] {
        let denied = call(
            &harness.url(),
            "none-tok",
            tool,
            start_args(json!({"job_id": "bt-1"})),
        );
        assert_eq!(error_code(&denied), "PERMISSION_DENIED", "{tool}: {denied}");
    }

    let started = start(&harness, start_args(json!({})));
    let job_id = started["structuredContent"]["job_id"]
        .as_str()
        .unwrap()
        .to_owned();
    wait_for_end(&harness, &job_id);

    // The grant is taken away while the job is still held: the next read is refused.
    let revoked: Vec<_> = harness
        .shared
        .clients()
        .into_iter()
        .map(|mut c| {
            if c.id == "c" {
                c.permissions = crate::model::mcp::PermissionSet::none();
            }
            c
        })
        .collect();
    harness.shared.replace(revoked, harness.shared.global());
    let refused = get(&harness, json!({"job_id": job_id}));
    assert_eq!(error_code(&refused), "PERMISSION_DENIED", "{refused}");
}

#[test]
fn stopping_the_server_cancels_jobs() {
    let mut harness = Harness::start(&[("c", "tok", RUN)]);
    let entered = Arc::new(AtomicBool::new(false));
    let release = Arc::new(AtomicBool::new(false));
    {
        let (entered, release) = (entered.clone(), release.clone());
        let inner = canned_fetch(Arc::default());
        harness
            .shared
            .set_range_fetch(Arc::new(move |s, sym, tf, a, b, max| {
                entered.store(true, Ordering::SeqCst);
                while !release.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                inner(s, sym, tf, a, b, max)
            }));
    }
    harness.shared.set_security_factory(Arc::new(|_| None));
    let started = start(&harness, start_args(json!({})));
    let job_id = started["structuredContent"]["job_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let deadline = Instant::now() + Duration::from_secs(30);
    while !entered.load(Ordering::SeqCst) {
        assert!(Instant::now() < deadline, "the job never began loading");
        std::thread::sleep(Duration::from_millis(5));
    }
    let job = harness
        .shared
        .backtests()
        .get(&job_id)
        .expect("the job is held");
    assert_eq!(job.status(), JobStatus::LoadingData);

    harness.stop_server();
    release.store(true, Ordering::SeqCst);
    let deadline = Instant::now() + Duration::from_secs(60);
    while job.status() != JobStatus::Cancelled {
        assert!(
            Instant::now() < deadline,
            "still {:?} after the server stopped",
            job.status()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn cancelling_a_job_keeps_its_finished_rows_and_is_idempotent() {
    let (harness, _) = harness(RUN);
    let started = start(&harness, start_args(json!({})));
    let job_id = started["structuredContent"]["job_id"]
        .as_str()
        .unwrap()
        .to_owned();
    wait_for_end(&harness, &job_id);
    for _ in 0..2 {
        let cancelled = call(
            &harness.url(),
            "tok",
            "degenview_cancel_backtest",
            json!({"job_id": job_id}),
        );
        assert_eq!(cancelled["isError"], json!(false), "{cancelled}");
        // A finished job stays finished.
        assert_eq!(cancelled["structuredContent"]["status"], "done");
        assert_eq!(cancelled["structuredContent"]["done"], json!(1));
    }
    let unknown = call(
        &harness.url(),
        "tok",
        "degenview_cancel_backtest",
        json!({"job_id": "bt-404"}),
    );
    assert_eq!(error_code(&unknown), "NOT_FOUND", "{unknown}");
}

#[test]
fn script_id_needs_scripts_read() {
    let (without, _) = harness(RUN);
    let id = seed_strategy(&without, CROSS);
    let mut args = start_args(json!({"script_id": id}));
    args.as_object_mut().unwrap().remove("source");
    let denied = start(&without, args.clone());
    assert_eq!(error_code(&denied), "PERMISSION_DENIED", "{denied}");
    let message = denied["structuredContent"]["message"].as_str().unwrap();
    assert!(
        message.contains("pine.scripts.read") && message.contains("Settings"),
        "{message}"
    );

    let (with, _) = harness(&[
        Permission::PineBacktestsRun,
        Permission::PineScriptsRead,
        Permission::PineScriptsList,
    ]);
    let id = seed_strategy(&with, CROSS);
    args["script_id"] = json!(id);
    let started = start(&with, args);
    assert_eq!(started["isError"], json!(false), "{started}");
    let job_id = started["structuredContent"]["job_id"]
        .as_str()
        .unwrap()
        .to_owned();
    wait_for_end(&with, &job_id);
    let detail = get(&with, json!({"job_id": job_id, "row": 0}));
    assert_eq!(
        detail["structuredContent"]["context"]["script_id"],
        json!(id)
    );
    assert_eq!(
        detail["structuredContent"]["context"]["script_status"],
        "unchanged"
    );

    let missing = start(&with, {
        let mut args = start_args(json!({"script_id": "no-such-script"}));
        args.as_object_mut().unwrap().remove("source");
        args
    });
    assert_eq!(error_code(&missing), "NOT_FOUND", "{missing}");
}

#[test]
fn the_registry_keeps_at_most_eight_jobs() {
    let (harness, _) = harness(RUN);
    let mut ids = Vec::new();
    for _ in 0..8 {
        let started = start(&harness, start_args(json!({})));
        assert_eq!(started["isError"], json!(false), "{started}");
        ids.push(
            started["structuredContent"]["job_id"]
                .as_str()
                .unwrap()
                .to_owned(),
        );
    }
    // Held and unfinished jobs are never evicted: a ninth start waits for room.
    let ninth = start(&harness, start_args(json!({})));
    if ninth["isError"] == json!(true) {
        assert_eq!(error_code(&ninth), "RESOURCE_LIMIT", "{ninth}");
    }
    wait_for_end(&harness, ids.last().unwrap());
    // Once finished, the oldest finished job makes room.
    let tenth = start(&harness, start_args(json!({})));
    assert_eq!(tenth["isError"], json!(false), "{tenth}");
    assert_eq!(harness.shared.backtests().len(), 8);
    let gone = get(&harness, json!({"job_id": ids[0]}));
    assert_eq!(error_code(&gone), "NOT_FOUND", "{gone}");
}

#[test]
fn notes_name_only_what_applies_to_the_job() {
    let (harness, _) = harness(RUN);
    let started = start(
        &harness,
        start_args(json!({"markets": [market("BTCUSDT.P")], "leverage": 2})),
    );
    assert_eq!(started["isError"], json!(false), "{started}");
    let job_id = started["structuredContent"]["job_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let done = wait_for_end(&harness, &job_id);
    let notes = done["notes"].to_string();
    assert!(
        notes.contains("unding") && notes.contains("mark price"),
        "{notes}"
    );

    // A spot market with a leverage: only the liquidation note.
    let started = start(&harness, start_args(json!({"leverage": 2})));
    let job_id = started["structuredContent"]["job_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let done = wait_for_end(&harness, &job_id);
    let notes = done["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].as_str().unwrap().contains("mark price"));
}

#[test]
fn an_inline_source_needs_no_script_library() {
    let (harness, _) = harness(RUN);
    harness.shared.set_script_locator(Box::new(|| None));
    let started = start(&harness, start_args(json!({})));
    assert_eq!(started["isError"], json!(false), "{started}");
    let job_id = started["structuredContent"]["job_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(wait_for_end(&harness, &job_id)["status"], "done");
}

const READS_SECURITY: &str = "//@version=6\n\
strategy(\"Sec\", overlay=true, initial_capital=1000)\n\
s = request.security(syminfo.tickerid, \"60\", close)\n\
if bar_index % 40 == 0\n    strategy.entry(\"L\", strategy.long)\n";

#[test]
fn a_job_that_reads_own_data_is_shown_only_with_data_sources_read() {
    const OWN: &[Permission] = &[Permission::PineBacktestsRun, Permission::DataSourcesRead];
    let harness = Harness::start(&[("c", "tok", RUN), ("o", "own-tok", OWN)]);
    harness.shared.set_range_fetch(canned_fetch(Arc::default()));
    // Every series the scripts read is the user's own.
    harness.shared.set_security_factory(Arc::new(|hold| {
        hold.mark_own_data_for_tests();
        None
    }));
    let as_client = |token: &str, tool: &str, args: Value| call(&harness.url(), token, tool, args);
    let wait = |token: &str, job_id: &str| {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let answer = as_client(token, "degenview_get_backtest", json!({"job_id": job_id}));
            assert_eq!(answer["isError"], json!(false), "{answer}");
            let status = answer["structuredContent"]["status"].as_str().unwrap();
            if ["done", "failed", "cancelled"].contains(&status) {
                return answer["structuredContent"].clone();
            }
            assert!(Instant::now() < deadline, "the job never ended: {answer}");
            std::thread::sleep(Duration::from_millis(20));
        }
    };

    // Started with the grant: the rows stand, for a reader with the grant only.
    let started = as_client(
        "own-tok",
        "degenview_start_backtest",
        start_args(json!({"source": READS_SECURITY})),
    );
    assert_eq!(started["isError"], json!(false), "{started}");
    let job_id = started["structuredContent"]["job_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let done = wait("own-tok", &job_id);
    assert!(done["rows"][0]["error"].is_null(), "{done}");
    assert!(done["rows"][0]["metrics"].is_object(), "{done}");
    for args in [
        json!({"job_id": job_id}),
        json!({"job_id": job_id, "row": 0}),
    ] {
        let refused = as_client("tok", "degenview_get_backtest", args.clone());
        assert_eq!(
            error_code(&refused),
            "PERMISSION_DENIED",
            "{args}: {refused}"
        );
        let message = refused["structuredContent"]["message"].as_str().unwrap();
        assert!(message.contains("data_sources.read"), "{message}");
        let allowed = as_client("own-tok", "degenview_get_backtest", args);
        assert_eq!(allowed["isError"], json!(false), "{allowed}");
    }
    // The job list stays readable: it carries no values.
    let listed = as_client("tok", "degenview_get_backtest", json!({}));
    assert_eq!(listed["isError"], json!(false), "{listed}");

    // Started without the grant: every row fails, and says why, to the client that started it
    // as to any other: the job holds nothing of own data.
    let started = as_client(
        "tok",
        "degenview_start_backtest",
        start_args(json!({"source": READS_SECURITY})),
    );
    let job_id = started["structuredContent"]["job_id"]
        .as_str()
        .unwrap()
        .to_owned();
    for token in ["tok", "own-tok"] {
        let done = wait(token, &job_id);
        assert_eq!(
            done["rows"][0]["error"], "reads your own data, which needs data_sources.read",
            "{token}: {done}"
        );
        assert!(done["rows"][0]["metrics"].is_null());
    }
    let row = as_client(
        "tok",
        "degenview_get_backtest",
        json!({"job_id": job_id, "row": 0}),
    );
    assert_eq!(row["isError"], json!(false), "{row}");
    let reason = row["structuredContent"]["reason"].as_str().unwrap();
    assert!(reason.contains("data_sources.read"), "{reason}");
}

#[test]
fn only_the_client_that_started_a_job_may_cancel_it() {
    let harness = Harness::start(&[("c", "tok", RUN), ("d", "other-tok", RUN)]);
    harness.shared.set_range_fetch(canned_fetch(Arc::default()));
    harness.shared.set_security_factory(Arc::new(|_| None));
    let started = start(&harness, start_args(json!({})));
    let job_id = started["structuredContent"]["job_id"]
        .as_str()
        .unwrap()
        .to_owned();
    // To another client the job is not there, as an unknown one is not.
    let refused = call(
        &harness.url(),
        "other-tok",
        "degenview_cancel_backtest",
        json!({"job_id": job_id}),
    );
    assert_eq!(error_code(&refused), "NOT_FOUND", "{refused}");
    // It can still read the job; the one that started it cancels it.
    let read = call(
        &harness.url(),
        "other-tok",
        "degenview_get_backtest",
        json!({"job_id": job_id}),
    );
    assert_eq!(read["isError"], json!(false), "{read}");
    let cancelled = call(
        &harness.url(),
        "tok",
        "degenview_cancel_backtest",
        json!({"job_id": job_id}),
    );
    assert_eq!(cancelled["isError"], json!(false), "{cancelled}");
}

#[test]
fn a_saved_scripts_name_is_shown_only_with_scripts_list() {
    const LISTS: &[Permission] = &[Permission::PineBacktestsRun, Permission::PineScriptsList];
    let harness = Harness::start(&[("c", "tok", RUN_AND_READ), ("l", "list-tok", LISTS)]);
    harness.shared.set_range_fetch(canned_fetch(Arc::default()));
    harness.shared.set_security_factory(Arc::new(|_| None));
    let id = seed_strategy(&harness, CROSS);
    let mut args = start_args(json!({"script_id": id}));
    args.as_object_mut().unwrap().remove("source");
    let started = start(&harness, args);
    assert_eq!(started["isError"], json!(false), "{started}");
    let job_id = started["structuredContent"]["job_id"]
        .as_str()
        .unwrap()
        .to_owned();
    wait_for_end(&harness, &job_id);
    let read = |token: &str, args: Value| {
        let answer = call(&harness.url(), token, "degenview_get_backtest", args);
        assert_eq!(answer["isError"], json!(false), "{answer}");
        answer["structuredContent"].clone()
    };

    // Without pine.scripts.list: no id and no name, in the list and in a row's report.
    let listed = read("tok", json!({}));
    assert!(listed["jobs"][0]["script_id"].is_null(), "{listed}");
    assert_eq!(listed["jobs"][0]["script_name"], "", "{listed}");
    let row = read("tok", json!({"job_id": job_id, "row": 0}));
    assert!(row["context"]["script_id"].is_null(), "{row}");
    assert_eq!(row["context"]["script_name"], "", "{row}");
    // Nor whether it was edited or deleted since.
    assert_eq!(row["context"]["script_status"], "unknown", "{row}");

    // With it: both.
    let listed = read("list-tok", json!({}));
    assert_eq!(listed["jobs"][0]["script_id"], json!(id), "{listed}");
    assert_eq!(listed["jobs"][0]["script_name"], "Cross", "{listed}");
    let row = read("list-tok", json!({"job_id": job_id, "row": 0}));
    assert_eq!(row["context"]["script_id"], json!(id), "{row}");
    assert_eq!(row["context"]["script_name"], "Cross", "{row}");
    assert_eq!(row["context"]["script_status"], "unchanged", "{row}");

    // Pine text given with the call names no saved script: its title is shown to every reader.
    let started = start(&harness, start_args(json!({})));
    let job_id = started["structuredContent"]["job_id"]
        .as_str()
        .unwrap()
        .to_owned();
    wait_for_end(&harness, &job_id);
    let row = read("tok", json!({"job_id": job_id, "row": 0}));
    assert_eq!(row["context"]["script_name"], "Cross", "{row}");
}

#[test]
fn a_row_detail_lists_its_months() {
    let (harness, _) = harness(RUN);
    // Ten days of 15-minute bars: the equity stored for the row is thinned, the months are not.
    let started = start(
        &harness,
        start_args(json!({"to": "2024-01-11T00:00:00Z", "param_sets": [{"fast": 3, "slow": 9}]})),
    );
    let job_id = started["structuredContent"]["job_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let done = wait_for_end(&harness, &job_id);
    let detail = get(&harness, json!({"job_id": job_id, "row": 0}));
    let months = detail["structuredContent"]["months"].as_array().unwrap();
    assert_eq!(months.len(), 1, "{detail}");
    assert_eq!(months[0]["month"], "2024-01");
    let first = done["rows"][0]["metrics"]["return_fraction"]
        .as_f64()
        .unwrap();
    let month = months[0]["return_fraction"].as_f64().unwrap();
    assert!((month - first).abs() < 1e-9, "{detail}");
    // The table row carries the new figures too.
    let years = done["rows"][0]["metrics"]["years"].as_array().unwrap();
    assert_eq!(years[0]["year"], json!(2024));
}

#[test]
fn a_row_too_big_to_keep_still_lists_its_months() {
    let (harness, _) = harness(RUN);
    // A month of 1m bars with a trade every other bar: past the trades a row keeps a report for.
    let churn = "//@version=6\n\
strategy(\"churn\", overlay=true, initial_capital=1000, commission_value=0)\n\
if bar_index % 2 == 0\n    strategy.entry(\"L\", strategy.long)\n\
else\n    strategy.close(\"L\")\n";
    let started = start(
        &harness,
        start_args(json!({
            "source": churn,
            "timeframe": "1m",
            "to": "2024-02-01T00:00:00Z",
        })),
    );
    let job_id = started["structuredContent"]["job_id"]
        .as_str()
        .unwrap()
        .to_owned();
    // The run takes seconds: poll slowly, the server rate-limits a fast poller.
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let answer = get(&harness, json!({"job_id": job_id, "limit": 1}));
        if answer["structuredContent"]["status"] == "done" {
            break;
        }
        assert!(Instant::now() < deadline, "the job never ended: {answer}");
        std::thread::sleep(Duration::from_millis(500));
    }
    let detail = get(&harness, json!({"job_id": job_id, "row": 0}));
    let report = &detail["structuredContent"];
    assert_eq!(report["available"], json!(false), "{report}");
    let months = report["months"].as_array().unwrap();
    assert_eq!(months.len(), 1, "{report}");
    assert_eq!(months[0]["month"], "2024-01");
}

#[test]
fn row_detail_metrics_match_the_table_over_a_long_run() {
    let (harness, _) = harness(RUN);
    // Ten days of 15-minute bars: 960 points, thinned to 200 when the row is stored.
    let started = start(
        &harness,
        start_args(json!({"to": "2024-01-11T00:00:00Z", "param_sets": [{"fast": 3, "slow": 9}]})),
    );
    let job_id = started["structuredContent"]["job_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let done = wait_for_end(&harness, &job_id);
    let table = &done["rows"][0]["metrics"];
    assert_eq!(table["bars"], json!(960), "{done}");
    let detail = get(
        &harness,
        json!({"job_id": job_id, "row": 0, "include_equity": true}),
    );
    let detail = &detail["structuredContent"];
    assert_eq!(detail["equity_points_total"], json!(960), "{detail}");
    assert_eq!(detail["equity_curve"].as_array().unwrap().len(), 200);
    for key in [
        "max_drawdown",
        "max_drawdown_fraction",
        "net_profit",
        "final_equity",
        "return_fraction",
        "closed_trades",
    ] {
        assert_eq!(detail["metrics"][key], table[key], "{key}: {detail}");
    }
}

#[test]
fn refresh_history_refetches_what_the_cache_holds() {
    let (harness, calls) = harness(RUN);
    let dir = std::env::temp_dir().join(format!("dv-mcp-bt-cache-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    harness.shared.set_history_cache(Some(
        crate::host::pine::backtest::HistoryCache::new(dir).paging_whole_by(Arc::new(|_| true)),
    ));
    let run = |extra: Value| {
        let started = start(&harness, start_args(extra));
        assert_eq!(started["isError"], json!(false), "{started}");
        let job_id = started["structuredContent"]["job_id"].as_str().unwrap();
        let done = wait_for_end(&harness, job_id);
        assert_eq!(done["status"], json!("done"), "{done}");
    };
    run(json!({}));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    run(json!({"refresh_history": false}));
    assert_eq!(calls.load(Ordering::SeqCst), 1, "the cache was not used");
    run(json!({"refresh_history": true}));
    assert_eq!(
        calls.load(Ordering::SeqCst),
        2,
        "refresh_history did not refetch"
    );
}
fn finished_job(harness: &Harness, args: Value) -> (String, Value) {
    let started = start(harness, start_args(args));
    assert_eq!(started["isError"], json!(false), "{started}");
    let job_id = started["structuredContent"]["job_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let done = wait_for_end(harness, &job_id);
    assert_eq!(done["status"], "done", "{done}");
    (job_id, done)
}

#[test]
fn the_table_includes_funding_and_the_detail_matches_the_raw_report() {
    let (harness, _) = harness(RUN);
    let (job_id, done) = finished_job(&harness, json!({"markets": [market("BTCUSDT.P")]}));
    let metrics = &done["rows"][0]["metrics"];
    let funding = metrics["funding"].as_f64().expect("funding applied");
    assert!(funding != 0.0, "{metrics}");
    assert!(metrics["funding_events"].as_u64().unwrap() > 0, "{metrics}");
    let raw_net = metrics["net_profit_without_funding"].as_f64().unwrap();

    let detail = get(&harness, json!({"job_id": job_id, "row": 0}));
    let detail = &detail["structuredContent"];
    // The detail is the chart's view: its figures are the raw ones.
    assert_eq!(detail["metrics"]["net_profit"].as_f64().unwrap(), raw_net);
    let raw_equity = detail["metrics"]["final_equity"].as_f64().unwrap();
    let table_equity = metrics["final_equity"].as_f64().unwrap();
    assert!(
        (table_equity - raw_equity - funding).abs() < 1e-6,
        "{table_equity} {raw_equity} {funding}"
    );
    assert!(
        detail["notes"].to_string().contains("excludes funding"),
        "{detail}"
    );
}

#[test]
fn notes_name_the_markets_with_and_without_funding() {
    let (harness, _) = harness(RUN);
    let (_, done) = finished_job(
        &harness,
        json!({"markets": [market("BTCUSDT.P"), market("FAILUSDT.P"), market("ETHUSDT")]}),
    );
    let notes = done["notes"].as_array().unwrap();
    assert_eq!(
        notes,
        &vec![
            json!("Funding included from Binance funding rates for: BTCUSDT.P."),
            json!(
                "Funding is timed to the bar: a position pays every funding event from the open \
                 of the bar it filled in, and the equity curve moves from the event's bar. \
                 Liquidation is checked on the run before funding, so funding draining the \
                 margin does not make a row liquidated."
            ),
            json!("Funding not modelled for: FAILUSDT.P."),
        ],
        "{done}"
    );
    assert!(
        done["warnings"]
            .to_string()
            .contains("FAILUSDT.P: funding rates not loaded"),
        "{done}"
    );
    let rows = done["rows"].as_array().unwrap();
    let funding = |index: usize| rows[index]["metrics"]["funding"].clone();
    assert!(funding(0).is_number(), "{done}");
    assert_eq!(funding(1), Value::Null, "{done}");
    assert_eq!(funding(2), Value::Null, "{done}");
    // Without funding a row is still valid.
    assert_eq!(rows[1]["valid"], json!(true), "{done}");
}

#[test]
fn funding_false_leaves_figures_raw() {
    let (harness, _) = harness(RUN);
    let (job_id, done) = finished_job(
        &harness,
        json!({"markets": [market("BTCUSDT.P")], "funding": false}),
    );
    let metrics = &done["rows"][0]["metrics"];
    assert_eq!(metrics["funding"], Value::Null, "{metrics}");
    assert_eq!(metrics["funding_events"], json!(0));
    assert_eq!(metrics["net_profit_without_funding"], Value::Null);
    assert_eq!(
        done["notes"],
        json!(["Funding not modelled for: BTCUSDT.P."]),
        "{done}"
    );
    let detail = get(&harness, json!({"job_id": job_id, "row": 0}));
    let detail = &detail["structuredContent"];
    assert_eq!(detail["metrics"]["net_profit"], metrics["net_profit"]);
    assert!(!detail["notes"].to_string().contains("excludes funding"));
}

fn start_job(harness: &Harness, extra: Value) -> String {
    let started = start(harness, start_args(extra));
    assert_eq!(started["isError"], json!(false), "{started}");
    started["structuredContent"]["job_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// A row's detail with what belongs to the job (its id) taken out.
fn row_detail(harness: &Harness, job_id: &str, row: usize) -> Value {
    let answer = get(
        harness,
        json!({"job_id": job_id, "row": row, "trades_limit": 200, "include_equity": true}),
    );
    assert_eq!(answer["isError"], json!(false), "{answer}");
    let mut detail = answer["structuredContent"].clone();
    detail["chart_id"] = Value::Null;
    detail
}

#[test]
fn keep_detail_false_gives_the_same_table_and_the_same_row_detail() {
    let (harness, _) = harness(RUN);
    let extra = json!({
        "markets": [market("BTCUSDT"), market("ETHUSDT")],
        "param_sets": [{"fast": 3}, {"fast": 5}, {"fast": 8}],
        "leverage": 5,
    });
    let heavy = start_job(&harness, extra.clone());
    let heavy_done = wait_for_end(&harness, &heavy);
    let mut light_args = extra;
    light_args["keep_detail"] = json!(false);
    let light = start_job(&harness, light_args);
    let light_done = wait_for_end(&harness, &light);
    assert_eq!(heavy_done["rows"], light_done["rows"]);
    assert_eq!(heavy_done["warnings"], light_done["warnings"]);
    assert_eq!(heavy_done["notes"], light_done["notes"]);
    assert_eq!(heavy_done["rows"].as_array().unwrap().len(), 6);
    for row in 0..6 {
        let kept = row_detail(&harness, &heavy, row);
        let rebuilt = row_detail(&harness, &light, row);
        assert_eq!(kept["available"], json!(true), "{kept}");
        assert_eq!(kept, rebuilt, "row {row}");
    }
}

#[test]
fn a_light_rows_detail_is_built_once() {
    let (harness, fetches) = harness(RUN);
    let runs = Arc::new(AtomicUsize::new(0));
    let counter = runs.clone();
    harness.shared.set_security_factory(Arc::new(move |_| {
        counter.fetch_add(1, Ordering::SeqCst);
        None
    }));
    let job = start_job(&harness, json!({"keep_detail": false}));
    wait_for_end(&harness, &job);
    let (after_job, fetched) = (runs.load(Ordering::SeqCst), fetches.load(Ordering::SeqCst));
    assert_eq!(after_job, 1);
    let first = row_detail(&harness, &job, 0);
    assert_eq!(runs.load(Ordering::SeqCst), after_job + 1);
    let second = row_detail(&harness, &job, 0);
    assert_eq!(runs.load(Ordering::SeqCst), after_job + 1);
    assert_eq!(first, second);
    // The bars the job held are used again: nothing is fetched for the rebuild.
    assert_eq!(fetches.load(Ordering::SeqCst), fetched);
}

#[test]
fn a_light_jobs_failed_and_cancelled_rows_answer_sensibly() {
    let (harness, _) = harness(RUN);
    let job = start_job(
        &harness,
        json!({"keep_detail": false, "markets": [market("NOPEUSDT"), market("BTCUSDT")]}),
    );
    wait_for_end(&harness, &job);
    let failed = row_detail(&harness, &job, 0);
    let report = &failed;
    assert_eq!(report["available"], json!(false), "{failed}");
    assert!(
        report["reason"].as_str().unwrap().contains("failed"),
        "{failed}"
    );
    // Cancelling an ended job keeps its table but stops rebuilding its rows' details.
    let cancelled = call(
        &harness.url(),
        "tok",
        "degenview_cancel_backtest",
        json!({"job_id": job}),
    );
    assert_eq!(cancelled["isError"], json!(false), "{cancelled}");
    let after = get(&harness, json!({"job_id": job}));
    assert_eq!(after["structuredContent"]["status"], "done", "{after}");
    let stopped = row_detail(&harness, &job, 1);
    assert_eq!(stopped["available"], json!(false), "{stopped}");
    assert!(
        stopped["reason"].as_str().unwrap().contains("cancelled"),
        "{stopped}"
    );
    // A job cancelled before it ran has no rows at all.
    let missing = get(&harness, json!({"job_id": job, "row": 9}));
    assert_eq!(error_code(&missing), "NOT_FOUND", "{missing}");
}

#[test]
fn stop_drawdown_fraction_must_be_above_zero_and_at_most_one() {
    let (harness, fetches) = harness(RUN);
    for fraction in [json!(0), json!(-0.1), json!(1.5)] {
        let result = start(
            &harness,
            start_args(json!({"stop_drawdown_fraction": fraction})),
        );
        assert_eq!(
            error_code(&result),
            "INVALID_ARGUMENT",
            "{fraction}: {result}"
        );
        let message = result["structuredContent"]["message"].as_str().unwrap();
        assert!(message.contains("stop_drawdown_fraction"), "{message}");
    }
    assert_eq!(fetches.load(Ordering::SeqCst), 0);
    let accepted = start(&harness, start_args(json!({"stop_drawdown_fraction": 1})));
    assert_eq!(accepted["isError"], json!(false), "{accepted}");
}

#[test]
fn a_row_stopped_early_says_where_and_why() {
    let (harness, _) = harness(RUN);
    // A tiny threshold: the first fall of the equity stops the run.
    let started = start(
        &harness,
        start_args(json!({"stop_drawdown_fraction": 0.0001})),
    );
    let job_id = started["structuredContent"]["job_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let done = wait_for_end(&harness, &job_id);
    let row = &done["rows"][0];
    assert_eq!(row["valid"], json!(false), "{done}");
    assert_eq!(row["invalid_reasons"], json!(["stopped_early"]), "{row}");
    let at = row["stopped_at_bar"].as_u64().expect("stopped_at_bar");
    assert_eq!(row["metrics"]["bars"], json!(at + 1), "{row}");
    assert!(at + 1 < 288, "{row}");
    let stopped_at = row["stopped_at"].as_str().expect("stopped_at");
    assert!(stopped_at.starts_with("2024-01-0"), "{stopped_at}");

    // Without the option nothing is stopped and the fields are absent.
    let plain = start(&harness, start_args(json!({})));
    let job_id = plain["structuredContent"]["job_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let done = wait_for_end(&harness, &job_id);
    let row = done["rows"][0].as_object().unwrap();
    assert!(!row.contains_key("stopped_at_bar"), "{row:?}");
    assert!(!row.contains_key("stopped_at"), "{row:?}");
    assert_eq!(row["metrics"]["bars"], json!(288));
}

#[test]
fn robustness_arguments_are_validated_and_reach_the_rows() {
    let (harness, _) = harness(RUN);
    for (what, extra, mentions) in [
        ("one window", json!({"windows": 1}), "windows"),
        ("25 windows", json!({"windows": 25}), "windows"),
        ("99 resamples", json!({"monte_carlo": 99}), "monte_carlo"),
        (
            "10001 resamples",
            json!({"monte_carlo": 10001}),
            "monte_carlo",
        ),
    ] {
        let result = start(&harness, start_args(extra));
        assert_eq!(error_code(&result), "INVALID_ARGUMENT", "{what}: {result}");
        let message = result["structuredContent"]["message"].as_str().unwrap();
        assert!(message.contains(mentions), "{what}: {message}");
    }
    let started = start(
        &harness,
        start_args(json!({
            "windows": 3,
            "monte_carlo": 100,
            "param_sets": [{"fast": 5}, {"fast": 3}, {"fast": 7}],
        })),
    );
    assert_eq!(started["isError"], json!(false), "{started}");
    let job_id = started["structuredContent"]["job_id"].as_str().unwrap();
    let done = wait_for_end(&harness, job_id);
    let rows = done["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 3, "{done}");
    for row in rows {
        let metrics = &row["metrics"];
        assert_eq!(metrics["windows"].as_array().unwrap().len(), 3, "{row}");
        assert!(metrics["profitable_windows"].as_u64().unwrap() <= 3);
        // Present as a nullable field; three numeric sets give a share.
        assert!(metrics["neighbour_profitable_share"].is_number(), "{row}");
    }
    // Without the options the row carries none of the optional figures.
    let plain = start(&harness, start_args(json!({})));
    let plain = wait_for_end(
        &harness,
        plain["structuredContent"]["job_id"].as_str().unwrap(),
    );
    let metrics = &plain["rows"][0]["metrics"];
    assert!(metrics.get("windows").is_none(), "{plain}");
    assert!(metrics.get("mc_ruin_probability").is_none(), "{plain}");
    assert!(metrics["neighbour_profitable_share"].is_null(), "{plain}");
}

#[test]
fn a_magnifier_must_be_a_shorter_timeframe_that_divides_the_bar() {
    let (harness, fetches) = harness(RUN);
    for magnifier in ["15m", "1h", "7m", "nope", "1M"] {
        let result = start(&harness, start_args(json!({"magnifier": magnifier})));
        assert_eq!(
            error_code(&result),
            "INVALID_ARGUMENT",
            "{magnifier}: {result}"
        );
    }
    // Six years of 15m bars are under their own cap, but not their 1m candles.
    let result = start(
        &harness,
        start_args(json!({
            "from": "2018-01-01T00:00:00Z",
            "to": "2024-01-01T00:00:00Z",
            "magnifier": "1m",
        })),
    );
    assert_eq!(error_code(&result), "INVALID_ARGUMENT", "{result}");
    let text = result.to_string();
    assert!(text.contains("3155040"), "{text}");
    assert!(text.contains("3000000"), "{text}");
    assert_eq!(fetches.load(Ordering::SeqCst), 0);
}

#[test]
fn rows_that_used_the_magnifier_say_so() {
    let (harness, fetches) = harness(RUN);
    let started = start(&harness, start_args(json!({"magnifier": "1m"})));
    assert_eq!(started["isError"], json!(false), "{started}");
    let job_id = started["structuredContent"]["job_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let done = wait_for_end(&harness, &job_id);
    assert_eq!(done["status"], "done", "{done}");
    assert_eq!(done["warnings"], json!([]), "{done}");
    assert_eq!(done["rows"][0]["magnifier"], json!("1m"), "{done}");
    // The bars and their minutes: two fetches.
    assert_eq!(fetches.load(Ordering::SeqCst), 2);

    // Without the argument the row has no such field at all.
    let started = start(&harness, start_args(json!({})));
    let job_id = started["structuredContent"]["job_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let done = wait_for_end(&harness, &job_id);
    assert!(
        done["rows"][0]
            .as_object()
            .unwrap()
            .get("magnifier")
            .is_none(),
        "{done}"
    );
}

#[test]
fn magnifier_candles_that_fail_to_load_leave_the_rows_computed() {
    let (harness, _) = harness(RUN);
    let calls = Arc::new(AtomicUsize::new(0));
    let canned = canned_fetch(calls);
    harness.shared.set_range_fetch(Arc::new(
        move |source, symbol, timeframe, start, end, max| {
            if timeframe.nominal_ms() == 60_000 {
                return Err(ProviderError::new(source, ErrorKind::RateLimited));
            }
            canned(source, symbol, timeframe, start, end, max)
        },
    ));
    let started = start(&harness, start_args(json!({"magnifier": "1m"})));
    let job_id = started["structuredContent"]["job_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let done = wait_for_end(&harness, &job_id);
    assert_eq!(done["status"], "done", "{done}");
    let warnings = done["warnings"].to_string();
    assert!(
        warnings.contains("BTCUSDT: magnifier 1m candles not loaded"),
        "{done}"
    );
    assert!(done["rows"][0]["metrics"].is_object(), "{done}");
    assert!(done["rows"][0].get("magnifier").is_none(), "{done}");
}

#[test]
fn workers_argument_is_validated() {
    let (harness, _) = harness(RUN);
    for workers in [0, 33] {
        let result = start(&harness, start_args(json!({"workers": workers})));
        assert_eq!(
            error_code(&result),
            "INVALID_ARGUMENT",
            "{workers}: {result}"
        );
        let message = result["structuredContent"]["message"].as_str().unwrap();
        assert!(message.contains("workers"), "{workers}: {message}");
    }
    for workers in [None, Some(1), Some(32)] {
        let mut extra = json!({"param_sets": [{"fast": 5}, {"fast": 3}]});
        if let Some(workers) = workers {
            extra["workers"] = json!(workers);
        }
        let started = start(&harness, start_args(extra));
        assert_eq!(started["isError"], json!(false), "{started}");
        let job_id = started["structuredContent"]["job_id"].as_str().unwrap();
        let done = wait_for_end(&harness, job_id);
        assert_eq!(done["status"], json!("done"), "{done}");
        assert_eq!(done["rows"].as_array().unwrap().len(), 2, "{done}");
    }
}

#[test]
fn a_large_sweep_that_keeps_detail_by_default_hints_at_keep_detail() {
    let (harness, _) = harness(RUN);
    // 8 markets x 25 sets x about 105000 one-minute bars: past 20 million.
    let markets: Vec<Value> = (0..8).map(|n| market(&format!("M{n}USDT"))).collect();
    let sets: Vec<Value> = (0..25).map(|n| json!({"fast": n + 1})).collect();
    let large = |extra: Value| {
        let mut args = start_args(json!({
            "markets": markets,
            "param_sets": sets,
            "timeframe": "1m",
            "to": "2024-03-15T00:00:00Z",
        }));
        for (key, value) in extra.as_object().unwrap() {
            args[key] = value.clone();
        }
        let started = start(&harness, args);
        assert_eq!(started["isError"], json!(false), "{started}");
        let job_id = started["structuredContent"]["job_id"]
            .as_str()
            .unwrap()
            .to_string();
        let answer = get(&harness, json!({"job_id": job_id}));
        call(
            &harness.url(),
            "tok",
            "degenview_cancel_backtest",
            json!({"job_id": job_id}),
        );
        answer["structuredContent"]["warnings"].clone()
    };
    let hinted = large(json!({}));
    let hints: Vec<&str> = hinted
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .filter(|warning| warning.contains("keep_detail=false"))
        .collect();
    assert_eq!(hints.len(), 1, "{hinted}");
    assert!(hints[0].starts_with("large sweep"), "{hinted}");
    // Chosen either way, the client is not told.
    for keep in [true, false] {
        let warnings = large(json!({"keep_detail": keep}));
        assert!(
            !warnings.to_string().contains("keep_detail=false"),
            "{keep}: {warnings}"
        );
    }
    // A small job that keeps its detail is not told either.
    let small = start(&harness, start_args(json!({})));
    let job_id = small["structuredContent"]["job_id"].as_str().unwrap();
    let done = wait_for_end(&harness, job_id);
    assert!(
        !done["warnings"].to_string().contains("keep_detail"),
        "{done}"
    );
}
