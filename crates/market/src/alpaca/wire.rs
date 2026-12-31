//! What Alpaca is asked with and answers in: the saved keys, and what the HTTP statuses of each
//! kind of request mean (bars of either feed, snapshots, the account).

use super::{Alpaca, BARS_URL};
use crate::error::{ErrorKind, ProviderError, Statuses};
use crate::ports::credentials::AlpacaAuth;
use crate::ports::http::{Request, Retry};
use degenview_market_core::DataSource;
use degenview_market_core::market::feed::AlpacaFeed;

impl Alpaca {
    /// [`Self::auth`] with the login stamp it was read under, taken first: one replaced while
    /// reading leaves the stamp behind, and what is learnt with it is not held.
    pub(super) fn signed_in(&self) -> Result<(AlpacaAuth, u64), ProviderError> {
        let stamp = self.credentials.alpaca_login_stamp();
        let auth = self.auth()?;
        if self.credentials.alpaca_login_stamp() == stamp {
            return Ok((auth, stamp));
        }
        // The stamp moved under the read: the first read of a saved login is what finds it.
        let stamp = self.credentials.alpaca_login_stamp();
        Ok((self.auth()?, stamp))
    }

    /// What signs a request: the saved sign-in, else the saved keys.
    pub(super) fn auth(&self) -> Result<AlpacaAuth, ProviderError> {
        self.credentials.alpaca().ok_or(ProviderError::new(
            DataSource::Alpaca,
            ErrorKind::MissingKey,
        ))
    }
}

/// What the statuses of a request that names symbols mean at Alpaca (IEX bars, snapshots): a 400
/// names a symbol it does not know, a 401 or 403 refuses the keys.
pub(crate) const MARKET_STATUSES: Statuses = &[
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
        AlpacaFeed::Sip | AlpacaFeed::Boats => SIP_STATUSES,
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
    /// Settings ▸ Market Data ▸ Alpaca ▸ Test Connection: one bar of one stock, asked for with the given login
    /// (the keys typed in the fields, saved or not, or the sign-in), which is what stock charts
    /// need it for.
    pub fn test_connection(&self, auth: &AlpacaAuth) -> Result<(), ProviderError> {
        let url = format!("{BARS_URL}/AAPL/bars?timeframe=1Day&limit=1&feed=iex");
        self.http
            .fetch(
                DataSource::Alpaca,
                &Request::get(&url)
                    .headers(&auth.headers())
                    .retry(Retry::Never)
                    .statuses(ACCOUNT_STATUSES),
            )
            .map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alpaca::tests::{DAYS, KEY_HEADERS, headers_of};
    use crate::error::ErrorKind;
    use crate::ports::fakes::Rig;
    use crate::ports::http;

    #[test]
    fn a_connection_test_sends_the_keys_it_is_given_trimmed_and_asks_once() {
        let rig = Rig::new();
        rig.http.on("/AAPL/bars?", DAYS);
        Alpaca::new(&rig.context())
            .test_connection(&AlpacaAuth::keys(" key-id ", " secret\n"))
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

    #[test]
    fn a_connection_test_with_a_sign_in_sends_the_token_alone() {
        let rig = Rig::new();
        rig.http.on("/AAPL/bars?", DAYS);
        Alpaca::new(&rig.context())
            .test_connection(&AlpacaAuth::token(" the-token\n"))
            .expect("a connection");
        assert_eq!(
            headers_of(&rig.http.sent()[0]),
            [("Authorization", "Bearer the-token")]
        );
    }

    #[test]
    fn the_headers_of_a_login_are_its_keys_or_its_token_and_never_printed() {
        let keys = AlpacaAuth::keys("id", "secret");
        assert_eq!(
            keys.headers(),
            [("APCA-API-KEY-ID", "id"), ("APCA-API-SECRET-KEY", "secret")]
        );
        let token = AlpacaAuth::token("abc");
        assert_eq!(token.headers(), [("Authorization", "Bearer abc")]);
        for login in [keys, token] {
            let printed = format!("{login:?}");
            assert!(
                !printed.contains("secret") && !printed.contains("abc"),
                "{printed}"
            );
        }
    }

    fn status_means(statuses: Statuses, code: u16) -> ErrorKind {
        use crate::ports::http::Error;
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
            ErrorKind::Transport(crate::ports::http::Error::Status(400))
        );
    }
}
