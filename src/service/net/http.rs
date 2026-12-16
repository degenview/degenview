//! Shared transport for idempotent market-data requests (GETs, and queries a host takes as POSTs). Provider parsing and rate limits
//! remain at their call sites; this only bounds network work and classifies failures.

use super::agent::FollowingAgent;
use super::trust;
use crate::i18n::tr;
use std::cell::Cell;
use std::sync::LazyLock;
use std::time::Duration;
use ureq::http::Response;

const TIMEOUT: Duration = Duration::from_secs(12);
/// The most a body may hold unless the caller asks for more.
pub(in crate::service) const MAX_BODY_BYTES: u64 = 8 * 1024 * 1024;

static AGENT: LazyLock<FollowingAgent> = LazyLock::new(|| {
    FollowingAgent::new(|config| {
        config
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
    })
});

/// The agent for the Moscow Exchange's ISS host, which trusts the one root that certifies it
/// (`trust`) and no other: no other host is asked with it.
static RUSSIAN_ROOTED_AGENT: LazyLock<FollowingAgent> = LazyLock::new(|| {
    FollowingAgent::new(|config| {
        trust::trusting_only_the_russian_root(
            config
                .timeout_global(Some(TIMEOUT))
                .http_status_as_error(false),
        )
    })
});

/// The shared agent that asks `url`: the usual one, whose roots are the system's, or for the one
/// host certified by the Russian root, the agent that trusts it.
fn agent_for(url: &str) -> &'static FollowingAgent {
    if trust::is_russian_rooted(url) {
        &RUSSIAN_ROOTED_AGENT
    } else {
        &AGENT
    }
}

/// Something that sends a GET: the shared agent, which follows redirects hop by hop under the
/// proxy setting (`FollowingAgent::get_following`), or a plain agent.
trait Get {
    fn get_url(
        &self,
        url: &str,
        headers: &[(&str, &str)],
    ) -> Result<Response<ureq::Body>, ureq::Error>;
}

impl Get for FollowingAgent {
    fn get_url(
        &self,
        url: &str,
        headers: &[(&str, &str)],
    ) -> Result<Response<ureq::Body>, ureq::Error> {
        self.get_following(url, headers)
    }
}

