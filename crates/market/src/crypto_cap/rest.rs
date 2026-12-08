//! The request for one window of the global-metrics history.

use super::interval::{Interval, Window};
use super::{PACE, parse};
use crate::error::ProviderError;
use crate::ports::http::{Http, Request, Retry};
use degenview_market_core::DataSource;
use degenview_market_core::market::crypto_cap::{Reading, TetherCap};

const URL: &str = "https://api.coinmarketcap.com/data-api/v3/global-metrics/quotes/historical";

pub(super) fn url(interval: Interval, window: &Window) -> String {
    let (from, to) = window.query_seconds();
    format!(
        "{URL}?format=chart_altcoin&interval={}&timeStart={from}&timeEnd={to}",
        interval.query()
    )
}

/// Tether's own history, which the same website serves by the coin's id (825) priced in dollars
/// (2781). It has hourly and daily points; asked for five minutes it answers an error.
const TETHER_URL: &str =
    "https://api.coinmarketcap.com/data-api/v3/cryptocurrency/historical?id=825&convertId=2781";

pub(super) fn tether_url(interval: Interval, window: &Window) -> String {
    let (from, to) = window.query_seconds();
    format!(
        "{TETHER_URL}&timeStart={from}&timeEnd={to}&interval={}",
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

/// Tether's market caps in `window`, on the same terms as [`fetch_window`]. `interval` is one
/// Tether has points at ([`Interval::tether`]).
pub(super) fn fetch_tether_window(
    http: &dyn Http,
    interval: Interval,
    window: &Window,
) -> Result<Vec<TetherCap>, ProviderError> {
    let url = tether_url(interval, window);
    let body = http.fetch(
        DataSource::CryptoCap,
        &Request::get(&url)
            .headers(&[("Accept", "application/json")])
            .retry(Retry::Never)
            .paced(PACE),
    )?;
    parse::tether_caps(&body)
}

/// CoinMarketCap's listing of coins by market cap, which the website's own table is made of:
/// the 200 of the greatest (TradingView counts 125, and some listed coins have no cap, so
/// there is room); some 290 KB.
const LISTING_URL: &str = "https://api.coinmarketcap.com/data-api/v3/cryptocurrency/listing?start=1&limit=200&sortBy=market_cap&sortType=desc&convert=USD&cryptoType=all&tagType=all&audited=false";

/// The whole market's cap as of the newest global reading. It is the figure the history ends on
/// (its `last_updated` is the newest reading's time), asked for in the same moment as the listing
/// so the two are as near in time as the website has them, and without depending on a window of
/// the history being fetched or kept.
const GLOBAL_LATEST_URL: &str =
    "https://api.coinmarketcap.com/data-api/v3/global-metrics/quotes/latest";

/// The coins of the listing with their caps, on the terms of [`fetch_window`].
pub(super) fn fetch_listing(http: &dyn Http) -> Result<Vec<(u64, f64)>, ProviderError> {
    let body = http.fetch(
        DataSource::CryptoCap,
        &Request::get(LISTING_URL)
            .headers(&[("Accept", "application/json")])
            .retry(Retry::Never)
            .paced(PACE),
    )?;
    parse::listing(&body)
}

/// The whole market's cap now, on the terms of [`fetch_window`].
pub(super) fn fetch_global_cap(http: &dyn Http) -> Result<f64, ProviderError> {
    let body = http.fetch(
        DataSource::CryptoCap,
        &Request::get(GLOBAL_LATEST_URL)
            .headers(&[("Accept", "application/json")])
            .retry(Retry::Never)
            .paced(PACE),
    )?;
    parse::global_cap(&body)
}
