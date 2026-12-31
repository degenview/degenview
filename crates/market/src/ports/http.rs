//! How a venue asks the network: a GET, or a query it POSTs, and what to do when it fails.

use crate::error::{ProviderError, Statuses};
use degenview_market_core::Listing;

/// Whether a failed request is asked once more.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Retry {
    /// The caller owns backoff, or another request would exceed a provider's limit.
    Never,
    /// One extra attempt for failures that may pass (see [`Error::is_transient`]).
    Transient,
}

/// Why a request got no body, as far as a venue tells its failures apart.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum Error {
    /// The host answered with this status.
    #[error("HTTP {0}")]
    Status(u16),
    /// The body held more than the request allowed.
    #[error("response exceeds {0} bytes")]
    BodyTooLarge(u64),
    /// No answer came: the connection failed, timed out, or broke while the body was read.
    #[error("{0}")]
    Network(String),
}

impl Error {
    /// A failure that asking again may not repeat: the connection failed, or the host said it was
    /// busy or broken (408, 425, 429, 5xx). A refusal of this request (4xx) or a body too big is
    /// not.
    pub fn is_transient(&self) -> bool {
        matches!(
            self,
            Self::Status(408 | 425 | 429 | 500..=599) | Self::Network(_)
        )
    }
}

/// A host with a schedule of its own, which its requests keep to whoever asks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Pace {
    CoinGecko,
    GeckoTerminal,
    Kraken,
    /// Tiingo's free plan: 50 requests an hour, 1,000 a day.
    Tiingo,
    /// CoinMarketCap's website data (the crypto market-cap indices): no published limit, so a
    /// second a request.
    CryptoCap,
    /// Deriv: 220 questions a minute for the address.
    Deriv,
    /// Deriv's smaller allowance for candles that reach more than 60 days back: 10 a minute.
    DerivHistory,
    /// Alpaca's budget of requests a minute: they go at once while there is room. `waits` is
    /// whether this one may be held back until there is (where its thread can be held; the
    /// adapter's say); one that does not is only counted.
    Alpaca {
        waits: bool,
    },
    /// Binance's budget of request weight a minute, one per host: `futures` is fapi (USDⓈ-M
    /// perpetuals), else the spot API. `weight` is what Binance charges for this request. Where its
    /// thread may be held, a request waits while the budget is spent; elsewhere it is counted and
    /// goes. None is sent while the host has refused this address (HTTP 418 or 429) and asked to
    /// wait.
    Binance {
        futures: bool,
        weight: u16,
    },
    /// Binance's open interest history, counted apart from the request weight: 1,000 requests in
    /// five minutes. It keeps the futures host's pause after a 418 or 429.
    BinanceOpenInterest,
    /// Twelve Data's credits a minute, which the plan of the key sets (8 on the free one): a
    /// request takes one while there is room, and waits where its thread may be held. `per_minute`
    /// is what the venue may spend of them, which is set by what the key's plan says.
    TwelveData {
        per_minute: u16,
    },
    /// Pionex's budget of request weight a second: `weight` is what it charges for this request.
    /// The wait is a second or two, so any thread is held for it. After an HTTP 429 the address is
    /// shut out for a minute, which each further request lengthens: none is sent until then.
    Pionex {
        weight: u16,
    },
}

impl Pace {
    /// Whether the host takes one request at a time with a gap between, so that it is asked less
    /// often and from one worker. A budget a minute is neither.
    pub fn spaces_requests(self) -> bool {
        !matches!(
            self,
            Self::Alpaca { .. }
                | Self::Binance { .. }
                | Self::BinanceOpenInterest
                | Self::TwelveData { .. }
                | Self::Pionex { .. }
        )
    }
}

/// A request's address and the terms it is made on. Its `Debug` names the headers and leaves their values out:
/// they carry the user's keys.
#[derive(Clone, Copy)]
pub struct Request<'a> {
    pub url: &'a str,
    pub headers: &'a [(&'a str, &'a str)],
    pub retry: Retry,
    /// The most the body may hold; `None` is the transport's usual limit.
    pub max_body_bytes: Option<u64>,
    /// The host's schedule the request waits its turn on, before it is sent.
    pub pace: Option<Pace>,
    /// What the statuses of this kind of request mean to the venue beyond a rate limit: a status
    /// means what the endpoint makes of it (`ProviderError::http_with`).
    pub statuses: Statuses,
}

impl std::fmt::Debug for Request<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Request")
            .field("url", &self.url)
            .field(
                "headers",
                &self
                    .headers
                    .iter()
                    .map(|(name, _)| name)
                    .collect::<Vec<_>>(),
            )
            .field("retry", &self.retry)
            .field("max_body_bytes", &self.max_body_bytes)
            .field("pace", &self.pace)
            .field("statuses", &self.statuses)
            .finish()
    }
}

