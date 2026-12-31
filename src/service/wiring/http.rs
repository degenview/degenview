use crate::service::net::http::{self, AnyTurn, MAX_BODY_BYTES, Turn};
use crate::service::net::rate_limit::{self, HostPause, RateLimiter};
use crate::service::work_queue;
use degenview_market::ports::http::{Answer, Error, Http, Pace, Request, Retry};
use std::time::{Duration, Instant};

/// `service::net::http`: its agent, proxy setting, timeout, body limit and retry, and the hosts'
/// schedules in `service::net::rate_limit`.
pub struct NetHttp;

impl Http for NetHttp {
    fn get(&self, request: &Request<'_>) -> Result<String, Error> {
        let turn: &dyn Turn = match request.pace {
            Some(pace @ Pace::Binance { futures, .. }) => &HostTurn {
                pause: rate_limit::binance_pause(futures),
                now: Instant::now,
                sleep: std::thread::sleep,
                budget: move || wait(pace),
                spent: move |used| limiter(pace).spent(Instant::now(), used),
            },
            Some(pace @ Pace::BinanceOpenInterest) => &HostTurn {
                pause: rate_limit::binance_pause(true),
                now: Instant::now,
                sleep: std::thread::sleep,
                budget: move || wait(pace),
                // The weight header counts the other budget.
                spent: |_| {},
            },
            Some(pace @ Pace::Pionex { .. }) => &HostTurn {
                pause: rate_limit::pionex_pause(),
                now: Instant::now,
                sleep: std::thread::sleep,
                budget: move || wait(pace),
                spent: |_| {},
            },
            _ => &AnyTurn,
        };
        send(
            request,
            |pace| {
                // These are waited for by each attempt, not once for them all.
                if !matches!(
                    pace,
                    Pace::Binance { .. } | Pace::BinanceOpenInterest | Pace::Pionex { .. }
                ) {
                    wait(pace);
                }
            },
            |url, headers, retry, limit| {
                http::get_text_with_limit(url, headers, retry, limit, turn)
            },
        )
    }

    fn get_bytes(&self, request: &Request<'_>) -> Result<Vec<u8>, Error> {
        if let Some(pace) = request.pace {
            wait(pace);
        }
        http::get_bytes(
            request.url,
            request.max_body_bytes.unwrap_or(MAX_BODY_BYTES),
        )
        .map_err(Error::from)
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

    fn inherit(&self) -> Box<dyn Fn() + Send + Sync> {
        Box::new(work_queue::pass_on_budget_leave())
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
        limiter(pace).wait_for_slots(weight(pace));
    } else {
        limiter(pace).count(weight(pace));
    }
}

/// What a request on `pace` takes from its host's budget.
pub(super) fn weight(pace: Pace) -> usize {
    match pace {
        Pace::Binance { weight, .. } | Pace::Pionex { weight } => usize::from(weight),
        _ => 1,
    }
}

/// The longest a request waits here for a host's pause to end; one that is paused longer is not
/// sent, and fails as the host's refusal did, so no worker is held for minutes.
const MOST_PAUSE_WAIT: Duration = Duration::from_secs(5);

/// How long a host that refused this address and said nothing of how long is left alone: Binance
/// sends a `Retry-After` with both, so these are for when it does not, and a minute is Pionex's ban.
fn default_pause(status: u16) -> Duration {
    if status == 418 {
        Duration::from_secs(120)
    } else {
        Duration::from_secs(60)
    }
}

/// The turns of a host that charges a `budget` and, once it has refused this address for asking too
/// often (HTTP 418 or 429), is not asked by anyone for as long as it said (`pause`). `spent` is
/// given what the host says the address has spent of the budget, with each answer.
pub(super) struct HostTurn<'a, N, S, B, U> {
    pub(super) pause: &'a HostPause,
    pub(super) now: N,
    pub(super) sleep: S,
    pub(super) budget: B,
    pub(super) spent: U,
}

/// The request weight Binance has counted for this address in its minute under way, whoever spent
/// it.
const USED_WEIGHT: &str = "x-mbx-used-weight-1m";

impl<N: Fn() -> Instant, S: Fn(Duration), B: Fn(), U: Fn(usize)> HostTurn<'_, N, S, B, U> {
    /// Waits out the end of a pause, or fails as the refusal that began it did.
    fn heed_pause(&self) -> Result<(), http::Error> {
        match self.pause.left((self.now)()) {
            Some((left, status)) if left > MOST_PAUSE_WAIT => Err(http::Error::Status(status)),
            Some((left, _)) => {
                (self.sleep)(left);
                Ok(())
            }
            None => Ok(()),
        }
    }
}

impl<N: Fn() -> Instant, S: Fn(Duration), B: Fn(), U: Fn(usize)> Turn for HostTurn<'_, N, S, B, U> {
    /// The pause is looked at before and after the wait for the budget, which can be long.
    fn take(&self) -> Result<(), http::Error> {
        self.heed_pause()?;
        (self.budget)();
        self.heed_pause()
    }

    fn answered(&self, header: &dyn Fn(&str) -> Option<String>) {
        if let Some(used) = header(USED_WEIGHT).and_then(|used| used.trim().parse().ok()) {
            (self.spent)(used);
        }
    }

    fn refused(&self, status: u16, retry_after: Option<Duration>) {
        let wait = retry_after.unwrap_or_else(|| default_pause(status));
        self.pause.refused((self.now)(), status, wait);
    }
}

/// Whether a request on `pace` waits for its turn, asked on a thread that `may_wait` for a budget
/// or on one that must not.
pub(super) fn is_held(pace: Pace, may_wait: bool) -> bool {
    match pace {
        Pace::Alpaca { waits } => waits && may_wait,
        Pace::Binance { .. } | Pace::BinanceOpenInterest | Pace::TwelveData { .. } => may_wait,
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
        Pace::Binance { futures, .. } => rate_limit::binance(futures),
        Pace::BinanceOpenInterest => rate_limit::binance_open_interest(),
        Pace::Pionex { .. } => rate_limit::pionex(),
        Pace::TwelveData { per_minute } => rate_limit::twelvedata(per_minute),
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
