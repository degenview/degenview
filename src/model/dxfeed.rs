//! What the user set up for dxFeed: the public demo or an account, and whether it is on. The
//! account's token is in the system's password storage, never here.

use degenview_data::rest::RestError;
use degenview_data::stream::StreamSettings;
use serde::{Deserialize, Serialize};

/// dxFeed's public demo: about fifteen minutes late, no sign-in.
pub const DEMO_ADDRESS: &str = "wss://demo.dxfeed.com/market-data/dxlink-ws";

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    /// Signing in to the user's own account, not the public demo.
    pub account: bool,
    /// The account's WebSocket address, from its welcome letter.
    pub address: String,
    /// The host the saved token was typed for; empty when none was saved.
    pub token_host: String,
}

/// Where a connection goes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Endpoint {
    pub url: String,
    pub host: String,
    pub port: u16,
}

impl Settings {
    /// Where to connect: the demo, or the account's address, which has to be a `wss` one.
    pub fn endpoint(&self) -> Result<Endpoint, RestError> {
        let stream = StreamSettings {
            url: if self.account {
                self.address.trim().to_owned()
            } else {
                DEMO_ADDRESS.to_owned()
            },
            ..StreamSettings::default()
        };
        let handshake = stream.handshake(None)?;
        Ok(Endpoint {
            url: handshake.url,
            host: handshake.host,
            port: handshake.port,
        })
    }

    /// Whether there is all a connection needs: the demo needs nothing, an account its address
    /// and a token saved for that address's host.
    pub fn is_ready(&self) -> bool {
        !self.account
            || self
                .endpoint()
                .is_ok_and(|endpoint| endpoint.host == self.token_host)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_demo_needs_no_address_and_an_account_needs_a_secure_one() {
        assert_eq!(Settings::default().endpoint().unwrap().port, 443);
        let account = |address: &str| Settings {
            enabled: true,
            account: true,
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
