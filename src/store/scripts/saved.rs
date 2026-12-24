//! The scripts saved since the app last looked, for the charts running them. A chart keeps its
//! own copy of a script's source, so a save has to be carried to it. Every way of saving (Pine
//! Studio, MCP, iCloud Sync) ends in [`super::ScriptStore::save`], which notes it here.

use crate::model::pine::script::SavedScript;
use degenview_market_core::lock::lock;
use std::sync::Mutex;

static SAVED: Mutex<Vec<SavedScript>> = Mutex::new(Vec::new());

/// Notes a save. Only the latest of a script is kept.
pub(super) fn note(script: SavedScript) {
    let mut saved = lock(&SAVED);
    saved.retain(|earlier| earlier.id != script.id);
    saved.push(script);
}

/// Whether a save is waiting to reach the charts.
pub fn pending() -> bool {
    !lock(&SAVED).is_empty()
}

/// Takes the saves noted since the last call.
pub fn take() -> Vec<SavedScript> {
    std::mem::take(&mut *lock(&SAVED))
}
