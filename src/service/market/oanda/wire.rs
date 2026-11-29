//! What Oanda answers to and in, whatever the request: the login, the host of its environment, and
//! what the HTTP statuses of a request for instruments and of one for the account mean.

use super::Oanda;
use crate::model::DataSource;
use crate::model::market::oanda::{OandaCredentials, OandaEnvironment};
use crate::service::market::error::ProviderError;
use crate::service::market::error::{ErrorKind, Statuses};
use crate::service::market::ports::http::Retry;
use crate::service::market::ports::http::{Http, Request};
use std::sync::Arc;

/// What the statuses of a request that names instruments mean at Oanda (candles, pricing): a 400
/// names an instrument it does not know, a 401 or 403 refuses the access token.
pub(in crate::service::market) const MARKET_STATUSES: Statuses = &[
    (400, ErrorKind::UnknownSymbol),
    (401, ErrorKind::Unauthorized),
    (403, ErrorKind::Unauthorized),
];

/// A request about the account (its instrument list, Test Connection): a 401 or 403 refuses the
/// access token, and a 400 is a malformed account id, which no instrument is to blame for.
const ACCOUNT_STATUSES: Statuses = &[
    (401, ErrorKind::Unauthorized),
    (403, ErrorKind::Unauthorized),
];

impl Oanda {
    /// The saved login, once per answer: what is fetched next is fetched with it.
    pub(super) fn login(&self) -> Result<OandaCredentials, ProviderError> {
        self.credentials
            .oanda()
            .ok_or(ProviderError::new(DataSource::Oanda, ErrorKind::MissingKey))
    }
}

/// The v3 API of an environment.
fn base_url(environment: OandaEnvironment) -> &'static str {
    match environment {
        OandaEnvironment::Live => "https://api-fxtrade.oanda.com/v3",
        OandaEnvironment::Practice => "https://api-fxpractice.oanda.com/v3",
    }
}

/// A v3 request of a login: the URL on its environment's host and the `Authorization` header
/// that signs it in. The two are only ever built together, since a token is refused anywhere
/// but on its own environment's host.
pub(in crate::service::market) struct ApiRequest {
    pub url: String,
    pub authorization: String,
}

pub(in crate::service::market) fn api_request(login: &OandaCredentials, path: &str) -> ApiRequest {
    ApiRequest {
        url: format!("{}{path}", base_url(login.environment)),
        authorization: format!("Bearer {}", login.access_token),
    }
}

/// Oanda's v3 API over the venue's `Http`. It is cheap to clone, so what outlives a call (the
/// day-ago prices a quote round has refreshed in the background) holds its own.
#[derive(Clone)]
pub(super) struct Api {
    http: Arc<dyn Http>,
}

impl Api {
    pub(super) fn new(http: Arc<dyn Http>) -> Self {
        Self { http }
    }

    pub(super) fn send(
        &self,
        request: &ApiRequest,
        statuses: Statuses,
        retry: Retry,
    ) -> Result<String, ProviderError> {
        self.http.fetch(
            DataSource::Oanda,
            &Request::get(&request.url)
                .headers(&[("Authorization", request.authorization.as_str())])
                .retry(retry)
                .statuses(statuses),
        )
    }

    /// A request about the account: its instrument list.
    pub(super) fn get_account(
        &self,
        login: &OandaCredentials,
        path: &str,
        retry: Retry,
    ) -> Result<String, ProviderError> {
        self.send(&api_request(login, path), ACCOUNT_STATUSES, retry)
    }
}

/// The account's instrument list, which is what search needs.
pub(super) fn instruments_path(account_id: &str) -> String {
    format!("/accounts/{account_id}/instruments")
}

impl Oanda {
    /// Settings ▸ Oanda ▸ Test Connection: the account's instrument list, asked for with the given
    /// login (the one typed on the page, saved or not), which is what Oanda charts need it for.
    pub fn test_connection(&self, login: &OandaCredentials) -> Result<(), ProviderError> {
        let login = login.trimmed();
        self.api
            .get_account(&login, &instruments_path(&login.account_id), Retry::Never)
            .map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::market::oanda::tests::venue;
    use crate::service::market::ports::fakes::Rig;

    #[test]
    fn a_login_is_only_sent_to_the_host_of_its_own_environment() {
        for (environment, host) in [
            (
                OandaEnvironment::Live,
                "https://api-fxtrade.oanda.com/v3/accounts/101-001/instruments",
            ),
            (
                OandaEnvironment::Practice,
                "https://api-fxpractice.oanda.com/v3/accounts/101-001/instruments",
            ),
        ] {
            let login = OandaCredentials {
                account_id: "101-001".into(),
                access_token: "tok".into(),
                environment,
            };
            let request = api_request(&login, &instruments_path(&login.account_id));
            assert_eq!(request.url, host);
            assert_eq!(request.authorization, "Bearer tok");
        }
    }

    #[test]
    fn a_connection_test_sends_the_login_it_is_given_trimmed_and_asks_once() {
        let rig = Rig::new();
        rig.http
            .on("/accounts/101-001/instruments", r#"{"instruments":[]}"#);
        let pasted = OandaCredentials {
            account_id: " 101-001 ".into(),
            access_token: " tok\n".into(),
            environment: OandaEnvironment::Practice,
        };
        venue(&rig).test_connection(&pasted).expect("a connection");
        let sent = rig.http.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(
            sent[0].url,
            "https://api-fxpractice.oanda.com/v3/accounts/101-001/instruments"
        );
        assert_eq!(
            sent[0].headers,
            [("Authorization".to_owned(), "Bearer tok".to_owned())]
        );
        assert_eq!(sent[0].retry, Retry::Never);
        assert_eq!(rig.credentials.oanda_lookups(), 0);
    }

    #[test]
    fn a_400_names_an_unknown_instrument_only_where_one_was_asked_for() {
        use crate::service::market::ports::http::Error;
        let kind = |statuses, code| {
            ProviderError::http_with(DataSource::Oanda, statuses, Error::Status(code)).kind
        };
        assert_eq!(kind(MARKET_STATUSES, 400), ErrorKind::UnknownSymbol);
        // A mistyped account id in Test Connection, or the instrument list, names no instrument.
        assert_eq!(
            kind(ACCOUNT_STATUSES, 400),
            ErrorKind::Transport(Error::Status(400))
        );
        for statuses in [MARKET_STATUSES, ACCOUNT_STATUSES] {
            assert_eq!(kind(statuses, 401), ErrorKind::Unauthorized);
            assert_eq!(kind(statuses, 403), ErrorKind::Unauthorized);
        }
    }
}
