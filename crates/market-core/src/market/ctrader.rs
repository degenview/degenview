//! cTrader markets are read from a bridge: a program on this computer that holds the user's cTrader
//! keys and serves candles and prices over a local WebSocket (`degenview/ctrader-bridge`). The app
//! holds no cTrader code or keys, only where the bridge listens and the token it asks for.

/// The port a bridge listens on unless its user moved it.
pub const BRIDGE_PORT: u16 = 8767;

/// How to reach the bridge. The token is omitted from `Debug` output.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct CTraderCredentials {
    /// The token the bridge shows its user, `dvbridge_…`.
    pub token: String,
    /// The port typed, empty for [`BRIDGE_PORT`].
    pub port: String,
}

impl CTraderCredentials {
    pub fn is_configured(&self) -> bool {
        !self.token.trim().is_empty() && self.port_number().is_some()
    }

    /// The port the bridge is on; `None` for text that names none.
    pub fn port_number(&self) -> Option<u16> {
        match self.port.trim() {
            "" => Some(BRIDGE_PORT),
            typed => typed.parse().ok().filter(|port| *port != 0),
        }
    }

    pub fn trimmed(&self) -> Self {
        Self {
            token: self.token.trim().to_owned(),
            port: self.port.trim().to_owned(),
        }
    }
}

impl std::fmt::Debug for CTraderCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CTraderCredentials")
            .field("token", &"<redacted>")
            .field("port", &self.port)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bridge_is_reached_by_its_token_and_a_port_that_may_be_left_out() {
        let login = |token: &str, port: &str| CTraderCredentials {
            token: token.into(),
            port: port.into(),
        };
        assert_eq!(login("t", "").port_number(), Some(BRIDGE_PORT));
        assert_eq!(login("t", " 9000 ").port_number(), Some(9000));
        assert!(login("t", "").is_configured());
        assert!(!login(" ", "").is_configured());
        assert!(!login("t", "0").is_configured());
        assert!(!login("t", "70000").is_configured());
        assert!(!format!("{:?}", login("dvbridge_secret", "")).contains("secret"));
    }
}
