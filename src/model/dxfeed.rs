//! What the user set up for dxFeed: the public demo, an account or a tastytrade sign-in, and
//! whether it is on. Tokens and secrets are in the system's password storage, never here.

use crate::model::custom::Secret;
use degenview_data::rest::RestError;
use degenview_data::stream::StreamSettings;
use serde::{Deserialize, Serialize};

/// dxFeed's public demo: about fifteen minutes late, no sign-in.
pub const DEMO_ADDRESS: &str = "wss://demo.dxfeed.com/market-data/dxlink-ws";

/// Whose data is read.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum Access {
    /// The public demo.
    #[default]
    Demo,
    /// The user's own dxFeed account: an address and a token typed in.
    Account,
    /// A tastytrade account: the app fetches the address and a token, and renews them.
    Tastytrade,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(from = "Saved")]
pub struct Settings {
    pub enabled: bool,
    pub access: Access,
    /// The account's WebSocket address, from its welcome letter.
    pub address: String,
    /// The host the saved token was typed for; empty when none was saved.
    pub token_host: String,
    /// Whether tastytrade credentials were saved.
    pub tastytrade_saved: bool,
}

/// [`Settings`] as saved, also by the builds that only knew "demo or account".
#[derive(Default, Deserialize)]
#[serde(default)]
struct Saved {
    enabled: bool,
    access: Option<Access>,
    account: bool,
    address: String,
    token_host: String,
    tastytrade_saved: bool,
}

impl From<Saved> for Settings {
    fn from(saved: Saved) -> Self {
        let older = if saved.account {
            Access::Account
        } else {
            Access::Demo
        };
        Self {
            enabled: saved.enabled,
            access: saved.access.unwrap_or(older),
            address: saved.address,
            token_host: saved.token_host,
            tastytrade_saved: saved.tastytrade_saved,
        }
    }
}

/// What tastytrade gives a user for their own OAuth application.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Credentials {
    pub client_secret: Secret,
    pub refresh_token: Secret,
}

impl Credentials {
    pub fn is_complete(&self) -> bool {
        !self.client_secret.0.trim().is_empty() && !self.refresh_token.0.trim().is_empty()
    }
}

/// Why tastytrade gave no quote token.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SignInFailure {
    /// It does not accept the client secret or the refresh token.
    Rejected,
    /// It could not be reached.
    Unreachable,
    /// It answered something else than a token (the status).
    Answered(u16),
    /// The saved credentials could not be read back.
    Unreadable,
}

/// How the tastytrade sign-in stands.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SignIn {
    #[default]
    Idle,
    SigningIn,
    SignedIn,
    Failed(SignInFailure),
}

/// Where a connection goes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Endpoint {
    pub url: String,
    pub host: String,
    pub port: u16,
}

impl Settings {
    /// Where to connect with what was typed: the demo, or the account's address. A tastytrade
    /// sign-in is told its address ([`Endpoint::secure`]).
    pub fn endpoint(&self) -> Result<Endpoint, RestError> {
        Endpoint::secure(match self.access {
            Access::Account => &self.address,
            Access::Demo | Access::Tastytrade => DEMO_ADDRESS,
        })
    }

    /// Whether there is all a connection needs: the demo needs nothing, an account its address
    /// and a token saved for that address's host, tastytrade its credentials.
    pub fn is_ready(&self) -> bool {
        match self.access {
            Access::Demo => true,
            Access::Account => self
                .endpoint()
                .is_ok_and(|endpoint| endpoint.host == self.token_host),
            Access::Tastytrade => self.tastytrade_saved,
        }
    }
}

impl Endpoint {
    /// `address`, which has to be a `wss` one.
    pub fn secure(address: &str) -> Result<Self, RestError> {
        let stream = StreamSettings {
            url: address.trim().to_owned(),
            ..StreamSettings::default()
        };
        let handshake = stream.handshake(None)?;
        Ok(Self {
            url: handshake.url,
            host: handshake.host,
            port: handshake.port,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_saved_by_an_older_build_is_kept() {
        let read = |json: &str| serde_json::from_str::<Settings>(json).unwrap().access;
        assert_eq!(read(r#"{"account":true}"#), Access::Account);
        assert_eq!(read(r#"{"account":false}"#), Access::Demo);
        assert_eq!(read(r#"{"access":"Tastytrade"}"#), Access::Tastytrade);
    }

    #[test]
    fn the_demo_needs_no_address_and_an_account_needs_a_secure_one() {
        assert_eq!(Settings::default().endpoint().unwrap().port, 443);
        let account = |address: &str| Settings {
            enabled: true,
            access: Access::Account,
            address: address.to_owned(),
            ..Settings::default()
        };
        let typed = account(" wss://feed.example.com:7000/dxlink-ws ");
        assert_eq!(typed.endpoint().unwrap().host, "feed.example.com");
        assert_eq!(typed.endpoint().unwrap().port, 7000);
        assert!(account("").endpoint().is_err());
        assert!(account("ws://feed.example.com").endpoint().is_err());
        assert!(Settings::default().is_ready());
        assert!(!typed.is_ready(), "no token saved yet");
        let mut signed = typed.clone();
        signed.token_host = "feed.example.com".to_owned();
        assert!(signed.is_ready());
        signed.address = "wss://other.example.com".to_owned();
        assert!(!signed.is_ready(), "the token is another server's");
    }
}
