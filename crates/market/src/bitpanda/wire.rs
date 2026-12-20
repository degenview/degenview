//! What Fusion answers to and in, whatever the request: the key, the host and what the HTTP
//! statuses mean.

use super::Bitpanda;
use crate::error::{ErrorKind, ProviderError, Statuses};
use crate::ports::http::{Http, Request, Retry};
use degenview_market_core::DataSource;
use std::sync::Arc;

const BASE_URL: &str = "https://api.fusion.bitpanda.com/v1";

/// A request that names a market (candles, tickers).
pub(super) const MARKET_STATUSES: Statuses = &[
    (400, ErrorKind::UnknownSymbol),
    (401, ErrorKind::Unauthorized),
    (403, ErrorKind::Unauthorized),
    (404, ErrorKind::UnknownSymbol),
];

/// A request that names none (the market and asset lists).
pub(super) const LIST_STATUSES: Statuses = &[
    (401, ErrorKind::Unauthorized),
    (403, ErrorKind::Unauthorized),
];

/// Fusion's API over the venue's `Http`. It is cheap to clone, so what outlives a call (the
/// day-ago prices a quote round has refreshed in the background) holds its own.
#[derive(Clone)]
pub(super) struct Api {
    http: Arc<dyn Http>,
}

impl Api {
    pub fn new(http: Arc<dyn Http>) -> Self {
        Self { http }
    }

    /// The answer to `path` (with its query), signed with `key`.
    pub fn get(
        &self,
        key: &str,
        path: &str,
        statuses: Statuses,
        retry: Retry,
    ) -> Result<String, ProviderError> {
        let url = format!("{BASE_URL}{path}");
        let headers = [("x-api-key", key)];
        let request = Request::get(&url)
            .headers(&headers)
            .statuses(statuses)
            .retry(retry);
        self.http.fetch(DataSource::Bitpanda, &request)
    }
}

impl Bitpanda {
    /// The saved key, looked up once per answer: what is fetched next is fetched with it.
    pub(super) fn key(&self) -> Result<String, ProviderError> {
        self.credentials.bitpanda().ok_or(ProviderError::new(
            DataSource::Bitpanda,
            ErrorKind::MissingKey,
        ))
    }
}

/// `id` (`BTC-EUR`) as it may go into an address: anything but letters, digits and the dash is
/// no market.
pub(super) fn code(id: &str) -> Result<&str, ProviderError> {
    let plain = id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    (plain && !id.is_empty())
        .then_some(id)
        .ok_or_else(|| ProviderError::new(DataSource::Bitpanda, ErrorKind::UnknownSymbol))
}
