use super::login_of;
use super::transport::NetTransport;
use degenview_fundamentals::{AlpacaAuth, Request, Transport, TransportError};
use degenview_market::ports::credentials::AlpacaAuth as SavedAuth;
use std::io::{Read, Write};
use std::net::TcpListener;

/// Answers one request with `head` and `body`, and returns what was asked.
fn serve(head: &'static str, body: &'static str) -> (String, std::thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}/", listener.local_addr().expect("address"));
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut asked = [0; 4096];
        let read = stream.read(&mut asked).expect("read");
        let answer = format!(
            "HTTP/1.1 {head}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(answer.as_bytes()).expect("write");
        String::from_utf8_lossy(&asked[..read]).into_owned()
    });
    (url, server)
}

fn request(url: String, max_body_bytes: u64) -> Request {
    Request {
        url,
        headers: vec![("APCA-API-KEY-ID", "key".into())],
        max_body_bytes,
    }
}

#[test]
fn a_refusal_comes_back_as_an_answer_with_its_retry_after() {
    let (url, server) = serve("429 Too Many Requests\r\nRetry-After: 9\r\n", "slow down");
    let response = NetTransport.get(&request(url, 100)).expect("response");
    assert_eq!(response.status, 429);
    assert_eq!(response.retry_after.as_deref(), Some("9"));
    assert_eq!(response.body, b"slow down");
    let asked = server.join().expect("server").to_ascii_lowercase();
    assert!(asked.contains("apca-api-key-id: key"), "{asked}");
}

#[test]
fn a_body_over_the_limit_is_refused() {
    let (url, server) = serve("200 OK\r\n", "0123456789");
    let result = NetTransport.get(&request(url, 4));
    assert!(
        matches!(result, Err(TransportError::BodyTooLarge(4))),
        "{result:?}"
    );
    server.join().expect("server");
}

#[test]
fn only_an_email_address_counts_as_a_contact_in_the_environment() {
    assert!(super::contact_valid(Some("name@example.com")));
    assert!(super::contact_valid(Some("  name@example.com ")));
    assert!(!super::contact_valid(Some("not an address")));
    assert!(!super::contact_valid(Some("")));
    assert!(!super::contact_valid(None));
}

/// Dividends and splits use the sign-in's token as the market crate holds it, whole header value
/// and all: `Bearer` is the fundamentals crate's to add, once.
#[test]
fn a_sign_in_is_handed_over_as_the_bare_token() {
    assert!(matches!(
        login_of(SavedAuth::token("  tok-1 ")),
        AlpacaAuth::Token(token) if token == "tok-1"
    ));
}

#[test]
fn saved_keys_are_handed_over_as_keys() {
    assert!(matches!(
        login_of(SavedAuth::keys(" id ", " secret ")),
        AlpacaAuth::Keys(keys) if keys.key_id == "id" && keys.secret == "secret"
    ));
}
