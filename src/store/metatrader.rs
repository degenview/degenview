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
