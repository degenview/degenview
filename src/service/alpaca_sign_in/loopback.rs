//! The page the auth service sends the browser back to: `http://127.0.0.1:<port>/callback`.
//!
//! Only this machine can reach it, and the auth service only ever redirects to `127.0.0.1`, so
//! the grant never leaves the user's computer. One attempt owns one listener; it answers the
//! callback of its own `state` and nothing else.

use crate::i18n::tr;
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// How long a browser has to send its request once it has connected.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
/// A callback is a line and a few headers.
const MAX_REQUEST_BYTES: usize = 8 * 1024;
/// How often a wait looks at the clock and at whether it was cancelled.
const TICK: Duration = Duration::from_millis(100);

pub(super) struct Listener(TcpListener);

/// What the browser brought back.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum Answer {
    /// The auth service's sealed grant, to swap for the token.
    Grant(String),
    /// The user said no at Alpaca.
    Denied,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum Waited {
    Answer(Answer),
    Cancelled,
    TimedOut,
}

impl Listener {
    /// On a port the system picks, on the loopback address alone.
    pub fn bind() -> std::io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        Ok(Self(listener))
    }

    pub fn port(&self) -> std::io::Result<u16> {
        Ok(self.0.local_addr()?.port())
    }

    /// Waits for the callback that carries `state`, until `deadline` or until `cancel` is set. A
    /// request for anything else (a favicon, a stray probe, another attempt's state) is answered
    /// and ignored.
    pub fn wait(&self, state: &str, cancel: &AtomicBool, deadline: Instant) -> Waited {
        loop {
            if cancel.load(Ordering::Acquire) {
                return Waited::Cancelled;
            }
            if Instant::now() >= deadline {
                return Waited::TimedOut;
            }
            match self.0.accept() {
                Ok((stream, _)) => {
                    if let Some(answer) = serve(stream, state) {
                        return Waited::Answer(answer);
                    }
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => std::thread::sleep(TICK),
                // A connection that failed to arrive is not the user's answer.
                Err(_) => std::thread::sleep(TICK),
            }
        }
    }
}

/// Answers one connection. `Some` only for the callback of `state`.
fn serve(mut stream: TcpStream, state: &str) -> Option<Answer> {
    // Accepted sockets may inherit the listener's non-blocking mode.
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(REQUEST_TIMEOUT)).ok()?;
    stream.set_write_timeout(Some(REQUEST_TIMEOUT)).ok()?;
    let mut request = Vec::new();
    let mut chunk = [0u8; 1024];
    while request.len() < MAX_REQUEST_BYTES && !request.windows(4).any(|end| end == b"\r\n\r\n") {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(read) => request.extend_from_slice(&chunk[..read]),
        }
    }
    let head = String::from_utf8_lossy(&request);
    let answer = parse(head.lines().next().unwrap_or_default(), state);
    let _ = stream.write_all(&respond(answer.as_ref()));
    answer
}

/// The answer in a request line (`GET /callback?grant=…&state=… HTTP/1.1`), if it is the callback of
/// `state`. Values are the base64url alphabet; anything else is not ours.
fn parse(line: &str, state: &str) -> Option<Answer> {
    let target = line.strip_prefix("GET ")?.split(' ').next()?;
    let query = target.strip_prefix("/callback?")?;
    let (mut grant, mut error, mut sent_state) = (None, None, None);
    for pair in query.split('&') {
        let (name, value) = pair.split_once('=')?;
        if value.is_empty() || !value.bytes().all(is_base64url) {
            return None;
        }
        match name {
            "grant" => grant = Some(value),
            "error" => error = Some(value),
            "state" => sent_state = Some(value),
            _ => {}
        }
    }
    if sent_state != Some(state) {
        return None;
    }
    match (grant, error) {
        (Some(grant), None) => Some(Answer::Grant(grant.to_owned())),
        (None, Some("access_denied")) => Some(Answer::Denied),
        _ => None,
    }
}

fn is_base64url(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'
}

