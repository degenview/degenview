//! cTrader Open API environments and credentials.

use serde::{Deserialize, Serialize};

/// Which of cTrader Open API's two environments an account and its access belong to.
/// Live accounts connect to `live.ctraderapi.com:5036`; demo accounts connect to
/// `demo.ctraderapi.com:5036`.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CTraderEnvironment {
    /// Funded live cTrader accounts.
    #[default]
    Live,
    /// Free demo cTrader accounts.
    Demo,
}

impl CTraderEnvironment {
    pub const ALL: [Self; 2] = [Self::Live, Self::Demo];

    /// Whether this environment maps to `isLive = true` in `ProtoOACtidTraderAccount`.
    pub const fn is_live(self) -> bool {
        matches!(self, Self::Live)
    }

    /// The environment written as `live` or `demo`, in any case.
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "live" => Some(Self::Live),
            "demo" => Some(Self::Demo),
            _ => None,
        }
    }
}

/// The cTrader Open API credentials and optional target account for one connection.
/// Secrets (`client_secret`, `access_token`, `refresh_token`) are omitted from `Debug` output.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct CTraderCredentials {
    pub client_id: String,
    pub client_secret: String,
    pub access_token: String,
    pub refresh_token: String,
    /// Optional numeric `ctidTraderAccountId` or `traderLogin`. When empty, the first account on
    /// the cTID matching [`Self::environment`] is selected automatically.
    pub account_id: String,
    pub environment: CTraderEnvironment,
}

impl CTraderCredentials {
    /// Whether the credentials hold the required fields to connect (`client_id`, `client_secret`,
    /// and either `access_token` or `refresh_token`).
    pub fn is_configured(&self) -> bool {
        !self.client_id.trim().is_empty()
            && !self.client_secret.trim().is_empty()
            && (!self.access_token.trim().is_empty() || !self.refresh_token.trim().is_empty())
    }

    /// The credentials without stray whitespace around pasted identifiers or tokens.
    pub fn trimmed(&self) -> Self {
        Self {
            client_id: self.client_id.trim().to_owned(),
            client_secret: self.client_secret.trim().to_owned(),
            access_token: self.access_token.trim().to_owned(),
            refresh_token: self.refresh_token.trim().to_owned(),
            account_id: self.account_id.trim().to_owned(),
            environment: self.environment,
        }
    }
}

impl std::fmt::Debug for CTraderCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CTraderCredentials")
            .field("client_id", &self.client_id)
            .field("client_secret", &"<redacted>")
            .field("access_token", &"<redacted>")
            .field("refresh_token", &"<redacted>")
            .field("account_id", &self.account_id)
            .field("environment", &self.environment)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_environment_is_written_live_or_demo() {
        assert_eq!(
            CTraderEnvironment::parse(" Demo "),
            Some(CTraderEnvironment::Demo)
        );
        assert_eq!(
            CTraderEnvironment::parse("LIVE"),
            Some(CTraderEnvironment::Live)
        );
        assert_eq!(CTraderEnvironment::parse("practice"), None);
        assert_eq!(CTraderEnvironment::parse(""), None);
    }

    #[test]
    fn credentials_trim_and_require_app_and_token() {
        let missing_token = CTraderCredentials {
            client_id: " cid ".into(),
            client_secret: " sec ".into(),
            ..CTraderCredentials::default()
        };
        assert!(!missing_token.is_configured());

        let with_refresh = CTraderCredentials {
            client_id: " cid ".into(),
            client_secret: " sec ".into(),
            refresh_token: " ref\n".into(),
            account_id: " 12345 ".into(),
            environment: CTraderEnvironment::Demo,
            ..CTraderCredentials::default()
        };
        assert!(with_refresh.is_configured());
        assert_eq!(
            with_refresh.trimmed(),
            CTraderCredentials {
                client_id: "cid".into(),
                client_secret: "sec".into(),
                access_token: String::new(),
                refresh_token: "ref".into(),
                account_id: "12345".into(),
                environment: CTraderEnvironment::Demo,
            }
        );
    }

    #[test]
    fn debug_redacts_secrets() {
        let login = CTraderCredentials {
            client_id: "app-1".into(),
            client_secret: "s3cr3t-app".into(),
            access_token: "s3cr3t-access".into(),
            refresh_token: "s3cr3t-refresh".into(),
            account_id: "98765".into(),
            environment: CTraderEnvironment::Demo,
        };
        let printed = format!("{login:?} {login:#?}");
        assert!(!printed.contains("s3cr3t-app"), "{printed}");
        assert!(!printed.contains("s3cr3t-access"), "{printed}");
        assert!(!printed.contains("s3cr3t-refresh"), "{printed}");
        assert!(printed.contains("app-1"));
        assert!(printed.contains("98765"));
    }
}
