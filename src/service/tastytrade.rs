//! tastytrade's API, as far as dxFeed needs it: the refresh token of the user's own OAuth
//! application buys an access token, and that buys the quote token and dxLink address. The quote
//! token lasts 24 hours and the access token 15 minutes; only the first is kept.

use crate::model::dxfeed::{Credentials, SignInFailure};
use crate::service::net::agent;
use serde_json::Value;
use std::io::Read;
use std::time::Duration;

/// Where the credentials are sent, and the server they are kept for.
pub const HOST: &str = "api.tastyworks.com";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_ANSWER_BYTES: u64 = 64 * 1024;
/// tastytrade turns away a request without a `product/version` agent.
const USER_AGENT: &str = concat!("DegenView/", env!("CARGO_PKG_VERSION"));

/// How long a quote token lasts when tastytrade does not say.
const USUAL_LIFETIME: Duration = Duration::from_secs(24 * 60 * 60);

/// What the quote streamer takes. Its token is a secret: never logged.
#[derive(Clone, Eq, PartialEq)]
pub struct QuoteToken {
    pub token: String,
    pub url: String,
    /// From when it was issued until it expires, so that this computer's clock being off does not
    /// matter.
    pub lifetime: Duration,
}

/// Signs in and asks for a quote token. Blocks; call it on a worker.
pub fn quote_token(credentials: &Credentials) -> Result<QuoteToken, SignInFailure> {
    let url = format!("https://{HOST}/oauth/token");
    let body = serde_json::json!({
        "grant_type": "refresh_token",
        "refresh_token": credentials.refresh_token.0.trim(),
        "client_secret": credentials.client_secret.0.trim(),
    })
    .to_string();
    let answer = agent_for(&url)
        .post(&url)
        .header("Content-Type", "application/json")
        .send(body.as_str());
    let access = access_token(read(answer)?)?;

    let url = format!("https://{HOST}/api-quote-tokens");
    let answer = agent_for(&url)
        .get(&url)
        .header("Authorization", &format!("Bearer {access}"))
        .call();
    from_quote_answer(read(answer)?)
}

fn agent_for(url: &str) -> ureq::Agent {
    agent::for_url(url, |config| {
        config
            .timeout_global(Some(REQUEST_TIMEOUT))
            .max_redirects(0)
            .max_redirects_will_error(false)
            .http_status_as_error(false)
            .https_only(true)
            .user_agent(USER_AGENT)
    })
}

/// The status and body of an answer.
fn read(
    answer: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<(u16, String), SignInFailure> {
    let mut response = answer.map_err(|_| SignInFailure::Unreachable)?;
    let status = response.status().as_u16();
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(MAX_ANSWER_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|_| SignInFailure::Unreachable)?;
    Ok((status, String::from_utf8_lossy(&bytes).into_owned()))
}

/// The JSON of a successful answer; a refusal of who asks is told apart from any other failure.
fn accepted((status, body): (u16, String)) -> Result<Value, SignInFailure> {
    match status {
        200 | 201 => serde_json::from_str(&body).map_err(|_| SignInFailure::Answered(status)),
        400 | 401 | 403 => Err(SignInFailure::Rejected),
        _ => Err(SignInFailure::Answered(status)),
    }
}

fn text<'a>(value: &'a Value, pointer: &str) -> Result<&'a str, SignInFailure> {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .ok_or(SignInFailure::Answered(200))
}

fn access_token(answer: (u16, String)) -> Result<String, SignInFailure> {
    Ok(text(&accepted(answer)?, "/access_token")?.to_owned())
}

fn from_quote_answer(answer: (u16, String)) -> Result<QuoteToken, SignInFailure> {
    let answer = accepted(answer)?;
    Ok(QuoteToken {
        lifetime: lifetime(&answer).unwrap_or(USUAL_LIFETIME),
        token: text(&answer, "/data/token")?.to_owned(),
        url: text(&answer, "/data/dxlink-url")?.to_owned(),
    })
}

fn lifetime(answer: &Value) -> Option<Duration> {
    let at = |pointer: &str| text(answer, pointer).ok()?.parse::<jiff::Timestamp>().ok();
    let seconds = at("/data/expires-at")?.as_second() - at("/data/issued-at")?.as_second();
    u64::try_from(seconds)
        .ok()
        .filter(|seconds| *seconds > 0)
        .map(Duration::from_secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_read_and_a_refusal_is_told_apart() {
        let ok = |body: &str| (200, body.to_owned());
        assert_eq!(
            access_token(ok(r#"{"access_token":"a","expires_in":900}"#)),
            Ok("a".to_owned())
        );
        let quote = from_quote_answer(ok(
            r#"{"data":{"token":"q","dxlink-url":"wss://feed.test/realtime","level":"api"},"context":"/api-quote-tokens"}"#,
        ))
        .map(|quote| (quote.token, quote.url));
        assert_eq!(
            quote,
            Ok(("q".to_owned(), "wss://feed.test/realtime".to_owned()))
        );
        for status in [400, 401, 403] {
            assert_eq!(
                access_token((status, String::new())),
                Err(SignInFailure::Rejected)
            );
        }
        assert_eq!(
            access_token((429, String::new())),
            Err(SignInFailure::Answered(429))
        );
        assert_eq!(access_token(ok("{}")), Err(SignInFailure::Answered(200)));
        let lasting = from_quote_answer(ok(
            r#"{"data":{"token":"q","dxlink-url":"wss://feed.test","issued-at":"2026-12-28T10:00:00.000+00:00","expires-at":"2026-12-28T16:00:00.000+00:00"}}"#,
        ))
        .map(|quote| quote.lifetime);
        assert_eq!(lasting, Ok(Duration::from_secs(6 * 60 * 60)));
    }
}
