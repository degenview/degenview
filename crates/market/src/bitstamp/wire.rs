//! What Bitstamp answers in, whatever the request: a market it does not list is an HTTP 404 with
//! no body.

use super::Bitstamp;
use crate::error::{ErrorKind, ProviderError, Statuses};
use crate::ports::http::Request;
use degenview_market_core::DataSource;

impl Bitstamp {
    /// A request, with Bitstamp's refusals told apart from a network failure: its statuses mean
    /// what `statuses` says.
    pub(super) fn get(&self, url: &str, statuses: Statuses) -> Result<String, ProviderError> {
        self.http
            .fetch(DataSource::Bitstamp, &Request::get(url).statuses(statuses))
    }
}

/// What the statuses of a request that names a market mean (candles): a 404 names a market it does
/// not list, a 403 an address it has shut out.
pub(super) const MARKET_STATUSES: Statuses =
    &[(404, ErrorKind::UnknownSymbol), (403, ErrorKind::Blocked)];

/// The same for a request that names none (the market list, every ticker).
pub(super) const LIST_STATUSES: Statuses = &[(403, ErrorKind::Blocked)];
