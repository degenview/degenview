//! What Alpaca is asked with and answers in: the saved keys, and what the HTTP statuses of each
//! kind of request mean (bars of either feed, snapshots, the account).

use super::{Alpaca, BARS_URL};
use crate::model::DataSource;
use crate::model::market::feed::AlpacaFeed;
use crate::service::market::error::ProviderError;
use crate::service::market::error::{ErrorKind, Statuses};
use crate::service::market::ports::http::Request;
use crate::service::market::ports::http::Retry;

impl Alpaca {
    /// The saved key id and secret.
    pub(super) fn keys(&self) -> Result<(String, String), ProviderError> {
        self.credentials.alpaca().ok_or(ProviderError::new(
            DataSource::Alpaca,
            ErrorKind::MissingKey,
        ))
    }
}

/// What the statuses of a request that names symbols mean at Alpaca (IEX bars, snapshots): a 400
/// names a symbol it does not know, a 401 or 403 refuses the keys.
pub(in crate::service::market) const MARKET_STATUSES: Statuses = &[
    (400, ErrorKind::UnknownSymbol),
    (401, ErrorKind::Unauthorized),
    (403, ErrorKind::Unauthorized),
];

/// The same for bars of the SIP feed, where a 403 is not the keys: the keys are fine and the Basic
/// plan does not include data that recent (see `bars_window`).
const SIP_STATUSES: Statuses = &[
    (400, ErrorKind::UnknownSymbol),
    (401, ErrorKind::Unauthorized),
    (403, ErrorKind::NotInPlan),
];

/// What the statuses of a bars request mean: they depend on the feed it asks for.
pub(super) fn bars_statuses(feed: AlpacaFeed) -> Statuses {
    match feed {
        AlpacaFeed::Sip => SIP_STATUSES,
        AlpacaFeed::Iex => MARKET_STATUSES,
    }
}

/// A request that names no symbol (the asset list, Test Connection): a 401 or 403 refuses the keys
/// and a 400 says nothing about any market.
pub(super) const ACCOUNT_STATUSES: Statuses = &[
    (401, ErrorKind::Unauthorized),
    (403, ErrorKind::Unauthorized),
];

impl Alpaca {
    /// Settings ▸ Alpaca ▸ Test Connection: one bar of one stock, asked for with the given keys
    /// (the ones typed in the fields, saved or not), which is what stock charts need the keys for.
    pub fn test_connection(&self, key_id: &str, secret_key: &str) -> Result<(), ProviderError> {
        let url = format!("{BARS_URL}/AAPL/bars?timeframe=1Day&limit=1&feed=iex");
        self.http
            .fetch(
                DataSource::Alpaca,
                &Request::get(&url)
                    .headers(&[
                        ("APCA-API-KEY-ID", key_id.trim()),
                        ("APCA-API-SECRET-KEY", secret_key.trim()),
                    ])
                    .retry(Retry::Never)
                    .statuses(ACCOUNT_STATUSES),
            )
            .map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::market::alpaca::tests::{DAYS, KEY_HEADERS, headers_of};
    use crate::service::market::error::ErrorKind;
    use crate::service::market::ports::fakes::Rig;
    use crate::service::market::ports::http;

    #[test]
    fn a_connection_test_sends_the_keys_it_is_given_trimmed_and_asks_once() {
        let rig = Rig::new();
        rig.http.on("/AAPL/bars?", DAYS);
        Alpaca::new(&rig.context())
            .test_connection(" key-id ", " secret\n")
            .expect("a connection");
        let sent = rig.http.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(
            sent[0].url,
            "https://data.alpaca.markets/v2/stocks/AAPL/bars?timeframe=1Day&limit=1&feed=iex"
        );
        assert_eq!(headers_of(&sent[0]), KEY_HEADERS);
        assert_eq!(sent[0].retry, http::Retry::Never);
        assert_eq!(rig.credentials.alpaca_lookups(), 0);
    }

    fn status_means(statuses: Statuses, code: u16) -> ErrorKind {
        use crate::service::market::ports::http::Error;
        ProviderError::http_with(DataSource::Alpaca, statuses, Error::Status(code)).kind
    }

    #[test]
    fn a_403_is_the_plan_for_sip_bars_and_the_keys_everywhere_else() {
        // Basic refuses data that recent with a key that is fine.
        assert_eq!(
            status_means(bars_statuses(AlpacaFeed::Sip), 403),
            ErrorKind::NotInPlan
        );
        for statuses in [
            bars_statuses(AlpacaFeed::Iex),
            MARKET_STATUSES,
            ACCOUNT_STATUSES,
        ] {
            assert_eq!(status_means(statuses, 403), ErrorKind::Unauthorized);
            assert_eq!(status_means(statuses, 401), ErrorKind::Unauthorized);
        }
        assert_eq!(
            status_means(bars_statuses(AlpacaFeed::Sip), 401),
            ErrorKind::Unauthorized
        );
    }

    #[test]
    fn a_400_names_an_unknown_symbol_only_where_one_was_asked_for() {
        for feed in [AlpacaFeed::Iex, AlpacaFeed::Sip] {
            assert_eq!(
                status_means(bars_statuses(feed), 400),
                ErrorKind::UnknownSymbol
            );
        }
        assert_eq!(status_means(MARKET_STATUSES, 400), ErrorKind::UnknownSymbol);
        // The asset list and Test Connection name none.
        assert_eq!(
            status_means(ACCOUNT_STATUSES, 400),
            ErrorKind::Transport(crate::service::market::ports::http::Error::Status(400))
        );
    }
}
