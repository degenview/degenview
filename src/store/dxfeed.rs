//! Settings ▸ Market Data ▸ dxFeed, kept as one `setting`. Not synced: its token is this
//! computer's.

use super::Store;
use crate::model::dxfeed::Settings;

const KEY: &str = "dxfeed";

impl Store {
    /// The saved choices; off when none were saved or when they cannot be decoded.
    pub fn dxfeed(&self) -> Settings {
        self.setting::<Settings>(KEY).unwrap_or_default()
    }

    pub fn set_dxfeed(&self, settings: &Settings) -> rusqlite::Result<()> {
        self.set_setting(KEY, settings)
    }
}
