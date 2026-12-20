//! Shared transport for idempotent market-data requests (GETs, and queries a host takes as POSTs). Provider parsing and rate limits
//! remain at their call sites; this only bounds network work and classifies failures.

use super::agent::FollowingAgent;
use super::trust;
use crate::i18n::tr;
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
    get_text_with_limit(url, headers, retry, MAX_BODY_BYTES, &AnyTurn)
}

pub fn head_status(url: &str) -> Result<u16, Error> {
    agent_for(url)
        .head_following(url)
        .map(|response| response.status().as_u16())
        .map_err(|error| Error::Network(error.to_string()))
}

/// For known large endpoints, such as Kalshi's unpaginated series catalog, and for a host whose
/// schedule every attempt keeps to (`turn`).
pub fn get_text_with_limit(
    url: &str,
    headers: &[(&str, &str)],
    retry: Retry,
    max_body_bytes: u64,
    turn: &dyn Turn,
) -> Result<String, Error> {
    get_with(
        agent_for(url),
        url,
        headers,
        retry,
        max_body_bytes,
        turn,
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

/// What a host's schedule has to say of each attempt of a GET, the one after a failure too.
pub trait Turn {
    /// Waits for the attempt's turn, or fails in its place when the host must not be asked now.
    fn take(&self) -> Result<(), Error>;

    /// The host answered the attempt, well or not; `header` reads a header of the answer.
    fn answered(&self, header: &dyn Fn(&str) -> Option<String>);

    /// The host refused the attempt for asking too often (HTTP 418 or 429), asking to wait
    /// `retry_after` when it said how long.
    fn refused(&self, status: u16, retry_after: Option<Duration>);
}

/// For a host whose attempts are nobody's to say.
pub struct AnyTurn;

impl Turn for AnyTurn {
    fn take(&self) -> Result<(), Error> {
        Ok(())
    }

    fn answered(&self, _header: &dyn Fn(&str) -> Option<String>) {}

    fn refused(&self, _status: u16, _retry_after: Option<Duration>) {}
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
    turn: &dyn Turn,
    sleep: impl Fn(Duration),
) -> Result<String, Error> {
    fetch(agent, url, headers, retry, turn, sleep, |body| {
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
        &AnyTurn,
        std::thread::sleep,
        |body| body.with_config().limit(max_body_bytes).read_to_vec(),
    )
}

/// The request loop shared by every GET: retry classification and `Retry-After` live here, the
/// caller only says how to read a successful body and whose `turn` each attempt waits for.
fn fetch<T>(
    agent: &impl Get,
    url: &str,
    headers: &[(&str, &str)],
    retry: Retry,
    turn: &dyn Turn,
    sleep: impl Fn(Duration),
    read: impl Fn(&mut ureq::Body) -> Result<T, ureq::Error>,
) -> Result<T, Error> {
    let attempts = if retry == Retry::Transient { 2 } else { 1 };
    for attempt in 0..attempts {
        turn.take()?;
        let (result, retry_after) = match agent.get_url(url, headers) {
            Ok(mut response) => {
                let status = response.status().as_u16();
                let header = |name: &str| {
                    let value = response.headers().get(name)?.to_str().ok()?;
                    Some(value.to_owned())
                };
                turn.answered(&header);
                if status >= 400 {
                    let retry_after = header("retry-after");
                    if matches!(status, 418 | 429) {
                        turn.refused(status, retry_after_of(retry_after.as_deref()));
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
            get_with(
                &agent,
                &url,
                &[],
                Retry::Transient,
                MAX_BODY_BYTES,
                &AnyTurn,
                |_| {}
            )
            .unwrap(),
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
            get_with(
                &agent,
                &url,
                &[],
                Retry::Never,
                MAX_BODY_BYTES,
                &AnyTurn,
                |_| {}
            ),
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
                &AnyTurn,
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
            get_with(&agent, &url, &[], Retry::Never, 1, &AnyTurn, |_| {}),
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
                &AnyTurn,
                |_| {},
                read(MAX_BODY_BYTES)
            )
            .unwrap(),
            b"ok"
        );
        thread.join().unwrap();
        let (url, _, thread) = serve(&[(200, "")]);
        assert!(matches!(
            fetch(&agent, &url, &[], Retry::Never, &AnyTurn, |_| {}, read(1)),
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
            get_with(
                &agent,
                &url,
                &[],
                Retry::Never,
                MAX_BODY_BYTES,
                &AnyTurn,
                |_| {}
            ),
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

    /// A host's schedule that writes down what it was told, and lets `most` attempts go.
    struct Told {
        most: usize,
        taken: AtomicUsize,
        /// The `X-Used` header of each answer.
        used: Mutex<Vec<Option<String>>>,
        refusals: Mutex<Vec<(u16, Option<Duration>)>>,
    }

    impl Told {
        fn letting(most: usize) -> Self {
            Self {
                most,
                taken: AtomicUsize::new(0),
                used: Mutex::new(Vec::new()),
                refusals: Mutex::new(Vec::new()),
            }
        }
    }

    impl Turn for Told {
        fn take(&self) -> Result<(), Error> {
            if self.taken.fetch_add(1, Ordering::SeqCst) < self.most {
                Ok(())
            } else {
                Err(Error::Status(429))
            }
        }

        fn answered(&self, header: &dyn Fn(&str) -> Option<String>) {
            self.used.lock().unwrap().push(header("x-used"));
        }

        fn refused(&self, status: u16, retry_after: Option<Duration>) {
            self.refusals.lock().unwrap().push((status, retry_after));
        }
    }

    /// What asking a host that gives `replies` came to: the answer, how often the host was asked,
    /// and how long the request waited between.
    fn asked(
        replies: &'static [(u16, &'static str)],
        turn: &Told,
    ) -> (Result<String, Error>, usize, Vec<Duration>) {
        let (url, count, thread) = serve(replies);
        let agent = ureq::Agent::new_with_config(
            ureq::Agent::config_builder()
                .http_status_as_error(false)
                .build(),
        );
        let delays = Mutex::new(Vec::new());
        let result = get_with(
            &agent,
            &url,
            &[],
            Retry::Transient,
            MAX_BODY_BYTES,
            turn,
            |delay| delays.lock().unwrap().push(delay),
        );
        thread.join().unwrap();
        let delays = delays.into_inner().unwrap();
        (result, count.load(Ordering::SeqCst), delays)
    }

    #[test]
    fn a_host_that_asks_for_a_long_wait_is_not_asked_again_and_its_wait_is_told() {
        const LIMITED: &[(u16, &str)] = &[(429, "Retry-After: 60\r\n")];
        const BANNED: &[(u16, &str)] = &[(418, "Retry-After: 120\r\n")];
        for (replies, refusal) in [
            (LIMITED, (429, Some(Duration::from_secs(60)))),
            (BANNED, (418, Some(Duration::from_secs(120)))),
        ] {
            let turn = Told::letting(2);
            let (result, count, delays) = asked(replies, &turn);
            assert!(matches!(result, Err(Error::Status(status)) if status == refusal.0));
            assert_eq!(count, 1, "not asked again");
            assert!(delays.is_empty());
            assert_eq!(*turn.refusals.lock().unwrap(), [refusal]);
        }
    }

    #[test]
    fn a_refusal_is_told_before_the_next_attempt_which_takes_a_turn_of_its_own() {
        let short = Duration::from_secs(3);
        let turn = Told::letting(2);
        let (result, count, delays) = asked(&[(429, "Retry-After: 3\r\n"), (200, "")], &turn);
        assert_eq!(result.unwrap(), "ok");
        assert_eq!((count, delays), (2, vec![short]));
        assert_eq!(turn.taken.load(Ordering::SeqCst), 2);
        assert_eq!(*turn.refusals.lock().unwrap(), [(429, Some(short))]);

        // A broken server is asked again on a turn too, and is no refusal.
        let turn = Told::letting(2);
        let (result, _, _) = asked(&[(503, "X-Used: 7\r\n"), (200, "X-Used: 9\r\n")], &turn);
        assert_eq!(result.unwrap(), "ok");
        assert_eq!(turn.taken.load(Ordering::SeqCst), 2);
        let used = turn.used.lock().unwrap().clone();
        assert_eq!(used, [Some("7".to_owned()), Some("9".to_owned())]);
        assert!(turn.refusals.lock().unwrap().is_empty());
    }

    #[test]
    fn an_attempt_whose_turn_is_denied_is_not_sent() {
        let turn = Told::letting(1);
        let (result, count, _) = asked(&[(429, "")], &turn);
        assert!(matches!(result, Err(Error::Status(429))));
        assert_eq!(count, 1);
        assert_eq!(*turn.refusals.lock().unwrap(), [(429, None)]);
    }
}
