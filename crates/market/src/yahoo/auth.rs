//! Every request to Yahoo goes through [`Yahoo::send`]: it carries a browser's `User-Agent`, and
//! the cookie and crumb Yahoo asks of some endpoints once it has handed them out.
//!
//! The handshake is Yahoo's: `fc.yahoo.com/consent` answers a 404 whose `Set-Cookie` is the cookie
//! (why the port has `get_raw`), and `getcrumb` answers the crumb for that cookie, which later
//! requests send as `&crumb=`. A request is first made bare, with the held cookie and crumb if
//! there are any: Yahoo answers a 401 or 403 (or a 200 saying "Invalid Crumb") when it wants them,
//! and the request is made once more after a new handshake. An option chain is never answered
//! bare, so its first request already carries both ([`Auth::Session`]). Adapted from yfinance-rs
//! (MIT), see `NOTICE.md`.

use super::Yahoo;
use crate::error::{ErrorKind, ProviderError, Statuses};
use crate::ports::http::{Answer, Request, Retry};
use degenview_market_core::DataSource;
use degenview_market_core::lock::lock;
use std::sync::Arc;
use std::sync::atomic::Ordering;

const COOKIE_URL: &str = "https://fc.yahoo.com/consent";
const CRUMB_URL: &str = "https://query1.finance.yahoo.com/v1/test/getcrumb";

/// What Yahoo's servers expect of a browser; a bare client is answered with 429.
const USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Safari/537.36";

/// How long a failed handshake is left alone: longer when Yahoo said too many requests.
const HANDSHAKE_PAUSE_MS: i64 = 10_000;
const HANDSHAKE_PAUSE_RATE_LIMITED_MS: i64 = 60_000;

/// The most a crumb may hold.
const MAX_CRUMB_BYTES: usize = 128;
/// An answer longer than this is data, not a refusal to read the crumb out of.
const MAX_REFUSAL_BYTES: usize = 200;

/// The cookie and crumb Yahoo handed out. Not `Debug`: they identify the caller.
pub(super) struct Session {
    cookie: String,
    crumb: String,
}

/// Whether a request carries the crumb.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Auth {
    /// Candles and news: no crumb. The cookie goes along once there is one.
    Cookie,
    /// Search and prices: the crumb too, once there is one.
    Crumb,
    /// Option chains: the cookie and crumb from the first request on, after a handshake if there
    /// is no session yet.
    Session,
}

impl Yahoo {
    /// The body of the answer to a GET of `url` (a crumb is appended as `crumb=` where `auth`
    /// says). `statuses` says what the HTTP errors of this kind of request mean.
    pub(super) fn send(
        &self,
        url: &str,
        auth: Auth,
        statuses: Statuses,
    ) -> Result<String, ProviderError> {
        let answer = self.send_answer(url, auth)?;
        match answer.status {
            200..=299 => Ok(answer.body),
            code => Err(ProviderError::http_with(
                DataSource::Yahoo,
                statuses,
                crate::ports::http::Error::Status(code),
            )),
        }
    }

    /// The answer to a GET of `url` whatever its status, for a caller that reads a refusal's body.
    /// Only a refusal of the cookie or crumb is dealt with here: a new session is made (shared with
    /// the requests refused at the same time) and the request made once more.
    pub(super) fn send_answer(&self, url: &str, auth: Auth) -> Result<Answer, ProviderError> {
        let mut held = lock(&self.session).clone();
        if auth == Auth::Session && held.is_none() {
            held = Some(self.refreshed(None)?);
        }
        match self.attempt(url, auth, held.as_deref())? {
            Attempt::Answered(answer) => Ok(answer),
            Attempt::WantsSession => {
                let fresh = self.refreshed(held.as_ref())?;
                match self.attempt(url, auth, Some(&fresh))? {
                    Attempt::Answered(answer) => Ok(answer),
                    Attempt::WantsSession => {
                        self.forget(&fresh);
                        Err(ProviderError::refused(
                            DataSource::Yahoo,
                            "Yahoo refused a new cookie and crumb",
                        ))
                    }
                }
            }
        }
    }

    /// A session Yahoo has not refused: the one now held if it is not the `rejected` one (another
    /// request made it while this one waited), else a new one.
    fn refreshed(&self, rejected: Option<&Arc<Session>>) -> Result<Arc<Session>, ProviderError> {
        let _one_at_a_time = lock(&self.refresh);
        if let Some(current) = lock(&self.session).clone()
            && rejected.is_none_or(|rejected| !Arc::ptr_eq(rejected, &current))
        {
            return Ok(current);
        }
        let now = self.clock.now_ms();
        if now < self.handshake_barred_until.load(Ordering::SeqCst) {
            // The host just refused one: the same refusal, without asking it again.
            return Err(ProviderError::new(
                DataSource::Yahoo,
                ErrorKind::RateLimited,
            ));
        }
        let session = self.handshake().inspect_err(|error| {
            let wait = if error.is_rate_limited() {
                HANDSHAKE_PAUSE_RATE_LIMITED_MS
            } else {
                HANDSHAKE_PAUSE_MS
            };
            self.handshake_barred_until
                .store(now + wait, Ordering::SeqCst);
        })?;
        *lock(&self.session) = Some(Arc::clone(&session));
        Ok(session)
    }