impl Get for ureq::Agent {
    fn get_url(
        &self,
        url: &str,
        headers: &[(&str, &str)],
    ) -> Result<Response<ureq::Body>, ureq::Error> {
        let mut request = self.get(url);
        for &(name, value) in headers {
            request = request.header(name, value);
        }
        request.call()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Retry {
    /// The caller owns backoff, or another request would exceed a provider's limit.
    Never,
    /// One extra attempt for transport failures and 408/425/429/5xx responses.
    Transient,
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum Error {
    #[error("HTTP {0}")]
    Status(u16),
    #[error("{}", body_too_large(.0))]
    BodyTooLarge(u64),
    #[error("{0}")]
    Network(String),
}

fn body_too_large(limit: &u64) -> String {
    tr!("response exceeds {limit} bytes", limit = limit)
}

impl Error {
    /// A failure that asking again may not repeat: the transport failed, or the server said it
    /// was busy or broken (408, 425, 429, 5xx). A refusal of this request (4xx) or a body too big
    /// is not.
    pub fn is_transient(&self) -> bool {
        matches!(
            self,
            Self::Status(408 | 425 | 429 | 500..=599) | Self::Network(_)
        )
    }
}

pub fn get_text(url: &str, headers: &[(&str, &str)], retry: Retry) -> Result<String, Error> {
    get_text_with_limit(url, headers, retry, MAX_BODY_BYTES)
}

pub fn head_status(url: &str) -> Result<u16, Error> {
    agent_for(url)
        .head_following(url)
        .map(|response| response.status().as_u16())
        .map_err(|error| Error::Network(error.to_string()))
}

/// For known large endpoints, such as Kalshi's unpaginated series catalog.
pub fn get_text_with_limit(
    url: &str,
    headers: &[(&str, &str)],
    retry: Retry,
    max_body_bytes: u64,
) -> Result<String, Error> {
    get_with(
        agent_for(url),
        url,
        headers,
        retry,
        max_body_bytes,
        std::thread::sleep,
    )
}

/// An answer of any status: what [`get_raw`] gives back.
pub struct Raw {
    pub status: u16,
    pub body: String,
    /// Every `Set-Cookie` of the final answer (redirects are followed, only the last one counts).
    pub set_cookies: Vec<String>,
}

/// One GET whose answer is returned whatever its status, with its cookies. No retry: the caller
/// reads the status. A body that cannot be read in full is an `Err` for a 2xx answer only; an
/// error page that breaks off is an empty body, its status and cookies still being the answer.
pub fn get_raw(url: &str, headers: &[(&str, &str)], max_body_bytes: u64) -> Result<Raw, Error> {
    raw_with(agent_for(url), url, headers, max_body_bytes)
}

fn raw_with(
    agent: &impl Get,
    url: &str,
    headers: &[(&str, &str)],
    max_body_bytes: u64,
) -> Result<Raw, Error> {
    raw_answer(agent.get_url(url, headers), max_body_bytes)
}

/// One POST of the JSON document `body`, its answer returned whatever its status, as [`get_raw`].
/// For a read-only query a host takes as a POST. A redirect is the answer: it is not followed.
pub fn post_json_raw(
    url: &str,
    headers: &[(&str, &str)],
    body: &str,
    max_body_bytes: u64,
) -> Result<Raw, Error> {
    post_json_with(
        &agent_for(url).get_for(url),
        url,
        headers,
        body,
        max_body_bytes,
    )
}

fn post_json_with(
    agent: &ureq::Agent,
    url: &str,
    headers: &[(&str, &str)],
    body: &str,
    max_body_bytes: u64,
) -> Result<Raw, Error> {
    let mut request = agent.post(url).header("Content-Type", "application/json");
    for &(name, value) in headers {
        request = request.header(name, value);
    }
    raw_answer(request.send(body), max_body_bytes)
}

fn raw_answer(
    answer: Result<Response<ureq::Body>, ureq::Error>,
    max_body_bytes: u64,
) -> Result<Raw, Error> {
    let mut response = match answer {
        Ok(response) => response,
        Err(ureq::Error::StatusCode(code)) => return Err(Error::Status(code)),
        Err(error) => return Err(Error::Network(error.to_string())),
    };
    let status = response.status().as_u16();
    let set_cookies = response
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .map(str::to_owned)
        .collect();
    let body = match response
        .body_mut()
        .with_config()
        .limit(max_body_bytes)
        .read_to_string()
    {
        Ok(body) => body,
        Err(ureq::Error::BodyExceedsLimit(limit)) => return Err(Error::BodyTooLarge(limit)),
        Err(_) if status >= 300 => String::new(),
        Err(error) => return Err(Error::Network(error.to_string())),
    };
    Ok(Raw {
        status,
        body,
        set_cookies,
    })
}

/// The longest a request waits here to be asked again. A host that asks for longer is not asked
/// again at all: sooner than it said would only be refused (and Binance bans an address that does).
const MOST_RETRY_WAIT: Duration = Duration::from_secs(5);

thread_local! {
    /// The `Retry-After` of the last refusal (HTTP 418 or 429) a request on this thread got.
    static REFUSAL_WAIT: Cell<Option<Duration>> = const { Cell::new(None) };
}

/// How long the host of the last request this thread made asked it to wait, when that request was
/// refused for asking too often (HTTP 418 or 429) with a `Retry-After` in seconds; taken, so it is
/// told once.
pub fn take_refusal_wait() -> Option<Duration> {
    REFUSAL_WAIT.take()
}

fn retry_after_of(value: Option<&str>) -> Option<Duration> {
    value
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map(Duration::from_secs)
}

/// How long to wait before asking again, or `None` when the host asked for more than this waits.
fn retry_delay(retry_after: Option<&str>, attempt: usize, random: u32) -> Option<Duration> {
    if let Some(wait) = retry_after_of(retry_after) {
        return (wait <= MOST_RETRY_WAIT).then_some(wait);
    }
    let base_ms = 250_u64.saturating_mul(1_u64 << attempt.min(4));
    let jitter = 75 + u64::from(random % 51); // 75–125% of the base delay.
    Some(Duration::from_millis(base_ms * jitter / 100))
}

fn jitter_seed() -> u32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.subsec_nanos())
}

fn get_with(
    agent: &impl Get,
    url: &str,
    headers: &[(&str, &str)],
    retry: Retry,
    max_body_bytes: u64,
    sleep: impl Fn(Duration),
) -> Result<String, Error> {
    fetch(agent, url, headers, retry, sleep, |body| {
        body.with_config().limit(max_body_bytes).read_to_string()
    })
}

/// A GET that returns the body as bytes, for images. `max_body_bytes` bounds what is read.
pub fn get_bytes(url: &str, max_body_bytes: u64) -> Result<Vec<u8>, Error> {
    fetch(
        agent_for(url),
        url,
        &[],
        Retry::Transient,
        std::thread::sleep,
        |body| body.with_config().limit(max_body_bytes).read_to_vec(),
    )
}

/// The request loop shared by every GET: retry classification and `Retry-After` live here, the
/// caller only says how to read a successful body.
fn fetch<T>(
    agent: &impl Get,
    url: &str,
    headers: &[(&str, &str)],
    retry: Retry,
    sleep: impl Fn(Duration),
    read: impl Fn(&mut ureq::Body) -> Result<T, ureq::Error>,
) -> Result<T, Error> {
    let attempts = if retry == Retry::Transient { 2 } else { 1 };
    REFUSAL_WAIT.set(None);
    for attempt in 0..attempts {
        let (result, retry_after) = match agent.get_url(url, headers) {
            Ok(mut response) => {
                let status = response.status().as_u16();
                if status >= 400 {
                    let retry_after = response
                        .headers()
                        .get("retry-after")
                        .and_then(|value| value.to_str().ok())
                        .map(str::to_owned);
                    if matches!(status, 418 | 429) {
                        REFUSAL_WAIT.set(retry_after_of(retry_after.as_deref()));
                    }
                    (Err(Error::Status(status)), retry_after)
                } else {
                    let body = read(response.body_mut()).map_err(|error| match error {
                        ureq::Error::BodyExceedsLimit(limit) => Error::BodyTooLarge(limit),
                        other => Error::Network(other.to_string()),
                    });
                    (body, None)
                }
            }
            Err(ureq::Error::StatusCode(code)) => (Err(Error::Status(code)), None),
            Err(error) => (Err(Error::Network(error.to_string())), None),
        };
        let should_retry = result.as_ref().err().is_some_and(Error::is_transient);
        if attempt + 1 == attempts || !should_retry {
            return result;
        }
        match retry_delay(retry_after.as_deref(), attempt, jitter_seed()) {
            Some(delay) => sleep(delay),
            None => return result,
        }
    }
    unreachable!("at least one attempt")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    fn serve(
        replies: &'static [(u16, &'static str)],
    ) -> (String, Arc<AtomicUsize>, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let count = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&count);
        let thread = std::thread::spawn(move || {
            for &(status, headers) in replies {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = [0_u8; 1024];
                let _ = stream.read(&mut request);
                seen.fetch_add(1, Ordering::SeqCst);
                let body = if status == 200 { "ok" } else { "error" };
                write!(stream, "HTTP/1.1 {status} test\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}", body.len()).unwrap();
            }
        });
        (url, count, thread)
    }

    #[test]
    fn transient_server_error_gets_one_more_attempt() {
        let (url, count, thread) = serve(&[(503, ""), (200, "")]);
        let agent =
            ureq::Agent::new_with_config(ureq::Agent::config_builder().max_redirects(0).build());
        assert_eq!(
            get_with(&agent, &url, &[], Retry::Transient, MAX_BODY_BYTES, |_| {}).unwrap(),
            "ok"
        );
        thread.join().unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn an_error_answer_comes_back_with_its_cookies() {
        let (url, count, thread) = serve(&[(
            404,
            "Set-Cookie: A3=one; Path=/; HttpOnly\r\nSet-Cookie: B=two\r\n",
        )]);
        let agent = ureq::Agent::new_with_config(
            ureq::Agent::config_builder()
                .http_status_as_error(false)
                .build(),
        );
        let raw = raw_with(&agent, &url, &[], MAX_BODY_BYTES).unwrap();
        thread.join().unwrap();
        assert_eq!(raw.status, 404);
        assert_eq!(raw.body, "error");
        assert_eq!(raw.set_cookies, ["A3=one; Path=/; HttpOnly", "B=two"]);
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_posted_query_sends_its_body_and_keeps_a_refusals_answer() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut received = Vec::new();
            let mut chunk = [0_u8; 1024];
            while !received.ends_with(b"{\"type\":\"meta\"}") {
                let read = stream.read(&mut chunk).unwrap();
                assert!(read > 0, "the request ended without its body");
                received.extend_from_slice(&chunk[..read]);
            }
            let _ = stream.write_all(
                b"HTTP/1.1 500 test\r\nContent-Length: 4\r\nConnection: close\r\n\r\nnull",
            );
            String::from_utf8(received).unwrap()
        });
        let agent = ureq::Agent::new_with_config(
            ureq::Agent::config_builder()
                .http_status_as_error(false)
                .build(),
        );
        let raw = post_json_with(&agent, &url, &[], r#"{"type":"meta"}"#, MAX_BODY_BYTES).unwrap();
        let request = server.join().unwrap().to_lowercase();
        assert_eq!((raw.status, raw.body.as_str()), (500, "null"));
        assert!(request.starts_with("post / "), "{request}");
        assert!(
            request.contains("content-type: application/json"),
            "{request}"
        );
    }

    #[test]
    fn rate_limit_is_left_to_caller_with_no_retry() {
        let (url, count, thread) = serve(&[(429, "")]);
        let agent = ureq::Agent::new_with_defaults();
        assert!(matches!(
            get_with(&agent, &url, &[], Retry::Never, MAX_BODY_BYTES, |_| {}),
            Err(Error::Status(429))
        ));
        thread.join().unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn transient_rate_limit_uses_retry_after() {
        let (url, count, thread) = serve(&[(429, "Retry-After: 2\r\n"), (200, "")]);
        let agent = ureq::Agent::new_with_config(
            ureq::Agent::config_builder()
                .http_status_as_error(false)
                .build(),
        );
        let delays = Mutex::new(Vec::new());
        assert_eq!(
            get_with(
                &agent,
                &url,
                &[],
                Retry::Transient,
                MAX_BODY_BYTES,
                |delay| { delays.lock().unwrap().push(delay) }
            )
            .unwrap(),
            "ok"
        );
        thread.join().unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 2);
        assert_eq!(*delays.lock().unwrap(), [Duration::from_secs(2)]);
    }

    #[test]
    fn response_body_limit_is_enforced() {
        let (url, _, thread) = serve(&[(200, "")]);
        let agent = ureq::Agent::new_with_defaults();
        assert!(matches!(
            get_with(&agent, &url, &[], Retry::Never, 1, |_| {}),
            Err(Error::BodyTooLarge(1))
        ));
        thread.join().unwrap();
    }

    #[test]
    fn bytes_are_read_whole_and_bounded() {
        let read =
            |limit: u64| move |body: &mut ureq::Body| body.with_config().limit(limit).read_to_vec();
        let agent = ureq::Agent::new_with_defaults();
        let (url, _, thread) = serve(&[(200, "")]);
        assert_eq!(
            fetch(
                &agent,
                &url,
                &[],
                Retry::Never,
                |_| {},
                read(MAX_BODY_BYTES)
            )
            .unwrap(),
            b"ok"
        );
        thread.join().unwrap();
        let (url, _, thread) = serve(&[(200, "")]);
        assert!(matches!(
            fetch(&agent, &url, &[], Retry::Never, |_| {}, read(1)),
            Err(Error::BodyTooLarge(1))
        ));
        thread.join().unwrap();
    }

    #[test]
    fn stalled_response_obeys_request_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0_u8; 1024];
            let _ = stream.read(&mut request);
            std::thread::sleep(Duration::from_millis(100));
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
        });
        let agent = ureq::Agent::new_with_config(
            ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_millis(30)))
                .build(),
        );
        assert!(matches!(
            get_with(&agent, &url, &[], Retry::Never, MAX_BODY_BYTES, |_| {}),
            Err(Error::Network(_))
        ));
        server.join().unwrap();
    }

    #[test]
    fn jitter_and_retry_after_are_bounded() {
        assert_eq!(retry_delay(Some("5"), 0, 0), Some(Duration::from_secs(5)));
        assert_eq!(
            retry_delay(Some("999"), 0, 0),
            None,
            "too long to wait here"
        );
        assert_eq!(retry_delay(None, 0, 0), Some(Duration::from_millis(187)));
        assert_eq!(retry_delay(None, 0, 50), Some(Duration::from_millis(312)));
    }

    #[test]
    fn a_host_that_asks_for_a_long_wait_is_not_asked_again_and_its_wait_is_told() {
        let (url, count, thread) = serve(&[(429, "Retry-After: 60\r\n")]);
        let agent = ureq::Agent::new_with_config(
            ureq::Agent::config_builder()
                .http_status_as_error(false)
                .build(),
        );
        let delays = Mutex::new(Vec::new());
        assert!(matches!(
            get_with(
                &agent,
                &url,
                &[],
                Retry::Transient,
                MAX_BODY_BYTES,
                |delay| { delays.lock().unwrap().push(delay) }
            ),
            Err(Error::Status(429))
        ));
        assert_eq!(take_refusal_wait(), Some(Duration::from_secs(60)));
        assert_eq!(take_refusal_wait(), None, "told once");
        assert_eq!(count.load(Ordering::SeqCst), 1, "not asked again");
        assert!(delays.lock().unwrap().is_empty());
        thread.join().unwrap();
    }

    #[test]
    fn a_ban_is_not_asked_again_and_its_wait_is_told() {
        let (url, count, thread) = serve(&[(418, "Retry-After: 120\r\n")]);
        let agent = ureq::Agent::new_with_config(
            ureq::Agent::config_builder()
                .http_status_as_error(false)
                .build(),
        );
        assert!(matches!(
            get_with(&agent, &url, &[], Retry::Transient, MAX_BODY_BYTES, |_| {}),
            Err(Error::Status(418))
        ));
        thread.join().unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert_eq!(take_refusal_wait(), Some(Duration::from_secs(120)));
    }
}
