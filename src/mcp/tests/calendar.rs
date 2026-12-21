//! `degenview_get_economic_events` over a real loopback socket, against canned releases.

use super::{Harness, call, error_code, rpc};
use crate::model::mcp::Permission;
use degenview_calendar::{EconomicEvent, Error, Importance, Unit};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const TOOL: &str = "degenview_get_economic_events";
const MARKETS: &[Permission] = &[Permission::MarketsRead];
const DAY_MS: i64 = 86_400_000;

fn structured(result: &Value) -> &Value {
    assert_ne!(result["isError"], json!(true), "{result}");
    &result["structuredContent"]
}

fn rejected(url: &str, token: &str, arguments: Value) -> bool {
    let reply = rpc(
        url,
        Some(token),
        "tools/call",
        json!({"name": TOOL, "arguments": arguments}),
    );
    let json = reply.json();
    json.get("error").is_some() || json["result"]["isError"] == json!(true)
}

/// A high-rated release of `country` at noon of `day`.
fn release(day: i64, country: &str) -> EconomicEvent {
    EconomicEvent {
        at_ms: day * DAY_MS + DAY_MS / 2,
        country: country.into(),
        name: "Rate Decision".into(),
        actual: None,
        forecast: Some(4.25),
        prior: Some(4.5),
        unit: Unit {
            percent: true,
            scale: None,
        },
        digits: 2,
        exact_time: true,
        importance: Importance::High,
        sector: None,
    }
}

type Requests = Arc<Mutex<Vec<(i64, bool)>>>;

/// A harness whose calendar holds a US and a euro release on the first day asked for, and the
/// `(days, high_only)` of each request made.
fn harness() -> (Harness, Requests) {
    let harness = Harness::start(&[
        ("c", "tok", MARKETS),
        ("n", "n-tok", &[Permission::ChartsRead]),
    ]);
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&asked);
    harness
        .shared
        .set_calendar_fetch(Arc::new(move |first, last, high_only, _| {
            log.lock().unwrap().push((last - first + 1, high_only));
            Ok(vec![release(first, "us"), release(first, "eu")])
        }));
    (harness, asked)
}

#[test]
fn a_week_of_every_economy_is_listed_unless_narrowed() {
    let (harness, asked) = harness();
    let url = harness.url();
    let result = call(&url, "tok", TOOL, json!({}));
    let out = structured(&result);
    assert_eq!(out["matched"], 2);
    assert_eq!(out["events"][0]["forecast"], "4.25%");
    assert_eq!(out["events"][0]["actual"], Value::Null);
    assert_eq!(out["countries"], Value::Null);

    let result = call(
        &url,
        "tok",
        TOOL,
        json!({"countries": ["EU"], "min_importance": "low"}),
    );
    let out = structured(&result);
    assert_eq!(out["matched"], 1);
    assert_eq!(out["events"][0]["country"], "eu");
    assert_eq!(*asked.lock().unwrap(), [(7, true), (7, false)]);
}

#[test]
fn a_market_narrows_to_the_economies_it_follows() {
    let (harness, asked) = harness();
    let url = harness.url();
    let result = call(
        &url,
        "tok",
        TOOL,
        json!({"source": "binance", "symbol": "BTCUSDT"}),
    );
    let out = structured(&result);
    assert_eq!(out["countries"], json!(["us"]));
    assert_eq!(out["matched"], 1);

    // A coin priced in a coin follows none, and nothing is asked for.
    let result = call(
        &url,
        "tok",
        TOOL,
        json!({"source": "binance", "symbol": "ETHBTC"}),
    );
    let out = structured(&result);
    assert_eq!(out["events"], json!([]));
    assert_eq!(asked.lock().unwrap().len(), 1);

    let own = call(
        &url,
        "tok",
        TOOL,
        json!({"source": "custom", "symbol": "ANY"}),
    );
    // The user's own series need their permission wherever they are named.
    assert_eq!(error_code(&own), "PERMISSION_DENIED");
}

#[test]
fn an_end_already_past_lists_the_week_ending_on_it() {
    let (harness, asked) = harness();
    let today = crate::clock::now_ms().div_euclid(DAY_MS);
    let to = crate::mcp::calendar::date(today - 10);
    let result = call(&harness.url(), "tok", TOOL, json!({"to": to}));
    let out = structured(&result);
    assert_eq!(out["from"], crate::mcp::calendar::date(today - 16));
    assert_eq!(out["to"], to);
    assert_eq!(*asked.lock().unwrap(), [(7, true)]);
}

#[test]
fn a_tiingo_chart_names_its_market_back() {
    let (harness, _) = harness();
    let result = call(
        &harness.url(),
        "tok",
        TOOL,
        json!({"source": "tiingo", "symbol": "EURUSD"}),
    );
    assert_eq!(structured(&result)["countries"], json!(["eu", "us"]));
}

#[test]
fn a_range_reaching_past_what_is_held_is_answered_as_partial() {
    let (harness, _) = harness();
    let url = harness.url();
    let today = crate::clock::now_ms().div_euclid(DAY_MS);
    let ask = |from, to| json!({"from": crate::mcp::calendar::date(from), "to": crate::mcp::calendar::date(to)});
    let result = call(&url, "tok", TOOL, ask(today - 100, today - 80));
    assert_eq!(structured(&result)["partial"], true);
    assert_eq!(
        structured(&call(&url, "tok", TOOL, json!({})))["partial"],
        false
    );
    assert!(rejected(&url, "tok", ask(today - 120, today - 91)));
}

#[test]
fn bad_and_ungranted_requests_never_reach_the_provider() {
    let harness = Harness::start(&[
        ("c", "tok", MARKETS),
        ("n", "n-tok", &[Permission::ChartsRead]),
    ]);
    let url = harness.url();
    harness.shared.set_calendar_fetch(Arc::new(|_, _, _, _| {
        panic!("a refused request must not fetch")
    }));
    for arguments in [
        json!({"from": "2026-02-30"}),
        json!({"from": "tomorrow"}),
        json!({"from": "1999-01-01"}),
        json!({"countries": ["usa"]}),
        json!({"countries": []}),
        json!({"source": "binance"}),
        json!({"countries": ["us"], "source": "binance", "symbol": "BTCUSDT"}),
        json!({"max_events": 0}),
        json!({"min_importance": "huge"}),
    ] {
        assert!(rejected(&url, "tok", arguments.clone()), "{arguments}");
    }
    let denied = call(&url, "n-tok", TOOL, json!({}));
    assert_eq!(error_code(&denied), "PERMISSION_DENIED");
}

#[test]
fn a_provider_failure_is_reported() {
    let (harness, _) = harness();
    harness.shared.set_calendar_fetch(Arc::new(|_, _, _, _| {
        Err(Error::Fetch("biquote is down".into()))
    }));
    let failed = call(&harness.url(), "tok", TOOL, json!({}));
    assert_eq!(error_code(&failed), "APP_UNAVAILABLE");
}
