//! The user's scripts as charts are to run them. A chart keeps its own copy of a script's source,
//! so the saved one has to be carried to it: a save to the open charts ([`take`]), and to charts
//! loaded later from a layout or a session ([`current`]). Every way of saving (Pine Studio, MCP,
//! iCloud Sync) ends in [`super::ScriptStore::save`].

use super::registry::LibraryRegistry;
use crate::model::pine::script::{
    CompileStatus, LocalScript, SavedScript, ScriptType, hash_source,
};
use degenview_market_core::lock::lock;
use degenview_pine::compiler;
use degenview_pine::syntax::token::Limits;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// A script of the library as the store last read it.
struct Entry {
    read: String,
    /// The newest text of it that compiled, under its name then. `None` if none has.
    runnable: Option<SavedScript>,
}

static SAVED: Mutex<Vec<SavedScript>> = Mutex::new(Vec::new());
static CURRENT: LazyLock<Mutex<HashMap<String, Entry>>> = LazyLock::new(Default::default);

/// Records what the store has read. Scripts it does not hold are left alone.
pub(super) fn publish(scripts: &[LocalScript]) {
    let mut current = lock(&CURRENT);
    for script in scripts {
        if script.script_type == ScriptType::Library {
            continue;
        }
        let entry = current.get(&script.id);
        if entry.is_some_and(|entry| {
            entry.read == script.source
                && entry
                    .runnable
                    .as_ref()
                    .is_none_or(|runnable| runnable.name == script.name)
        }) {
            continue;
        }
        let runnable = runs(script)
            .then(|| SavedScript {
                id: script.id.clone(),
                name: script.name.clone(),
                source: script.source.clone(),
            })
            .or_else(|| entry.and_then(|entry| entry.runnable.clone()));
        current.insert(
            script.id.clone(),
            Entry {
                read: script.source.clone(),
                runnable,
            },
        );
    }
}

/// Whether the script compiles. The record of its last save answers, unless the file was changed
/// since.
fn runs(script: &LocalScript) -> bool {
    let status = match &script.compile_record {
        Some(record) if record.source_hash == hash_source(&script.source) => record.status,
        _ => CompileStatus::of(
            &compiler::compile(&script.source, Limits::default(), &LibraryRegistry).diagnostics,
        ),
    };
    status != CompileStatus::Error
}

/// Drops a deleted script: charts keep the copy they have.
pub(super) fn forget(id: &str) {
    lock(&CURRENT).remove(id);
}

/// How many scripts a chart could run the app has met, in a read or a save, and not deleted.
pub fn count() -> usize {
    lock(&CURRENT).len()
}

/// The script a chart loaded now should run, if the library has one that compiles.
pub fn current(id: &str) -> Option<SavedScript> {
    lock(&CURRENT).get(id)?.runnable.clone()
}

/// Notes a save. Only the latest of a script is kept.
pub(super) fn note(script: SavedScript) {
    let mut saved = lock(&SAVED);
    saved.retain(|earlier| earlier.id != script.id);
    saved.push(script);
}

/// Whether a save is waiting to reach the open charts.
pub fn pending() -> bool {
    !lock(&SAVED).is_empty()
}

/// Takes the saves noted since the last call.
pub fn take() -> Vec<SavedScript> {
    std::mem::take(&mut *lock(&SAVED))
}
