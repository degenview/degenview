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

/// The readings of `window`. No key is sent or needed. It answers 403 to a request with no
/// `User-Agent` at all and any other value is accepted, so the transport's own is enough. The
/// caller owns backoff: a refused request is not asked again.
pub(super) fn fetch_window(
    http: &dyn Http,
    interval: Interval,
    window: &Window,
) -> Result<Vec<Reading>, ProviderError> {
    let url = url(interval, window);
    let body = http.fetch(
        DataSource::CryptoCap,
        &Request::get(&url)
            .headers(&[("Accept", "application/json")])
            .retry(Retry::Never)
            .paced(PACE),
    )?;
    parse::readings(&body)
}

/// One coin's market caps in `window`, on the same terms as [`fetch_window`]. `interval` is one
/// coins have points at (an hour or a day).
pub(super) fn fetch_coin_window(
    http: &dyn Http,
    id: u64,
    interval: Interval,
    window: &Window,
) -> Result<Vec<CoinCap>, ProviderError> {
    let url = coin_url(id, interval, window);
    let body = http.fetch(
        DataSource::CryptoCap,
        &Request::get(&url)
            .headers(&[("Accept", "application/json")])
            .retry(Retry::Never)
            .paced(PACE),
    )?;
    parse::coin_caps(&body)
}

/// CoinMarketCap's listing of coins by market cap, which the website's own table is made of:
/// the 200 of the greatest (TradingView counts 125, and some listed coins have no cap, so
/// there is room); some 290 KB.
const LISTING_URL: &str = "https://api.coinmarketcap.com/data-api/v3/cryptocurrency/listing?start=1&limit=200&sortBy=market_cap&sortType=desc&convert=USD&cryptoType=all&tagType=all&audited=false";

/// The coins of the listing with their caps, on the terms of [`fetch_window`].
pub(super) fn fetch_listing(http: &dyn Http) -> Result<parse::Listing, ProviderError> {
    let body = http.fetch(
        DataSource::CryptoCap,
        &Request::get(LISTING_URL)
            .headers(&[("Accept", "application/json")])
            .retry(Retry::Never)
            .paced(PACE),
    )?;
    parse::listing(&body)
}
