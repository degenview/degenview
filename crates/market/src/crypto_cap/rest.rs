//! The request for one window of the global-metrics history.

use super::interval::{Interval, Window};
use super::{PACE, parse};
use crate::error::ProviderError;
use crate::ports::clock::Clock;
use crate::ports::http::{Answer, Error, Http, Request, Retry};
use degenview_market_core::DataSource;
use degenview_market_core::market::crypto_cap::{CoinCap, Reading};
use std::sync::{Arc, Mutex, PoisonError};

const URL: &str = "https://api.coinmarketcap.com/data-api/v3/global-metrics/quotes/historical";

pub(super) fn url(interval: Interval, window: &Window) -> String {
    let (from, to) = window.query_seconds();
    format!(
        "{URL}?format=chart_altcoin&interval={}&timeStart={from}&timeEnd={to}",
        interval.query()
    )
}

/// One coin's own history, which the same website serves by the coin's id priced in dollars
/// (2781). It has hourly and daily points; asked for five minutes it answers an error. A long
/// range is thinned to some 730 points, so a window of 2,000 spacings has one every second one.
const COIN_URL: &str = "https://api.coinmarketcap.com/data-api/v3/cryptocurrency/historical";

pub(super) fn coin_url(id: u64, interval: Interval, window: &Window) -> String {
    let (from, to) = window.query_seconds();
    format!(
        "{COIN_URL}?id={id}&convertId=2781&timeStart={from}&timeEnd={to}&interval={}",
        interval.query()
    )
}

/// How many tries in a row fail before the site is taken to be out of reach: three requests,
/// each asked twice. One window that cannot be had does not shut the others.
const FAILURES: u32 = 6;

/// How long no request is made to a site out of reach, and to one that said too many.
const OUT_OF_REACH_MS: i64 = 10_000;
const RATE_LIMITED_MS: i64 = 60_000;

/// The way to the website, shut for a while once it stops serving: no answer, a refusal or a
/// server's error several times in a row, or once a rate limit. An index is made of up to a
/// hundred windows, asked for a second apart, each with what is kept to fall back on: offline,
/// trying them all one by one kept a watchlist blank for minutes.
pub(super) struct Gate {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    failures: Mutex<Failures>,
}

#[derive(Default)]
struct Failures {
    in_a_row: u32,
    /// Until when no request is made, and why.
    shut: Option<(i64, Error)>,
}

impl Gate {
    pub(super) fn new(http: Arc<dyn Http>, clock: Arc<dyn Clock>) -> Self {
        Self {
            http,
            clock,
            failures: Mutex::default(),
        }
    }

    fn through<T>(&self, ask: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
        let lock = || self.failures.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((until, error)) = &lock().shut
            && self.clock.now_ms() < *until
        {
            return Err(error.clone());
        }
        // Not held while asking: other requests are not to wait for this one.
        let answer = ask();
        let mut failures = lock();
        let shut_for = match &answer {
            Err(Error::Status(429)) => Some(RATE_LIMITED_MS),
            Err(Error::Network(_) | Error::Status(403 | 500..=599)) => {
                failures.in_a_row += 1;
                (failures.in_a_row >= FAILURES).then_some(OUT_OF_REACH_MS)
            }
            _ => {
                *failures = Failures::default();
                None
            }
        };
        if let (Some(shut_for), Err(error)) = (shut_for, &answer) {
            failures.shut = Some((self.clock.now_ms() + shut_for, error.clone()));
        }
        answer
    }
}

impl Http for Gate {
    fn get(&self, request: &Request<'_>) -> Result<String, Error> {
        self.through(|| self.http.get(request))
    }

    fn get_raw(&self, request: &Request<'_>) -> Result<Answer, Error> {
        self.through(|| self.http.get_raw(request))
    }

    fn post_json(&self, request: &Request<'_>, body: &str) -> Result<Answer, Error> {
        self.through(|| self.http.post_json(request, body))
    }

    fn inherit(&self) -> Box<dyn Fn() + Send + Sync> {
        self.http.inherit()
    }
}

/// A way to the website that is never taken: what is asked through it is answered from what is
/// kept, as when the website fails.
pub(super) struct Unasked;

impl Unasked {
    fn refuse<T>() -> Result<T, Error> {
        Err(Error::Network("not asked".to_owned()))
    }
}

impl Http for Unasked {
    fn get(&self, _: &Request<'_>) -> Result<String, Error> {
        Self::refuse()
    }

