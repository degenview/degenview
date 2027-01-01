//! Oanda: an account id and an access token, for its live or its practice host.

use super::credentials::{CredentialPair, CredentialsStore};
use crate::service::keychain::backend::{KeyBackend, Scope, default_backend};
use crate::service::keychain::environment::{Env, non_blank, process_env};
use degenview_market_core::market::oanda::{OandaCredentials, OandaEnvironment};
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

pub(super) const OANDA_ACCOUNT: &str = "credentials-v1";

pub const OANDA_ACCOUNT_ID_ENV: &str = "DEGENVIEW_OANDA_ACCOUNT_ID";
pub const OANDA_ACCESS_TOKEN_ENV: &str = "DEGENVIEW_OANDA_ACCESS_TOKEN";
/// `live` (the default) or `practice`.
pub const OANDA_ENVIRONMENT_ENV: &str = "DEGENVIEW_OANDA_ENVIRONMENT";

/// The Oanda item as the Keychain holds it: the shape older versions saved, which a login
/// decodes from and encodes to without the model knowing it.
#[derive(Deserialize, Serialize)]
pub struct OandaRecord {
    #[serde(rename = "accountId")]
    account_id: String,
    #[serde(rename = "accessToken")]
    access_token: String,
    /// Items saved before the choice existed were all sent to the live API.
    #[serde(default)]
    environment: OandaEnvironment,
}

impl CredentialPair for OandaCredentials {
    type Record = OandaRecord;

    fn record(&self) -> OandaRecord {
        OandaRecord {
            account_id: self.account_id.clone(),
            access_token: self.access_token.clone(),
            environment: self.environment,
        }
    }

    fn from_record(record: OandaRecord) -> Self {
        Self {
            account_id: record.account_id,
            access_token: record.access_token,
            environment: record.environment,
        }
    }

    fn fields(&self) -> (&str, &str) {
        (&self.account_id, &self.access_token)
    }

    fn trimmed(&self) -> Self {
        OandaCredentials::trimmed(self)
    }

    /// Account and token, on a host the environment names correctly (a misspelt one is refused
    /// rather than sent to the live host).
    fn from_env(env: &Env<'_>) -> Option<Self> {
        Some(Self {
            account_id: non_blank(env(OANDA_ACCOUNT_ID_ENV))?,
            access_token: non_blank(env(OANDA_ACCESS_TOKEN_ENV))?,
            environment: match non_blank(env(OANDA_ENVIRONMENT_ENV)) {
                Some(name) => OandaEnvironment::parse(&name)?,
                None => OandaEnvironment::default(),
            },
        })
    }
}

pub(super) const OANDA_SHARED: Scope = Scope {
    service: "es.nico.degenview.oanda",
    shared_group: true,
};

pub type OandaCredentialsStore = CredentialsStore<OandaCredentials>;

impl OandaCredentialsStore {
    pub fn with_backend(backend: Box<dyn KeyBackend>) -> Self {
        Self::new(backend, OANDA_SHARED, OANDA_ACCOUNT, None)
    }

    pub fn shared() -> &'static Self {
        static STORE: OnceLock<OandaCredentialsStore> = OnceLock::new();
        STORE.get_or_init(|| Self::with_backend(default_backend()))
    }
}

/// Whether Oanda credentials are saved, for anything that only needs to know (a chart picker,
/// the MCP server). Like [`alpaca_configured`](super::alpaca_configured): attributes only, never a
/// prompt.
pub fn oanda_configured() -> bool {
    OandaCredentialsStore::shared().is_configured()
}

/// The Oanda login to send: what the user saved in Settings, else the environment.
pub fn oanda_credentials_with(
    store: &OandaCredentialsStore,
    env: &Env<'_>,
) -> Option<OandaCredentials> {
    store.saved_or_env(env)
}

pub fn oanda_credentials() -> Option<OandaCredentials> {
    oanda_credentials_with(OandaCredentialsStore::shared(), &process_env)
}
