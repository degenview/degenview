use crate::service::net::http::{self, MAX_BODY_BYTES};
use crate::service::net::rate_limit::{self, RateLimiter};
use crate::service::work_queue;
use degenview_market::ports::http::{Answer, Error, Http, Pace, Request, Retry};

/// `service::net::http`: its agent, proxy setting, timeout, body limit and retry, and the hosts'
/// schedules in `service::net::rate_limit`.
pub struct NetHttp;

impl Http for NetHttp {
    fn get(&self, request: &Request<'_>) -> Result<String, Error> {
        send(request, wait, http::get_text_with_limit)
    }

    fn get_raw(&self, request: &Request<'_>) -> Result<Answer, Error> {
        if let Some(pace) = request.pace {
            wait(pace);
        }
        http::get_raw(
            request.url,
            request.headers,
            request.max_body_bytes.unwrap_or(MAX_BODY_BYTES),
        )
        .map(answer)
        .map_err(Error::from)
    }

    fn post_json(&self, request: &Request<'_>, body: &str) -> Result<Answer, Error> {
        if let Some(pace) = request.pace {
            wait(pace);
        }
        http::post_json_raw(
            request.url,
            request.headers,
            body,
            request.max_body_bytes.unwrap_or(MAX_BODY_BYTES),
        )
        .map(answer)
        .map_err(Error::from)
    }
}

fn answer(raw: http::Raw) -> Answer {
    Answer {
        status: raw.status,
        body: raw.body,
        set_cookies: raw.set_cookies,
    }
}

/// Waits for the turn of a request on `pace`, or counts it and lets it go where it is not held.
pub(super) fn wait(pace: Pace) {
    if is_held(pace, work_queue::may_wait_for_budget()) {
        limiter(pace).wait_for_slot();
    } else {
        limiter(pace).count();
    }
}

/// Whether a request on `pace` waits for its turn, asked on a thread that `may_wait` for a budget
/// or on one that must not.
pub(super) fn is_held(pace: Pace, may_wait: bool) -> bool {
    match pace {
        Pace::Alpaca { waits } => waits && may_wait,
        _ => true,
    }
}

/// The schedule a host keeps for its requests, whoever asks.
pub(super) fn limiter(pace: Pace) -> &'static RateLimiter {
    match pace {
        Pace::CoinGecko => rate_limit::coingecko(),
        Pace::GeckoTerminal => rate_limit::geckoterminal(),
        Pace::Kraken => rate_limit::kraken(),
        Pace::Tiingo => rate_limit::tiingo(),
        Pace::CryptoCap => rate_limit::crypto_cap(),
        Pace::Deriv => rate_limit::deriv(),
        Pace::DerivHistory => rate_limit::deriv_history(),
        Pace::Alpaca { .. } => rate_limit::alpaca(),
    }
}

/// What the port's `Retry` means to the transport.
fn retry(retry: Retry) -> http::Retry {
    match retry {
        Retry::Never => http::Retry::Never,
        Retry::Transient => http::Retry::Transient,
    }
}

/// The request's terms handed to the transport: the wait for its host's turn first, then the GET
/// under the body limit it asked for, or the transport's usual one.
pub(super) fn send(
    request: &Request<'_>,
    wait: impl FnOnce(Pace),
    get: impl FnOnce(&str, &[(&str, &str)], http::Retry, u64) -> Result<String, http::Error>,
) -> Result<String, Error> {
    if let Some(pace) = request.pace {
        wait(pace);
    }
    get(
        request.url,
        request.headers,
        retry(request.retry),
        request.max_body_bytes.unwrap_or(MAX_BODY_BYTES),
    )
    .map_err(Error::from)
}

/// The transport's failure as the port tells it. What counts as transient is told twice, here and
/// in the transport's own retry (`http::Error::is_transient`): a test keeps the two together.
impl From<http::Error> for Error {
    fn from(error: http::Error) -> Self {
        match error {
            http::Error::Status(code) => Self::Status(code),
            http::Error::BodyTooLarge(limit) => Self::BodyTooLarge(limit),
            http::Error::Network(detail) => Self::Network(detail),
        }
    }
}
