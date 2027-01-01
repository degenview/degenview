//! Each Scripts folder as the app last knew it. Several [`ScriptStore`](super::ScriptStore)s are
//! open over one folder, each with a copy from its own last scan; what one reads or changes is put
//! here, under the lock on the folder, so a scan that began before a change never undoes it.

use crate::model::pine::script::{LocalScript, ScriptId};
use degenview_market_core::lock::lock;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard};

#[derive(Default)]
struct Library {
    scripts: HashMap<ScriptId, LocalScript>,
    /// Moves when `scripts` change.
    revision: u64,
}

static LIBRARIES: LazyLock<Mutex<HashMap<PathBuf, Library>>> = LazyLock::new(Default::default);

fn libraries() -> MutexGuard<'static, HashMap<PathBuf, Library>> {
    lock(&LIBRARIES)
}

/// The folder was scanned and holds `scripts`.
pub(super) fn replace(folder: &Path, scripts: &HashMap<ScriptId, LocalScript>) {
    let mut libraries = libraries();
    let library = libraries.entry(folder.to_owned()).or_default();
    if library.revision == 0 || library.scripts != *scripts {
        library.scripts.clone_from(scripts);
        library.revision += 1;
    }
}

/// Changes what is known of a folder that was scanned before. One that was not stays unknown: a
/// single script is not the whole of it.
fn change(folder: &Path, apply: impl FnOnce(&mut HashMap<ScriptId, LocalScript>)) {
    if let Some(library) = libraries().get_mut(folder) {
        apply(&mut library.scripts);
        library.revision += 1;
    }
}

/// `script` was made or changed.
pub(super) fn put(folder: &Path, script: &LocalScript) {
    change(folder, |scripts| {
        scripts.insert(script.id.clone(), script.clone());
    });
}

pub(super) fn star(folder: &Path, id: &str, favorite: bool) {
    change(folder, |scripts| {
        if let Some(script) = scripts.get_mut(id) {
            script.is_favorite = favorite;
        }
    });
}

pub(super) fn remove(folder: &Path, id: &str) {
    change(folder, |scripts| {
        scripts.remove(id);
    });
}

/// The scripts of `folder` and the revision they are at, in no order. `None` if it was never
/// scanned, or is still at the revision `seen`.
pub(super) fn newer_than(folder: &Path, seen: Option<u64>) -> Option<(u64, Vec<LocalScript>)> {
    let libraries = libraries();
    let library = libraries.get(folder)?;
    (Some(library.revision) != seen).then(|| {
        (
            library.revision,
            library.scripts.values().cloned().collect(),
        )
    })
}