impl<'a> Request<'a> {
    /// A GET of `url` that is asked once more after a failure that may pass.
    pub fn get(url: &'a str) -> Self {
        Self {
            url,
            headers: &[],
            retry: Retry::Transient,
            max_body_bytes: None,
            pace: None,
            statuses: &[],
        }
    }

    pub fn headers(self, headers: &'a [(&'a str, &'a str)]) -> Self {
        Self { headers, ..self }
    }

    pub fn retry(self, retry: Retry) -> Self {
        Self { retry, ..self }
    }

    pub fn max_body_bytes(self, limit: u64) -> Self {
        Self {
            max_body_bytes: Some(limit),
            ..self
        }
    }

    pub fn paced(self, pace: Pace) -> Self {
        Self {
            pace: Some(pace),
            ..self
        }
    }

    /// The table that reads this request's statuses: one per kind of request a venue makes, since
    /// a 400 to a request that names a market says it is unknown, and to one that names none says
    /// nothing about any.
    pub fn statuses(self, statuses: Statuses) -> Self {
        Self { statuses, ..self }
    }
}

/// An answer of any status, with what a plain [`Http::get`] leaves out. Its `Debug` counts the
/// cookies and leaves their values out: a host sets them to identify the caller.
#[derive(Clone, Eq, PartialEq)]
pub struct Answer {
    pub status: u16,
    pub body: String,
    /// Every `Set-Cookie` header of the answer, as the host wrote it (`name=value; Path=/; …`).
    pub set_cookies: Vec<String>,
}

impl std::fmt::Debug for Answer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Answer")
            .field("status", &self.status)
            .field("body", &self.body)
            .field("set_cookies", &self.set_cookies.len())
            .finish()
    }
}

pub trait Http: Send + Sync {
    /// The body of a successful answer.
    fn get(&self, request: &Request<'_>) -> Result<String, Error>;

    /// The body of a successful answer as it came, for a file that is no text.
    fn get_bytes(&self, request: &Request<'_>) -> Result<Vec<u8>, Error>;

    /// The answer, whatever its status, for a host whose refusal carries what the caller needs
    /// (Yahoo hands out its cookie on a 404). Only a request that got no answer is an `Err`;
    /// reading the status is the caller's, and `request.retry` and `request.statuses` do not apply.
    fn get_raw(&self, request: &Request<'_>) -> Result<Answer, Error>;

    /// The answer to a POST of the JSON document `body`, whatever its status, for a host whose
    /// public queries are POSTed (Hyperliquid) and whose refusal says what was wrong in its body.
    /// As [`Http::get_raw`]: only no answer is an `Err`, and `request.retry` and
    /// `request.statuses` do not apply. `request.headers` are sent beside the content type.
    fn post_json(&self, request: &Request<'_>, body: &str) -> Result<Answer, Error>;

    /// Called on the thread that asks; what it returns is run on each thread a venue then asks
    /// from in its place (the pages of a history, side by side), to give it what the asking thread
    /// was allowed: waiting for a host's budget.
    fn inherit(&self) -> Box<dyn Fn() + Send + Sync> {
        Box::new(|| {})
    }
}

impl dyn Http + '_ {
    /// [`Http::get`] with a failure told as `venue`'s, its statuses read by the request's own table
    /// (`ProviderError::http_with`).
    pub fn fetch(
        &self,
        venue: impl Into<Listing>,
        request: &Request<'_>,
    ) -> Result<String, ProviderError> {
        self.get(request)
            .map_err(|error| ProviderError::http_with(venue, request.statuses, error))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_printed_for_debugging_names_its_headers_and_not_their_values() {
        let request = Request::get("https://example.test/bars")
            .headers(&[("APCA-API-SECRET-KEY", "s3cr3t-value")]);
        let printed = format!("{request:?} {request:#?}");
        assert!(printed.contains("APCA-API-SECRET-KEY"), "{printed}");
        assert!(!printed.contains("s3cr3t-value"), "{printed}");
    }

    #[test]
    fn only_a_failure_that_may_pass_is_transient() {
        for status in [408, 425, 429, 500, 503, 599] {
            assert!(Error::Status(status).is_transient(), "{status}");
        }
        assert!(Error::Network("reset".to_owned()).is_transient());
        for status in [400, 401, 403, 404, 410, 600] {
            assert!(!Error::Status(status).is_transient(), "{status}");
        }
        assert!(!Error::BodyTooLarge(1).is_transient());
    }

    #[test]
    fn a_failure_prints_what_happened_without_words_for_a_person() {
        assert_eq!(Error::Status(503).to_string(), "HTTP 503");
        assert_eq!(
            Error::BodyTooLarge(1_024).to_string(),
            "response exceeds 1024 bytes"
        );
        assert_eq!(Error::Network("reset".to_owned()).to_string(), "reset");
    }
}
