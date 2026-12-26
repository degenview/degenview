//! `degenview_get_fundamentals` over a real loopback socket, against a company service whose
//! SEC and Alpaca answers are scripted, so nothing here touches the network.

use super::{Harness, call, error_code, rpc, tool_names};
use crate::host::fundamentals::FundamentalsHost;
use crate::model::mcp::{Permission, PermissionSet};
use degenview_fundamentals::testing::{
    FakeAlpaca, FakeContact, FakeTransport, ManualClock, TempDir,
};
use degenview_fundamentals::{Config, Fundamentals, Request, Response, Transport, TransportError};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

const READ: &[Permission] = &[Permission::MarketsRead];
const TOOL: &str = "degenview_get_fundamentals";

const TICKERS: &str = r#"{"fields":["cik","name","ticker","exchange"],"data":[
    [320193,"Apple Inc.","AAPL","Nasdaq"]]}"#;
const ASSET: &str = r#"{"symbol":"AAPL","name":"Apple Inc. Common Stock"}"#;
const DIVIDENDS: &str = r#"{"corporate_actions":{"cash_dividends":[
    {"id":"d1","ex_date":"2024-05-10","rate":0.25,"currency":"USD"},
    {"id":"d2","ex_date":"2024-08-09","rate":0.26,"currency":"USD"}]}}"#;
const FACTS: &str = r#"{"facts":{"us-gaap":{"Revenues":{"units":{"USD":[
    {"start":"2023-01-01","end":"2023-12-31","val":110,"accn":"k2023","form":"10-K","filed":"2024-02-01"},
    {"start":"2024-01-01","end":"2024-12-31","val":121,"accn":"k2024","form":"10-K","filed":"2025-02-01"}]}}}}}"#;
const SUBMISSIONS: &str = r#"{"cik":"0000320193","name":"Apple Inc.","tickers":["AAPL"],"sic":"3571",
    "sicDescription":"Electronic Computers","filings":{"recent":{
    "accessionNumber":["k2024","8k-1","k2023"],
    "filingDate":["2025-02-01","2025-01-30","2024-02-01"],
    "reportDate":["2024-12-31","2025-01-30","2023-12-31"],
    "acceptanceDateTime":["2025-02-01T21:30:00.000Z","2025-01-30T21:30:00.000Z","2024-02-01T21:30:00.000Z"],
    "form":["10-K","8-K","10-K"],
    "primaryDocument":["k.htm","e.htm","k.htm"],
    "primaryDocDescription":["10-K","8-K","10-K"],
    "items":["","2.02,9.01",""]},"files":[]}}"#;

/// A transport that answers after a pause, so a call is still waiting when a test changes grants.
struct Slow(Arc<FakeTransport>);

impl Transport for Slow {
    fn get(&self, request: &Request) -> Result<Response, TransportError> {
        std::thread::sleep(Duration::from_millis(1500));
        self.0.get(request)
    }
}

struct Company {
    host: FundamentalsHost,
    transport: Arc<FakeTransport>,
    _cache: TempDir,
}

/// A service over scripted providers, with Alpaca keys and an SEC contact as given.
fn company(keys: bool, contact: bool, slow: bool) -> Company {
    let cache = TempDir::new();
    let transport = Arc::new(FakeTransport::new());
    // The specific address first: the submissions address is part of a facts one.
    transport.respond("companyfacts", 200, FACTS);
    transport.respond("company_tickers_exchange", 200, TICKERS);
    transport.respond("/v2/assets/AAPL", 200, ASSET);
    transport.respond("corporate-actions", 200, DIVIDENDS);
    transport.respond("CIK0000320193.json", 200, SUBMISSIONS);
    let wire: Arc<dyn Transport> = if slow {
        Arc::new(Slow(transport.clone()))
    } else {
        transport.clone()
    };
    let service = Fundamentals::new(Config {
        cache_dir: cache.path().to_path_buf(),
        transport: wire,
        alpaca: Arc::new(FakeAlpaca::new(keys)),
        sec: Arc::new(FakeContact::new(contact)),
        product: "DegenView/test".into(),
        clock: Arc::new(ManualClock::at(1_800_000_000_000)),
        on_change: Arc::new(|| {}),
    });
    Company {
        host: FundamentalsHost::over(service),
        transport,
        _cache: cache,
    }
}

fn structured(result: &Value) -> &Value {
    assert_eq!(result["isError"], json!(false), "{result}");
    &result["structuredContent"]
}

fn rejected(url: &str, name: &str, arguments: Value) -> bool {
    let reply = rpc(
        url,
        Some("tok"),
        "tools/call",
        json!({"name": name, "arguments": arguments}),
    );
    let json = reply.json();
    json.get("error").is_some() || json["result"]["isError"] == json!(true)
}

#[test]
fn the_tool_is_listed_only_with_the_markets_grant() {
    let harness = Harness::start(&[
        ("markets", "m-tok", READ),
        ("charts", "c-tok", &[Permission::ChartsRead]),
    ]);
    let url = harness.url();
    assert!(tool_names(&url, "m-tok").contains(&TOOL.to_owned()));
    assert!(!tool_names(&url, "c-tok").contains(&TOOL.to_owned()));
    let denied = call(
        &url,
        "c-tok",
        TOOL,
        json!({"source": "alpaca", "symbol": "AAPL"}),
    );
    assert_eq!(error_code(&denied), "PERMISSION_DENIED");
}

