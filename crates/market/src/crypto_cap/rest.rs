//! The request for one window of the global-metrics history.

use super::interval::{Interval, Window};
use super::{PACE, parse};
use crate::error::ProviderError;
use crate::ports::http::{Http, Request, Retry};
use degenview_market_core::DataSource;
use degenview_market_core::market::crypto_cap::Reading;

const URL: &str = "https://api.coinmarketcap.com/data-api/v3/global-metrics/quotes/historical";

pub(super) fn url(interval: Interval, window: &Window) -> String {
    let (from, to) = window.query_seconds();
    format!(
        "{URL}?format=chart_altcoin&interval={}&timeStart={from}&timeEnd={to}",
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
