//! The Flex Web Service, against scripted answers: the two requests, the waiting, and every refusal
//! IBKR is known to send. Nothing here touches the network.

use super::client;
use super::{FlexError, Transport};
use degenview_broker_core::ibkr::flex;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Answers what it is scripted with, in order, and remembers what it was asked for.
struct Scripted {
    answers: Mutex<Vec<Result<String, FlexError>>>,
    urls: Mutex<Vec<String>>,
}

impl Scripted {
    fn new(answers: Vec<Result<String, FlexError>>) -> Self {
        Self {
            answers: Mutex::new(answers),
            urls: Mutex::new(Vec::new()),
        }
    }

    fn urls(&self) -> Vec<String> {
        self.urls.lock().unwrap().clone()
    }
}

impl Transport for Scripted {
    fn get(&self, url: &str) -> Result<String, FlexError> {
        self.urls.lock().unwrap().push(url.to_owned());
        let mut answers = self.answers.lock().unwrap();
        assert!(
            !answers.is_empty(),
            "the client asked for more than was scripted: {url}"
        );
        answers.remove(0)
    }
}

/// An envelope as IBKR writes one.
fn envelope(status: &str, fields: &[(&str, &str)]) -> String {
    let mut body =
        format!("<?xml version=\"1.0\"?><FlexStatementResponse><Status>{status}</Status>");
    for (name, value) in fields {
        body.push_str(&format!("<{name}>{value}</{name}>"));
    }
    body.push_str("</FlexStatementResponse>");
    body
}

/// IBKR's answer while it builds the statement.
fn building() -> String {
    envelope(
        "Fail",
        &[
            ("ErrorCode", "1019"),
            ("ErrorMessage", "Statement generation in progress."),
        ],
    )
}

/// The code a first request answers.
fn reference() -> String {
    envelope("Success", &[("ReferenceCode", "1234567890")])
}

/// One position, in the CSV a query whose format is CSV answers with.
const CSV: &str = "Open Positions,Header,AccountID,Symbol,AssetCategory,Currency,Position,CostBasisPrice,MarkPrice,ListingExchange,Description,Conid\n\
Open Positions,Data,U1234567,AAPL,STK,USD,10,150.5,190.25,NASDAQ,APPLE INC,265598\n";

/// The pauses a fetch takes, recorded instead of slept.
fn sleeps() -> (Arc<Mutex<Vec<Duration>>>, impl FnMut(Duration)) {
    let waits = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&waits);
    let sleep = move |wait: Duration| recorded.lock().unwrap().push(wait);
    (waits, sleep)
}

#[test]
fn a_ready_statement_is_collected_parsed_and_paced() {
    let transport = Scripted::new(vec![Ok(reference()), Ok(CSV.to_owned())]);
    let (waits, sleep) = sleeps();
    let csv = client::statement("TOKEN123", "98765", &transport, sleep).unwrap();
    assert_eq!(csv, CSV, "the statement itself, not an envelope");
    let parsed = flex::parse(&csv);
    assert_eq!(parsed.positions.len(), 1);
    assert_eq!(parsed.positions[0].symbol, "AAPL");
    assert_eq!(parsed.positions[0].cost_basis_price, 150.5);
    let urls = transport.urls();
    assert_eq!(urls.len(), 2);
    assert!(
        urls[0].contains("SendRequest?t=TOKEN123&q=98765&v=3"),
        "{}",
        urls[0]
    );
    assert!(
        urls[1].contains("GetStatement?t=TOKEN123&q=1234567890&v=3"),
        "{}",
        urls[1]
    );
    assert!(waits.lock().unwrap().contains(&Duration::from_secs(1)));
}

#[test]
fn a_statement_ibkr_is_still_building_is_asked_for_again() {
    let transport = Scripted::new(vec![Ok(reference()), Ok(building()), Ok(CSV.to_owned())]);
    let (waits, sleep) = sleeps();
    let csv = client::statement("TOKEN123", "98765", &transport, sleep).unwrap();
    assert_eq!(csv, CSV);
    assert_eq!(transport.urls().len(), 3);
    // Between two requests is IBKR's second; the wait on a building statement is longer.
    let waits = waits.lock().unwrap().clone();
    assert_eq!(waits.first(), Some(&Duration::from_secs(1)));
    assert!(waits.iter().any(|wait| *wait > Duration::from_secs(1)));
}

#[test]
fn a_refusal_comes_back_with_ibkrs_code_and_words() {
    let refusal = envelope(
        "Fail",
        &[
            ("ErrorCode", "1015"),
            ("ErrorMessage", "Token is invalid."),
            ("Url", "https://example.invalid"),
        ],
    );
    let transport = Scripted::new(vec![Ok(refusal)]);
    let (_, sleep) = sleeps();
    let error = client::statement("TOKEN123", "98765", &transport, sleep).unwrap_err();
    assert_eq!(
        error,
        FlexError::Refused {
            code: Some("1015".to_owned()),
            message: "Token is invalid.".to_owned(),
        }
    );
}

#[test]
fn a_statement_the_query_asks_for_as_xml_is_reported_as_such() {
    let xml = "<?xml version=\"1.0\"?><FlexQueryResponse queryName=\"positions\" type=\"AF\">\
<FlexStatements count=\"1\"></FlexStatements></FlexQueryResponse>";
    let transport = Scripted::new(vec![Ok(reference()), Ok(xml.to_owned())]);
    let (_, sleep) = sleeps();
    let error = client::statement("TOKEN123", "98765", &transport, sleep).unwrap_err();
    assert_eq!(error, FlexError::XmlStatement);
}

#[test]
fn a_network_failure_is_a_network_error() {
    let transport = Scripted::new(vec![Err(FlexError::Network("no route".to_owned()))]);
    let (_, sleep) = sleeps();
    let error = client::statement("TOKEN123", "98765", &transport, sleep).unwrap_err();
    assert_eq!(error, FlexError::Network("no route".to_owned()));
}

#[test]
fn a_statement_ibkr_never_finishes_building_stops_at_the_deadline() {
    let mut answers = vec![Ok(reference())];
    answers.extend((0..40).map(|_| Ok(building())));
    let transport = Scripted::new(answers);
    let (waits, sleep) = sleeps();
    let error = client::statement("TOKEN123", "98765", &transport, sleep).unwrap_err();
    assert_eq!(error, FlexError::StillBuilding);
    let waited: Duration = waits.lock().unwrap().iter().sum();
    assert!(
        waited <= Duration::from_secs(90) + Duration::from_secs(10),
        "waited {waited:?}"
    );
}

#[test]
fn a_token_that_is_not_letters_and_digits_still_makes_a_url() {
    let transport = Scripted::new(vec![Err(FlexError::Network("stopped".to_owned()))]);
    let (_, sleep) = sleeps();
    let _ = client::statement("a b&c", "9 8", &transport, sleep);
    let urls = transport.urls();
    assert!(urls[0].contains("?t=a%20b%26c&q=9%208&v=3"), "{}", urls[0]);
}