    fn get_raw(&self, _: &Request<'_>) -> Result<Answer, Error> {
        Self::refuse()
    }

    fn post_json(&self, _: &Request<'_>, _: &str) -> Result<Answer, Error> {
        Self::refuse()
    }
}

/// One request, `parse`d. No key is sent or needed. It answers 403 to a request with no
/// `User-Agent` at all and any other value is accepted, so the transport's own is enough.
///
/// A failure that may pass is asked about once more, a pace later: the website says "the system is
/// busy" in the body of an HTTP 200, which the transport's own retry cannot see, and a chart of
/// `OTHERS` makes dozens of requests, any one of which would fail it. A rate limit is not asked
/// again.
fn ask<T>(
    http: &dyn Http,
    url: &str,
    parse: impl Fn(&str) -> Result<T, ProviderError>,
) -> Result<T, ProviderError> {
    let once = || {
        let body = http.fetch(
            DataSource::CryptoCap,
            &Request::get(url)
                .headers(&[("Accept", "application/json")])
                .retry(Retry::Never)
                .paced(PACE),
        )?;
        parse(&body)
    };
    match once() {
        Err(error) if error.is_transient() && !error.is_rate_limited() => once(),
        answer => answer,
    }
}

/// The readings of `window`.
pub(super) fn fetch_window(
    http: &dyn Http,
    interval: Interval,
    window: &Window,
) -> Result<Vec<Reading>, ProviderError> {
    ask(http, &url(interval, window), parse::readings)
}

/// One coin's market caps in `window`. `interval` is one coins have points at (an hour or a day).
pub(super) fn fetch_coin_window(
    http: &dyn Http,
    id: u64,
    interval: Interval,
    window: &Window,
) -> Result<Vec<CoinCap>, ProviderError> {
    ask(http, &coin_url(id, interval, window), parse::coin_caps)
}

/// CoinMarketCap's listing of coins by market cap, which the website's own table is made of:
/// the 200 of the greatest (TradingView counts 125, and some listed coins have no cap, so
/// there is room); some 290 KB.
const LISTING_URL: &str = "https://api.coinmarketcap.com/data-api/v3/cryptocurrency/listing?start=1&limit=200&sortBy=market_cap&sortType=desc&convert=USD&cryptoType=all&tagType=all&audited=false";

/// The coins of the listing with their caps.
pub(super) fn fetch_listing(http: &dyn Http) -> Result<parse::Listing, ProviderError> {
    ask(http, LISTING_URL, parse::listing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;
    use std::time::Duration;

    fn ask(gate: &Gate) -> Result<String, Error> {
        gate.get(&Request::get("https://site/a"))
    }

    #[test]
    fn a_gate_shuts_after_failures_in_a_row_and_opens_again() {
        let rig = Rig::new();
        let gate = Gate::new(rig.http.clone(), rig.clock.clone());
        // One short of shutting, then an answer: the count starts over.
        for _ in 1..FAILURES {
            rig.http.on_raw("/a", 503, "", &[]);
        }
        rig.http.on("/a", "up");
        for _ in 0..FAILURES {
            let _ = ask(&gate);
        }
        assert_eq!(rig.http.urls().len(), FAILURES as usize);
        // Unanswered until it shuts: the next is not sent.
        for _ in 0..=FAILURES {
            assert!(ask(&gate).is_err());
        }
        assert_eq!(rig.http.urls().len(), 2 * FAILURES as usize);
        // A while later it is asked again, and answers.
        rig.clock
            .advance(Duration::from_millis(OUT_OF_REACH_MS as u64));
        rig.http.on("/a", "back");
        assert_eq!(ask(&gate).as_deref(), Ok("back"));
    }

    #[test]
    fn a_rate_limit_shuts_the_gate_at_once() {
        let rig = Rig::new();
        let gate = Gate::new(rig.http.clone(), rig.clock.clone());
        rig.http.on_raw("/a", 429, "", &[]).on("/a", "up");
        assert_eq!(ask(&gate), Err(Error::Status(429)));
        assert_eq!(ask(&gate), Err(Error::Status(429)));
        assert_eq!(rig.http.urls().len(), 1);
        rig.clock
            .advance(Duration::from_millis(RATE_LIMITED_MS as u64));
        assert_eq!(ask(&gate).as_deref(), Ok("up"));
    }
}
