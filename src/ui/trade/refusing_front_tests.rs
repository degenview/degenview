//! A broker that refuses orders the ticket lets through, for the order sheet's tests.

use std::io::{Read as _, Write as _};
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use degenview_brokers::coinbase::fake::CoinbaseExchange;
use degenview_brokers::testing::mock::{MockServer, RecordedRequest, Reply};

/// Stands before `exchange` and passes everything on, but refuses every order it is asked to check
/// while `refuses` is set. The exchange itself refuses only sizes that the ticket stops before it
/// is asked.
pub(super) fn refusing_front(exchange: &CoinbaseExchange, refuses: Arc<AtomicBool>) -> MockServer {
    let address = exchange.rest.url().trim_start_matches("http://").to_owned();
    MockServer::start(move |request| {
        if request.path().ends_with("/orders/preview") && refuses.load(Ordering::SeqCst) {
            return Reply::json(
                200,
                r#"{"errs":["PREVIEW_INSUFFICIENT_FUND"],"warning":[]}"#,
            );
        }
        pass_on(&address, request).unwrap_or(Reply::Drop)
    })
}

/// What the mock exchange at `address` answers to `request`; none when it hangs up.
fn pass_on(address: &str, request: &RecordedRequest) -> Option<Reply> {
    let RecordedRequest {
        method,
        target,
        body,
        ..
    } = request;
    let mut stream = TcpStream::connect(address).ok()?;
    let length = body.len();
    let sent = format!("{method} {target} HTTP/1.1\r\nContent-Length: {length}\r\n\r\n{body}");
    stream.write_all(sent.as_bytes()).ok()?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer).ok()?;
    let (head, body) = answer.split_once("\r\n\r\n")?;
    let status = head.split_whitespace().nth(1)?.parse().ok()?;
    Some(Reply::json(status, body))
}
