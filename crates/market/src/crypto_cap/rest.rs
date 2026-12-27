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

/// How many tries in a row go unanswered before the site is taken to be out of reach: three
/// requests, each asked twice. One window that cannot be had does not shut the others.
const UNANSWERED: u32 = 6;

/// How long no request is made to a site out of reach.
const OUT_OF_REACH_MS: i64 = 10_000;

/// The way to the website, shut for a while once it stops answering. An index is made of up to a
/// hundred windows, asked for a second apart, each with what is kept to fall back on: offline,
/// trying them all one by one kept a watchlist blank for minutes.
pub(super) struct Gate {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    unanswered: Mutex<Unanswered>,
}

#[derive(Default)]
struct Unanswered {
    in_a_row: u32,
    /// Until when no request is made, and why.
    shut: Option<(i64, Error)>,
}

impl Gate {
    pub(super) fn new(http: Arc<dyn Http>, clock: Arc<dyn Clock>) -> Self {
        Self {
            http,
            clock,
            unanswered: Mutex::default(),
        }
    }

    fn through<T>(&self, ask: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
        let lock = || {
            self.unanswered
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        if let Some((until, error)) = &lock().shut
            && self.clock.now_ms() < *until
        {
            return Err(error.clone());
        }
        // Not held while asking: other requests are not to wait for this one.
        let answer = ask();
        let mut unanswered = lock();
        match &answer {
            Err(error @ Error::Network(_)) => {
                unanswered.in_a_row += 1;
                if unanswered.in_a_row >= UNANSWERED {
                    let until = self.clock.now_ms() + OUT_OF_REACH_MS;
                    unanswered.shut = Some((until, error.clone()));
                }
            }
            _ => *unanswered = Unanswered::default(),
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
