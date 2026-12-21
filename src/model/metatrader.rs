//! What the user chose about MetaTrader 5 (Settings ▸ MetaTrader 5).

use degenview_data::metatrader::ServerClock;
use serde::{Deserialize, Serialize};

/// What the user chose (Settings ▸ MetaTrader 5).
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct Settings {
    /// Whether the terminal is read at all.
    pub enabled: bool,
    /// The path of the `terminal64.exe` to read; empty for the only one running.
    pub terminal: String,
    /// The broker's server clock; found from the history when absent.
    pub clock: Option<ServerClock>,
    /// Show traded volume where the terminal has it, not the number of price changes.
    pub real_volume: bool,
}
