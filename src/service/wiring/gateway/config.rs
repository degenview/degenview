//! Where Trader Workstation or IB Gateway listens: the one setting of the Interactive Brokers
//! source. It holds no key or password (the program is signed in itself), so nothing here is
//! secret.

use serde::{Deserialize, Serialize};
use std::sync::Mutex;

/// The `setting` key. Local only: it names a program on this computer.
pub const KEY: &str = "ibkr.connection";

/// The ports the two programs listen on by default: Trader Workstation live and paper, IB
/// Gateway live and paper. With no port saved they are tried in this order.
pub const DEFAULT_PORTS: [u16; 4] = [7496, 7497, 4001, 4002];

/// The computer the program runs on, unless the person says another.
pub const DEFAULT_HOST: &str = "127.0.0.1";

#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Connection {
    /// Empty for this computer.
    pub host: String,
    /// `None` looks for the program on its usual ports.
    pub port: Option<u16>,
}

impl Connection {
    pub fn host(&self) -> &str {
        let host = self.host.trim();
        if host.is_empty() { DEFAULT_HOST } else { host }
    }

    /// The addresses to try, in order.
    pub fn addresses(&self) -> Vec<String> {
        let host = self.host();
        match self.port {
            Some(port) => vec![format!("{host}:{port}")],
            None => DEFAULT_PORTS
                .iter()
                .map(|port| format!("{host}:{port}"))
                .collect(),
        }
    }
}

/// What the connection is, as the app last read or saved it.
static IN_FORCE: Mutex<Option<Connection>> = Mutex::new(None);

pub fn current() -> Connection {
    degenview_market_core::lock::lock(&IN_FORCE)
        .clone()
        .unwrap_or_default()
}

/// Makes `connection` the one in force; returns whether it changed.
pub fn set(connection: Connection) -> bool {
    let mut held = degenview_market_core::lock::lock(&IN_FORCE);
    let changed = held.as_ref() != Some(&connection);
    *held = Some(connection);
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_port_tries_the_four_usual_ones_on_this_computer() {
        assert_eq!(
            Connection::default().addresses(),
            [
                "127.0.0.1:7496",
                "127.0.0.1:7497",
                "127.0.0.1:4001",
                "127.0.0.1:4002"
            ]
        );
    }

    #[test]
    fn a_saved_port_is_the_only_one_tried() {
        let connection = Connection {
            host: " 192.168.1.20 ".to_owned(),
            port: Some(7500),
        };
        assert_eq!(connection.addresses(), ["192.168.1.20:7500"]);
    }
}