    /// Drops `rejected` if it is still the session held: a newer one, made by another request, is
    /// not the one Yahoo refused.
    fn forget(&self, rejected: &Arc<Session>) {
        let mut held = lock(&self.session);
        if held
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, rejected))
        {
            *held = None;
        }
    }

    fn attempt(
        &self,
        url: &str,
        auth: Auth,
        session: Option<&Session>,
    ) -> Result<Attempt, ProviderError> {
        let url = match (auth, session) {
            (Auth::Crumb | Auth::Session, Some(session)) => {
                let separator = if url.contains('?') { '&' } else { '?' };
                format!(
                    "{url}{separator}crumb={}",
                    crate::url::encode_component(&session.crumb)
                )
            }
            _ => url.to_owned(),
        };
        let cookie = session.map(|session| session.cookie.as_str());
        let answer = self.get(&url, cookie)?;
        Ok(match answer.status {
            200..=299 if refuses_crumb(&answer.body) => Attempt::WantsSession,
            401 | 403 => Attempt::WantsSession,
            _ => Attempt::Answered(answer),
        })
    }

    /// One GET, whatever the status, as a browser makes it.
    fn get(&self, url: &str, cookie: Option<&str>) -> Result<Answer, ProviderError> {
        let mut headers = vec![("User-Agent", USER_AGENT), ("Accept", "*/*")];
        if let Some(cookie) = cookie {
            headers.push(("Cookie", cookie));
        }
        self.http
            .get_raw(&Request::get(url).headers(&headers).retry(Retry::Never))
            .map_err(|error| ProviderError::http(DataSource::Yahoo, error))
    }

    /// A new cookie, and the crumb that goes with it.
    fn handshake(&self) -> Result<Arc<Session>, ProviderError> {
        let answer = self.get(COOKIE_URL, None)?;
        if answer.status == 429 {
            return Err(ProviderError::new(
                DataSource::Yahoo,
                ErrorKind::RateLimited,
            ));
        }
        let cookie = cookie_header(&answer.set_cookies)
            .ok_or_else(|| ProviderError::refused(DataSource::Yahoo, "Yahoo sent no cookie"))?;
        let answer = self.get(CRUMB_URL, Some(&cookie))?;
        match answer.status {
            429 => {
                return Err(ProviderError::new(
                    DataSource::Yahoo,
                    ErrorKind::RateLimited,
                ));
            }
            200..=299 => {}
            code => {
                return Err(ProviderError::http(
                    DataSource::Yahoo,
                    crate::ports::http::Error::Status(code),
                ));
            }
        }
        let crumb = answer.body.trim();
        if !is_crumb(crumb) {
            return Err(ProviderError::refused(
                DataSource::Yahoo,
                "Yahoo sent no usable crumb",
            ));
        }
        Ok(Arc::new(Session {
            cookie,
            crumb: crumb.to_owned(),
        }))
    }
}

enum Attempt {
    /// An answer to go by, of any status.
    Answered(Answer),
    /// Yahoo wants a (new) cookie and crumb.
    WantsSession,
}

/// The `Cookie` header for the `Set-Cookie` values of an answer: each one's `name=value`, before
/// its attributes.
fn cookie_header(set_cookies: &[String]) -> Option<String> {
    let pairs: Vec<&str> = set_cookies
        .iter()
        .filter_map(|cookie| cookie.split(';').next())
        .map(str::trim)
        .filter(|pair| pair.contains('='))
        .collect();
    (!pairs.is_empty()).then(|| pairs.join("; "))
}

/// Whether `text` can be a crumb: short, with no space or control character, and not an error page
/// or a refusal in words (Yahoo answers those with a 200 and a short body when it is angry).
fn is_crumb(text: &str) -> bool {
    const NOT_A_CRUMB: [&str; 8] = [
        "too many requests",
        "unauthorized",
        "forbidden",
        "invalid crumb",
        "invalid credentials",
        "rate limit",
        "not found",
        "error",
    ];
    let lower = text.to_ascii_lowercase();
    !text.is_empty()
        && text.len() <= MAX_CRUMB_BYTES
        && !text.chars().any(|c| c.is_whitespace() || c.is_control())
        && !text.contains(['<', '>'])
        && !text.starts_with(['{', '['])
        && !NOT_A_CRUMB.iter().any(|phrase| lower.contains(phrase))
}

