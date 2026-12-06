//! What Bitvavo answers in, whatever the request. A refusal is an HTTP 4xx with
//! `{"errorCode":…,"error":"…"}`; a market it does not list is a 400.

use super::Bitvavo;
use crate::error::{ErrorKind, ProviderError, Statuses};
use crate::ports::http::Request;
use degenview_market_core::DataSource;

impl Bitvavo {
    /// A request, with Bitvavo's refusals told apart from a network failure: its statuses mean
    /// what `statuses` says.
    pub(super) fn get(&self, url: &str, statuses: Statuses) -> Result<String, ProviderError> {
        self.http
            .fetch(DataSource::Bitvavo, &Request::get(url).statuses(statuses))
    }
}

/// What the statuses of a request that names a market mean (candles): a 400 names a market it does
/// not list, a 403 an address it has shut out.
pub(crate) const MARKET_STATUSES: Statuses =
    &[(400, ErrorKind::UnknownSymbol), (403, ErrorKind::Blocked)];

/// The same for a request that names none (the market list, every ticker): a 400 there says
/// nothing about any market.
pub(crate) const LIST_STATUSES: Statuses = &[(403, ErrorKind::Blocked)];