#[test]
fn bad_arguments_are_refused_before_anything_is_asked() {
    let harness = Harness::start(&[("c", "tok", READ)]);
    let service = company(true, true, false);
    harness.shared.attach_fundamentals(service.host.clone());
    let url = harness.url();
    let stock = json!({"source": "alpaca", "symbol": "AAPL"});
    let with = |extra: Value| {
        let mut arguments = stock.clone();
        arguments
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        arguments
    };
    for arguments in [
        json!({"source": "alpaca"}),
        json!({"source": "alpaca", "symbol": ""}),
        json!({"source": "alpaca", "symbol": "AA\nPL"}),
        with(json!({"sections": []})),
        with(json!({"sections": ["balance"]})),
        with(json!({ "sections": vec!["overview"; 9] })),
        with(json!({"period": "half_year"})),
        with(json!({"max_periods": 0})),
        with(json!({"max_periods": 21})),
        with(json!({"wait_seconds": 21})),
        with(json!({"extra": 1})),
    ] {
        assert!(rejected(&url, TOOL, arguments.clone()), "{arguments}");
    }
    assert!(service.transport.sent().is_empty());
}

#[test]
fn only_a_stock_has_company_data_and_the_app_must_have_it() {
    let harness = Harness::start(&[("c", "tok", READ)]);
    let url = harness.url();
    // The app has no company data (no cache folder).
    let result = call(
        &url,
        "tok",
        TOOL,
        json!({"source": "alpaca", "symbol": "AAPL"}),
    );
    assert_eq!(error_code(&result), "APP_UNAVAILABLE");
    harness
        .shared
        .attach_fundamentals(company(true, true, false).host);
    let result = call(
        &url,
        "tok",
        TOOL,
        json!({"source": "binance", "symbol": "BTCUSDT"}),
    );
    assert_eq!(error_code(&result), "UNSUPPORTED");
}

#[test]
fn a_company_is_read_from_the_filings_and_the_corporate_actions() {
    let harness = Harness::start(&[("c", "tok", READ)]);
    let service = company(true, true, false);
    harness.shared.attach_fundamentals(service.host.clone());
    let url = harness.url();
    let result = call(
        &url,
        "tok",
        TOOL,
        json!({
            "source": "alpaca",
            "symbol": "aapl",
            "sections": ["overview", "income", "earnings", "dividends", "filings"],
            "wait_seconds": 20,
        }),
    );
    let found = structured(&result);
    assert_eq!(found["source"], "alpaca");
    assert_eq!(found["symbol"], "AAPL");
    assert_eq!(found["company"]["name"], "Apple Inc.");
    assert_eq!(found["company"]["cik"], "0000320193");
    assert_eq!(found["currency"], "USD");
    assert_eq!(found["pending"], 0, "{found}");

    let figures = found["overview"]["data"]["figures"].as_array().unwrap();
    let revenue = figures.iter().find(|f| f["metric"] == "revenue").unwrap();
    assert_eq!(revenue["value"], 121.0);
    assert_eq!(revenue["period_end"], "2024-12-31");
    assert_eq!(revenue["unit"], "money");

    let income = &found["income"]["data"];
    assert_eq!(income["columns"][1]["fiscal_year"], 2024);
    assert_eq!(income["rows"][0]["metric"], "revenue");
    assert_eq!(income["rows"][0]["values"], json!([110.0, 121.0]));
    assert_eq!(income["rows"][0]["growth"], json!([null, 0.1]));

    let releases = &found["earnings"]["data"]["releases"];
    assert_eq!(releases[0]["period_end"], "2024-12-31");
    assert_eq!(releases[0]["announced"], true);
    assert_eq!(releases[0]["revenue"], 121.0);

    let dividends = &found["dividends"]["data"]["dividends"];
    assert_eq!(dividends[0]["ex_date"], "2024-08-09");
    assert_eq!(dividends[0]["amount"], 0.26);
    assert_eq!(dividends[1]["ex_date"], "2024-05-10");

    assert_eq!(found["filings"]["data"]["filings"][0]["form"], "10-K");
    assert!(found.get("ratios").is_none());

    // The next look is answered from the cache, not the providers.
    let sent = service.transport.sent().len();
    let again = call(
        &url,
        "tok",
        TOOL,
        json!({"source": "alpaca", "symbol": "AAPL", "sections": ["filings"]}),
    );
    assert_eq!(structured(&again)["filings"]["status"], "ready");
    assert_eq!(service.transport.sent().len(), sent);
}