/// Whether a 200 answer is Yahoo saying the crumb (or cookie) was refused: a short body that says
/// so, where data is long.
fn refuses_crumb(body: &str) -> bool {
    if body.len() > MAX_REFUSAL_BYTES {
        return false;
    }
    let lower = body.to_ascii_lowercase();
    ["invalid crumb", "invalid credentials", "unauthorized"]
        .iter()
        .any(|phrase| lower.contains(phrase))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cookie_header_is_each_name_and_value_without_attributes() {
        let cookies = [
            "A3=d=AQAB&S=xyz; Expires=Thu, 2 Dec 2027 04:56:21 GMT; Domain=.yahoo.com; Secure"
                .to_owned(),
            "B=abc; Path=/".to_owned(),
            "Secure".to_owned(),
        ];
        assert_eq!(
            cookie_header(&cookies).as_deref(),
            Some("A3=d=AQAB&S=xyz; B=abc")
        );
        assert_eq!(cookie_header(&[]), None);
    }

    #[test]
    fn a_crumb_is_short_and_plain_and_not_an_error_in_words() {
        assert!(is_crumb("Dk3r.TZ9aXy"));
        for text in [
            "",
            "two words",
            "<html>",
            "{\"finance\":{}}",
            "Too Many Requests",
            "Invalid Crumb",
            &"x".repeat(129),
        ] {
            assert!(!is_crumb(text), "{text:?}");
        }
    }

    #[test]
    fn only_a_short_answer_saying_so_refuses_the_crumb() {
        assert!(refuses_crumb(
            r#"{"finance":{"error":{"description":"Invalid Crumb"}}}"#
        ));
        assert!(!refuses_crumb(&format!(
            r#"{{"quotes":[],"note":"unauthorized{}"}}"#,
            " ".repeat(300)
        )));
        assert!(!refuses_crumb(r#"{"quoteResponse":{"result":[]}}"#));
    }

    fn session(crumb: &str) -> Arc<Session> {
        Arc::new(Session {
            cookie: "A3=x".to_owned(),
            crumb: crumb.to_owned(),
        })
    }

    #[test]
    fn a_request_refused_with_a_session_another_has_replaced_uses_the_new_one_and_asks_nothing() {
        let rig = crate::ports::fakes::Rig::new();
        let yahoo = Yahoo::new(&rig.context());
        let (old, new) = (session("old"), session("new"));
        *lock(&yahoo.session) = Some(Arc::clone(&new));
        let used = yahoo.refreshed(Some(&old)).expect("a session");
        assert!(Arc::ptr_eq(&used, &new));
        assert!(rig.http.urls().is_empty(), "no second handshake");
    }

    #[test]
    fn a_refused_session_is_forgotten_only_while_it_is_the_one_held() {
        let rig = crate::ports::fakes::Rig::new();
        let yahoo = Yahoo::new(&rig.context());
        let (stale, current) = (session("stale"), session("current"));
        *lock(&yahoo.session) = Some(Arc::clone(&current));
        yahoo.forget(&stale);
        assert!(
            lock(&yahoo.session)
                .as_ref()
                .is_some_and(|held| Arc::ptr_eq(held, &current))
        );
        yahoo.forget(&current);
        assert!(lock(&yahoo.session).is_none());
    }

    #[test]
    fn a_handshake_the_host_refused_is_not_repeated_for_every_request_that_follows() {
        use crate::venue::quotes::{QuoteRequest, QuoteSource};
        use degenview_market_core::exchange::Market;
        let rig = crate::ports::fakes::Rig::new();
        let yahoo = Yahoo::new(&rig.context());
        let requests = [QuoteRequest::plain(DataSource::Yahoo, "AAPL")];
        // Every request is refused for want of a session, and the cookie answer is a 429.
        for _ in 0..3 {
            rig.http.on_raw("/v7/finance/quote?", 401, "", &[]);
        }
        rig.http
            .on_raw("fc.yahoo.com", 429, "Too Many Requests", &[]);
        let first = yahoo.fetch_quotes(Market::Spot, &requests).unwrap_err();
        assert!(first.is_rate_limited());
        let asked = rig.http.urls().len();
        let second = yahoo.fetch_quotes(Market::Spot, &requests).unwrap_err();
        assert!(second.is_rate_limited());
        // The second round made its one request and no handshake.
        assert_eq!(rig.http.urls().len(), asked + 1, "{:?}", rig.http.urls());
        // A minute and a bit later it tries again.
        rig.clock.advance(std::time::Duration::from_secs(61));
        rig.http.on_raw("fc.yahoo.com", 404, "", &["A3=x; Path=/"]);
        rig.http.on("getcrumb", "crumb1");
        rig.http
            .on("/v7/finance/quote?", "{\"quoteResponse\":{\"result\":[]}}");
        assert!(yahoo.fetch_quotes(Market::Spot, &requests).is_ok());
    }
}
