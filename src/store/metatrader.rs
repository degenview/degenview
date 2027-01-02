//! Settings ▸ MetaTrader 5, kept as one `setting`: this computer's terminal, so it is not synced.

use super::Store;
use crate::model::metatrader::Settings;

const KEY: &str = "metatrader";
const PENDING: &str = "metatrader.pending";

#[derive(Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct PendingOrder {
    pub server: String,
    pub account: i64,
    pub symbol: String,
    pub buy: bool,
    pub lots: String,
    pub submitted_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protection: Option<PendingProtection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close_ticket: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_entry: Option<PendingEntry>,
}

#[derive(Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct PendingEntry {
    pub ticket: Option<u64>,
    pub price: String,
    pub cancel: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sl: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tp: Option<String>,
}

#[derive(Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct PendingProtection {
    pub ticket: u64,
    pub stop_loss: bool,
    pub price: Option<String>,
}

impl Store {
    /// The saved choices; off when none were saved or when they cannot be decoded.
    pub fn metatrader(&self) -> Settings {
        self.setting::<Settings>(KEY).unwrap_or_default()
    }

    pub fn set_metatrader(&self, settings: &Settings) -> rusqlite::Result<()> {
        self.set_setting(KEY, settings)
    }

    pub fn metatrader_pending(&self) -> rusqlite::Result<Option<PendingOrder>> {
        Ok(self
            .setting_strict::<Option<PendingOrder>>(PENDING)?
            .flatten())
    }

    pub fn set_metatrader_pending(&self, order: Option<&PendingOrder>) -> rusqlite::Result<()> {
        self.set_setting(PENDING, &order)
    }
}