#[test]
fn missing_keys_or_contact_are_reported_per_section_with_what_to_do() {
    let harness = Harness::start(&[("c", "tok", READ)]);
    harness
        .shared
        .attach_fundamentals(company(false, false, false).host);
    let url = harness.url();
    let result = call(
        &url,
        "tok",
        TOOL,
        json!({
            "source": "alpaca",
            "symbol": "AAPL",
            "sections": ["dividends", "filings"],
            "wait_seconds": 10,
        }),
    );
    let found = structured(&result);
    assert_eq!(found["dividends"]["status"], "unavailable");
    assert_eq!(found["dividends"]["reason"], "alpaca_keys_missing");
    assert!(
        found["dividends"]["note"]
            .as_str()
            .unwrap()
            .contains("Settings > Market Data > Alpaca")
    );
    assert_eq!(found["filings"]["status"], "unavailable");
    assert_eq!(found["filings"]["reason"], "sec_contact_missing");
    assert!(
        found["filings"]["note"]
            .as_str()
            .unwrap()
            .contains("SEC EDGAR")
    );
    assert!(found.get("company").is_none());
}

#[test]
fn data_still_loading_when_the_wait_ends_is_reported_not_failed() {
    let harness = Harness::start(&[("c", "tok", READ)]);
    harness
        .shared
        .attach_fundamentals(company(true, true, true).host);
    let url = harness.url();
    let result = call(
        &url,
        "tok",
        TOOL,
        json!({"source": "alpaca", "symbol": "AAPL", "sections": ["dividends"], "wait_seconds": 0}),
    );
    let found = structured(&result);
    assert_eq!(found["dividends"]["status"], "loading");
    assert_eq!(found["pending"], 1);
    assert!(found["dividends"].get("data").is_none());
}

#[test]
fn a_read_is_refused_if_its_grant_is_revoked_during_the_wait() {
    let harness = Harness::start(&[("c", "tok", READ)]);
    harness
        .shared
        .attach_fundamentals(company(true, true, true).host);
    let url = harness.url();
    // The provider takes 1.5 s to answer, so the read is still waiting when the grant goes.
    let reader = {
        let url = url.clone();
        std::thread::spawn(move || {
            call(
                &url,
                "tok",
                TOOL,
                json!({"source": "alpaca", "symbol": "AAPL", "sections": ["dividends"], "wait_seconds": 10}),
            )
        })
    };
    std::thread::sleep(Duration::from_millis(400));
    harness.shared.replace(
        harness.shared.clients(),
        PermissionSet::of(
            Permission::ALL
                .iter()
                .copied()
                .filter(|permission| *permission != Permission::MarketsRead),
        ),
    );
    let result = reader.join().unwrap();
    assert_eq!(error_code(&result), "PERMISSION_DENIED");
}

/// The HTTP layer answers 408 to a request still open after `REQUEST_DEADLINE`: the longest wait
/// a caller may ask for ends well before, so the tool still has time to answer `loading`.
#[test]
fn the_longest_wait_ends_before_the_transport_deadline() {
    use crate::mcp::fundamentals::tools::MAX_WAIT_SECS;
    use crate::mcp::transport::REQUEST_DEADLINE;
    assert!(
        Duration::from_secs(u64::from(MAX_WAIT_SECS)) + Duration::from_secs(5) <= REQUEST_DEADLINE
    );
}

/// A call that asks and leaves keeps its permit while the providers work, so asking with
/// `wait_seconds` 0 cannot queue more than the permits allow on the shared workers.
#[test]
fn a_call_that_leaves_keeps_its_permit_while_its_data_is_loading() {
    let harness = Harness::start(&[("c", "tok", READ)]);
    harness
        .shared
        .attach_fundamentals(company(true, true, true).host);
    let url = harness.url();
    let ask = || {
        call(
            &url,
            "tok",
            TOOL,
            json!({"source": "alpaca", "symbol": "AAPL", "sections": ["income"], "wait_seconds": 0}),
        )
    };
    let mut refused = None;
    for attempt in 0..16 {
        let result = ask();
        if result["isError"] == json!(true) {
            refused = Some((attempt, error_code(&result)));
            break;
        }
    }
    let (attempt, code) = refused.expect("the permits run out");
    assert_eq!(code, "RESOURCE_LIMIT");
    assert!(attempt <= 4, "refused only at call {attempt}");
}

/// Yahoo writes a share class after a hyphen; the company data is the exchanges' and SEC's, so
/// the providers are asked for `BRK.B`, never `BRK-B`.
#[test]
fn a_yahoo_share_class_is_asked_of_the_providers_as_the_exchanges_spell_it() {
    let harness = Harness::start(&[("c", "tok", READ)]);
    let service = company(true, true, false);
    harness.shared.attach_fundamentals(service.host.clone());
    let url = harness.url();
    let result = call(
        &url,
        "tok",
        TOOL,
        json!({"source": "yahoo", "symbol": "BRK-B", "sections": ["dividends"], "wait_seconds": 5}),
    );
    assert_eq!(result["isError"], json!(false), "{result}");
    let sent = service.transport.sent();
    assert!(!sent.is_empty());
    assert!(
        sent.iter().all(|request| !request.url.contains("BRK-B")),
        "{:?}",
        sent.iter().map(|request| &request.url).collect::<Vec<_>>()
    );
    assert!(sent.iter().any(|request| request.url.contains("BRK.B")));
}
