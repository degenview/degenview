//! The request for one window of the global-metrics history.

use super::interval::{Interval, Window};
use super::{PACE, parse};
use crate::error::{ErrorKind, ProviderError};
use crate::ports::clock::Clock;
use crate::ports::http::{Error, Http, Request, Retry};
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

/// The website, shut for a while once it stops serving: no answer, a refusal or a server's error
/// several times in a row, or once a rate limit, however it says so (an HTTP status or the status
/// in the body of an HTTP 200). An index is made of up to a hundred windows, asked for a second
/// apart, each with what is kept to fall back on: offline, trying them all one by one kept a
/// watchlist blank for minutes.
#[derive(Clone)]
pub(super) struct Site {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    failures: Arc<Mutex<Failures>>,
    /// Nothing is asked: what is kept answers, as when the website fails.
    closed: bool,
}

#[derive(Default)]
struct Failures {
    in_a_row: u32,
    /// Until when no request is made, and why.
    shut: Option<(i64, ProviderError)>,
}

impl Site {
    pub(super) fn new(http: Arc<dyn Http>, clock: Arc<dyn Clock>) -> Self {
        Self {
            http,
            clock,
            failures: Arc::default(),
            closed: false,
        }
    }

    /// The same website, never asked.
    pub(super) fn closed(&self) -> Self {
        Self {
            closed: true,
            ..self.clone()
        }
    }

    pub(super) fn is_closed(&self) -> bool {
        self.closed
    }

    /// One try, unless the website is shut, counted towards shutting it.
    fn once<T>(
        &self,
        ask: impl FnOnce(&dyn Http) -> Result<T, ProviderError>,
    ) -> Result<T, ProviderError> {
        if self.closed {
            return Err(ProviderError::new(DataSource::CryptoCap, ErrorKind::NoData));
        }
        let lock = || self.failures.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((until, error)) = &lock().shut
            && self.clock.now_ms() < *until
        {
            return Err(error.clone());
        }
        // Not held while asking: other requests are not to wait for this one.
        let answer = ask(&*self.http);
        let mut failures = lock();
        let shut_for = match &answer {
            Err(error) if error.is_rate_limited() => Some(RATE_LIMITED_MS),
            Err(error)
                if error.is_transient()
                    || *error == ProviderError::http(DataSource::CryptoCap, Error::Status(403)) =>
            {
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

/// One request, `parse`d. No key is sent or needed. It answers 403 to a request with no
/// `User-Agent` at all and any other value is accepted, so the transport's own is enough.
///
/// A failure that may pass is asked about once more, a pace later: the website says "the system is
/// busy" in the body of an HTTP 200, which the transport's own retry cannot see, and a chart of
/// `OTHERS` makes dozens of requests, any one of which would fail it. A rate limit is not asked
/// again.
fn ask<T>(
    site: &Site,
    url: &str,
    extra: &[(&str, &str)],
    parse: impl Fn(&str) -> Result<T, ProviderError>,
) -> Result<T, ProviderError> {
    let headers: Vec<(&str, &str)> = [("Accept", "application/json")]
        .into_iter()
        .chain(extra.iter().copied())
        .collect();
    let once = || {
        site.once(|http| {
            let body = http.fetch(
                DataSource::CryptoCap,
                &Request::get(url)
                    .headers(&headers)
                    .retry(Retry::Never)
                    .paced(PACE),
            )?;
            parse(&body)
        })
    };
    match once() {
        Err(error) if error.is_transient() && !error.is_rate_limited() => once(),
        answer => answer,
    }
}

/// The readings of `window`.
pub(super) fn fetch_window(
    site: &Site,
    interval: Interval,
    window: &Window,
) -> Result<Vec<Reading>, ProviderError> {
    whole(site, &url(interval, window), parse::readings, |answer| {
        interval.holed(answer.iter().map(|reading| reading.time_ms))
    })
}

/// [`ask`], and once more uncompressed where the answer is `holed`, keeping the longer of the two:
/// the website's CDN holds the compressed answer and the plain one apart.
fn whole<T>(
    site: &Site,
    url: &str,
    parse: impl Fn(&str) -> Result<Vec<T>, ProviderError>,
    holed: impl Fn(&[T]) -> bool,
) -> Result<Vec<T>, ProviderError> {
    let answer = ask(site, url, &[], &parse)?;
    if !holed(&answer) {
        return Ok(answer);
    }
    match ask(site, url, &[("Accept-Encoding", "identity")], &parse) {
        Ok(plain) if plain.len() > answer.len() => Ok(plain),
        _ => Ok(answer),
    }
}

/// One coin's market caps in `window`. `interval` is one coins have points at (an hour or a day).
pub(super) fn fetch_coin_window(
    site: &Site,
    id: u64,
    interval: Interval,
    window: &Window,
) -> Result<Vec<CoinCap>, ProviderError> {
    let url = coin_url(id, interval, window);
    whole(site, &url, parse::coin_caps, |answer| {
        interval.coin_holed(answer.iter().map(|cap| cap.time_ms))
    })
}

/// CoinMarketCap's listing of coins by market cap, which the website's own table is made of:
/// the 200 of the greatest (TradingView counts 125, and some listed coins have no cap, so
/// there is room); some 290 KB.
const LISTING_URL: &str = "https://api.coinmarketcap.com/data-api/v3/cryptocurrency/listing?start=1&limit=200&sortBy=market_cap&sortType=desc&convert=USD&cryptoType=all&tagType=all&audited=false";

/// The coins of the listing with their caps.
pub(super) fn fetch_listing(site: &Site) -> Result<parse::Listing, ProviderError> {
    ask(site, LISTING_URL, &[], parse::listing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;
    use std::time::Duration;

    fn get(site: &Site) -> Result<String, ProviderError> {
        site.once(|http| http.fetch(DataSource::CryptoCap, &Request::get("https://site/a")))
    }

    #[test]
    fn a_site_is_shut_after_failures_in_a_row_and_opens_again() {
        let rig = Rig::new();
        let site = Site::new(rig.http.clone(), rig.clock.clone());
        // One short of shutting, then an answer: the count starts over.
        for _ in 1..FAILURES {
            rig.http.on_raw("/a", 503, "", &[]);
        }
        rig.http.on("/a", "up");
        for _ in 0..FAILURES {
            let _ = get(&site);
        }
        assert_eq!(rig.http.urls().len(), FAILURES as usize);
        // Unanswered until it shuts: the next is not sent.
        for _ in 0..=FAILURES {
            assert!(get(&site).is_err());
        }
        assert_eq!(rig.http.urls().len(), 2 * FAILURES as usize);
        // A while later it is asked again, and answers.
        rig.clock
            .advance(Duration::from_millis(OUT_OF_REACH_MS as u64));
        rig.http.on("/a", "back");
        assert_eq!(get(&site).ok().as_deref(), Some("back"));
    }

    #[test]
    fn a_rate_limit_said_in_a_body_shuts_the_site_at_once() {
        let rig = Rig::new();
        let site = Site::new(rig.http.clone(), rig.clock.clone());
        rig.http
            .on("listing?", r#"{"status":{"error_code":"429"}}"#);
        assert!(fetch_listing(&site).is_err_and(|error| error.is_rate_limited()));
        assert!(fetch_listing(&site).is_err_and(|error| error.is_rate_limited()));
        assert_eq!(rig.http.urls().len(), 1);
        rig.clock
            .advance(Duration::from_millis(RATE_LIMITED_MS as u64));
        assert!(fetch_listing(&site).is_err());
        assert!(rig.http.urls().len() > 1);
    }
}
