//! Settings ▸ MetaTrader 5, kept as one `setting`: this computer's terminal, so it is not synced.

use super::Store;
use crate::model::metatrader::Settings;

const KEY: &str = "metatrader";

impl Store {
    /// The saved choices; off when none were saved or when they cannot be decoded.
    pub fn metatrader(&self) -> Settings {
        self.setting::<Settings>(KEY).unwrap_or_default()
    }

    pub fn set_metatrader(&self, settings: &Settings) -> rusqlite::Result<()> {
        self.set_setting(KEY, settings)
    }
}