/// The browser's page: what to do next, in the app's language.
fn respond(answer: Option<&Answer>) -> Vec<u8> {
    let (status, message) = match answer {
        Some(Answer::Grant(_)) => (
            "200 OK",
            tr!("Return to DegenView to finish signing in. You can close this tab."),
        ),
        Some(Answer::Denied) => (
            "200 OK",
            tr!("Signing in with Alpaca was cancelled. You can close this tab."),
        ),
        None => ("404 Not Found", tr!("Nothing here.")),
    };
    let body = format!(
        "<!doctype html><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\">\
         <title>DegenView</title><body style=\"font:16px system-ui;margin:3rem\"><p>{}</p>",
        message
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    );
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATE: &str = "abcDEF_-0123456789xyz";

    #[test]
    fn the_callback_of_this_attempt_is_a_grant_or_a_refusal() {
        let line = format!("GET /callback?grant=g-R_1&state={STATE} HTTP/1.1");
        assert_eq!(parse(&line, STATE), Some(Answer::Grant("g-R_1".to_owned())));
        let line = format!("GET /callback?error=access_denied&state={STATE} HTTP/1.1");
        assert_eq!(parse(&line, STATE), Some(Answer::Denied));
    }

    #[test]
    fn anything_else_is_not_the_answer() {
        let grant = |text: &str| format!("GET {text} HTTP/1.1");
        for line in [
            grant("/callback?grant=g&state=other-state-value"),
            grant("/callback?grant=g"),
            grant(&format!("/callback?state={STATE}")),
            grant(&format!("/callback?grant=&state={STATE}")),
            grant(&format!("/callback?grant=a.b&state={STATE}")),
            grant(&format!("/callback?grant=a%20b&state={STATE}")),
            grant(&format!("/callback?error=server_error&state={STATE}")),
            grant(&format!(
                "/callback?grant=g&error=access_denied&state={STATE}"
            )),
            grant(&format!("/favicon.ico?state={STATE}")),
            grant(&format!("/other?grant=g&state={STATE}")),
            format!("POST /callback?grant=g&state={STATE} HTTP/1.1"),
            String::new(),
        ] {
            assert_eq!(parse(&line, STATE), None, "{line}");
        }
    }

    fn get(port: u16, target: &str) -> String {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        write!(stream, "GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer
    }

    fn within(seconds: u64) -> Instant {
        Instant::now() + Duration::from_secs(seconds)
    }

    #[test]
    fn a_wait_ends_with_the_callback_after_ignoring_other_requests() {
        let listener = Listener::bind().unwrap();
        let port = listener.port().unwrap();
        let browser = std::thread::spawn(move || {
            let stray = get(port, "/favicon.ico");
            let wrong = get(port, "/callback?grant=intruder&state=somebody-elses-state");
            let right = get(port, &format!("/callback?grant=the-grant&state={STATE}"));
            (stray, wrong, right)
        });
        let waited = listener.wait(STATE, &AtomicBool::new(false), within(10));
        assert_eq!(
            waited,
            Waited::Answer(Answer::Grant("the-grant".to_owned()))
        );
        let (stray, wrong, right) = browser.join().unwrap();
        assert!(stray.starts_with("HTTP/1.1 404"), "{stray}");
        assert!(wrong.starts_with("HTTP/1.1 404"), "{wrong}");
        assert!(right.starts_with("HTTP/1.1 200"), "{right}");
        assert!(right.contains("Cache-Control: no-store"));
        assert!(
            !right.contains("the-grant"),
            "the page does not repeat the grant"
        );
    }

    #[test]
    fn a_wait_stops_when_cancelled_or_late() {
        let listener = Listener::bind().unwrap();
        assert_eq!(
            listener.wait(STATE, &AtomicBool::new(true), within(10)),
            Waited::Cancelled
        );
        assert_eq!(
            listener.wait(STATE, &AtomicBool::new(false), Instant::now()),
            Waited::TimedOut
        );
    }

    #[test]
    fn the_listener_is_on_the_loopback_address_alone() {
        let listener = Listener::bind().unwrap();
        assert!(listener.0.local_addr().unwrap().ip().is_loopback());
        assert!(listener.port().unwrap() >= 1024);
    }
}
