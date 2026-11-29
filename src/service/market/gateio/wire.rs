//! What Gate.io answers in, whatever the request: what its HTTP statuses mean for a request that
//! names a market and for one that names none. Failures are HTTP 4xx with a JSON label; some
//! regions get 403.

use super::Gate;
use crate::model::DataSource;
use crate::service::market::error::ProviderError;
use crate::service::market::error::{ErrorKind, Statuses};
use crate::service::market::ports::http::Request;

impl Gate {
    /// A request, with Gate.io's refusals told apart from a network failure: its statuses mean
    /// what `statuses` says.
    pub(super) fn get(&self, url: &str, statuses: Statuses) -> Result<String, ProviderError> {
        self.http
            .fetch(DataSource::Gate, &Request::get(url).statuses(statuses))
    }
}

/// What the statuses of a request that names a market mean at Gate.io (candles): a 400 names a
/// market it does not list, a 403 refuses a country it does not serve or a client that asks too
/// often.
pub(in crate::service::market) const MARKET_STATUSES: Statuses =
    &[(400, ErrorKind::UnknownSymbol), (403, ErrorKind::Blocked)];

/// The same for a request that names none (the market list, every ticker): a 400 there says
/// nothing about any market.
pub(in crate::service::market) const LIST_STATUSES: Statuses = &[(403, ErrorKind::Blocked)];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::market::error::ErrorKind;

    #[test]
    fn a_400_names_an_unknown_market_only_where_one_was_asked_for() {
        use crate::service::market::ports::http::Error;
        let kind = |statuses, code| {
            ProviderError::http_with(DataSource::Gate, statuses, Error::Status(code)).kind
        };
        assert_eq!(kind(MARKET_STATUSES, 400), ErrorKind::UnknownSymbol);
        // The market list and the whole ticker name none.
        assert_eq!(
            kind(LIST_STATUSES, 400),
            ErrorKind::Transport(Error::Status(400))
        );
        for statuses in [MARKET_STATUSES, LIST_STATUSES] {
            assert_eq!(kind(statuses, 403), ErrorKind::Blocked);
        }
    }
}
