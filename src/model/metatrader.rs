//! What the user chose about MetaTrader 5 (Settings ▸ MetaTrader 5).

use degenview_data::metatrader::ServerClock;
use serde::{Deserialize, Serialize};

/// What the user chose (Settings ▸ MetaTrader 5).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct Settings {
    /// Whether the terminal is read at all.
    pub enabled: bool,
    /// The path of the `terminal64.exe` to read; empty for the only one running.
    pub terminal: String,
    /// Counts the keys typed for the terminal's MCP server, which macOS and Linux read it
    /// through: the key itself is in secure storage, and a new one
    /// connects again.
    pub key_saves: u32,
    /// The broker's server clock; found from the history when absent.
    pub clock: Option<ServerClock>,
    /// Show traded volume where the terminal has it, not the number of price changes.
    pub real_volume: bool,
    /// A chart shows its newest candles before the rest of its history has loaded.
    pub newest_first: bool,
    /// Keep charts' candles on this computer, to show before the terminal answers.
    pub keep_candles: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            terminal: String::new(),
            key_saves: 0,
            clock: None,
            real_volume: false,
            newest_first: true,
            keep_candles: false,
        }
    }
}
