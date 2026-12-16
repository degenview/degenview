//! The `graphics.prefs` setting: this machine's present mode, frame queue and preferred graphics API.
//! Local to the Mac (`sync::record::policy`): another Mac has another GPU and display.

use crate::graphics::prefs::GraphicsPrefs;
use crate::store::Store;

pub const KEY: &str = "graphics.prefs";

/// What is saved, or the defaults when nothing is or it cannot be read.
pub fn load(store: &Store) -> GraphicsPrefs {
    store.setting(KEY).unwrap_or_default()
}

pub fn save(store: &Store, prefs: GraphicsPrefs) -> Result<(), String> {
    store
        .set_setting(KEY, &prefs)
        .map_err(|error| error.to_string())
}
