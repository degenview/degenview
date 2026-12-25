//! The request for one window of the global-metrics history.

use super::interval::{Interval, Window};
use super::{PACE, parse};
use crate::error::ProviderError;
use crate::ports::http::{Http, Request, Retry};
use degenview_market_core::DataSource;
use degenview_market_core::market::crypto_cap::{CoinCap, Reading};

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
