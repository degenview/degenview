//! The saved scripts a chart can run, as the "+" menu and the chart settings list them, and the
//! reads of the Scripts folder the views ask for.
//!
//! A scan of the folder reads every script and compiles what is new, so it is done on a worker, at
//! most every [`REFRESH`], while a menu or the Scripts page is open and asks. It finds what was
//! changed outside the app. What the app itself saves, stars or deletes is in the list at once
//! ([`ScriptStore::library_since`]). Every chart and the settings sheet share the list, and the last
//! one stays up while the folder is read.

use crate::i18n::tr;
use crate::model::pine::script::{LocalScript, ScriptType};
use crate::service::notify::Notify;
use crate::service::work_queue::{self, Pending};
use crate::store::scripts::ScriptStore;
use degenview_market_core::lock::lock;
use eframe::egui;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(test)]
mod tests;

const REFRESH: Duration = Duration::from_secs(2);

/// Every saved indicator and strategy, by name. Libraries are not scripts a chart can run.
pub type Scripts = Arc<Vec<Arc<LocalScript>>>;

/// The saved scripts a chart can run, by name, or why they cannot be listed. Reads the folder, so
/// it is called on a worker.
pub fn read() -> Result<Vec<LocalScript>, String> {
    let mut store = ScriptStore::default_location()
        .ok_or_else(|| tr!("The scripts folder isn't available.").to_owned())?;
    let all = store.all_scripts().map_err(|error| error.to_string())?;
    Ok(runnable(all))
}

/// The saved script `id` as it is in the folder now. Reads the folder, so it is called on a worker.
pub fn find(id: &str) -> Option<LocalScript> {
    ScriptStore::default_location()?.script(id).ok()?
}

fn runnable(mut all: Vec<LocalScript>) -> Vec<LocalScript> {
    all.retain(|script| script.script_type != ScriptType::Library);
    all.sort_by_cached_key(|script| script.name.to_lowercase());
    all
}

#[derive(Default)]
struct Catalog {
    scripts: Scripts,
    /// The revision of the library `scripts` are from.
    revision: Option<u64>,
    /// When the folder was last scanned for this list, or could not be.
    read_at: Option<Instant>,
    /// Answers when the scan ended. What it found is in the library by then.
    scan: Option<Pending<Instant>>,
}

impl Catalog {
    /// Takes the library if it is not the one listed, and has `scan` read the folder if the last
    /// read is older than [`REFRESH`].
    fn refresh(&mut self, library: &ScriptStore, scan: impl FnOnce() -> Pending<Instant>) {
        // Nobody may have asked for a while, so the read is as old as its end, not as its arrival.
        if let Some(at) = self
            .scan
            .as_mut()
            .and_then(|pending| pending.poll_or(Instant::now))
        {
            self.scan = None;
            self.read_at = Some(at);
        }
        if let Some((revision, all)) = library.library_since(self.revision) {
            self.list(all);
            self.revision = Some(revision);
        }
        let fresh = self.read_at.is_some_and(|at| at.elapsed() < REFRESH);
        if self.scan.is_none() && !fresh {
            self.scan = Some(scan());
        }
    }

    fn list(&mut self, all: Vec<LocalScript>) {
        self.scripts = Arc::new(runnable(all).into_iter().map(Arc::new).collect());
    }

    /// Whether the list is empty only because the folder is being read for the first time.
    fn is_loading(&self) -> bool {
        self.revision.is_none() && self.read_at.is_none() && self.scan.is_some()
    }
}

/// The list all windows share.
fn catalog(ctx: &egui::Context) -> Arc<Mutex<Catalog>> {
    ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<Arc<Mutex<Catalog>>>(egui::Id::unique("script-catalog"))
            .clone()
    })
}

/// The saved scripts as the app knows them. If the folder was last read longer than [`REFRESH`] ago
/// it is read again in the background, and the windows are drawn again after it.
pub fn scripts(ctx: &egui::Context) -> Scripts {
    let catalog = catalog(ctx);
    let mut catalog = lock(&catalog);
    // A test's scripts are only the published ones, never the folder.
    if !cfg!(test)
        && let Some(library) = ScriptStore::default_location()
    {
        catalog.refresh(&library, || {
            // Another window may have opened its list while the scan ran for this one.
            let windows = ctx.clone();
            let shown = Notify::new(move || crate::host::wake_all(&windows));
            work_queue::SCRIPT_LIBRARY.start(Some(shown), || {
                // A folder that cannot be read keeps the last list.
                let _ = read();
                Instant::now()
            })
        });
    }
    catalog.scripts.clone()
}

/// Whether [`scripts`] is empty only because the scripts are still being read.
pub fn is_loading(ctx: &egui::Context) -> bool {
    lock(&catalog(ctx)).is_loading()
}

/// Stars the script `id`, or takes its star away. [`scripts`] has it the next time it is asked.
#[cfg_attr(not(test), allow(unused_variables))]
pub fn set_favorite(ctx: &egui::Context, id: &str, favorite: bool) {
    #[cfg(not(test))]
    if let Some(store) = ScriptStore::default_location() {
        let _ = store.star(id, favorite);
    }
    #[cfg(test)]
    {
        let mut all: Vec<LocalScript> = scripts(ctx)
            .iter()
            .map(|script| LocalScript::clone(script))
            .collect();
        for script in all.iter_mut().filter(|script| script.id == id) {
            script.is_favorite = favorite;
        }
        publish(ctx, all);
    }
}

/// Makes `all` the list [`scripts`] returns in a test.
#[cfg(test)]
pub(crate) fn publish(ctx: &egui::Context, all: Vec<LocalScript>) {
    lock(&catalog(ctx)).list(all);
}

/// The scripts whose name contains `query` (ignoring case and surrounding spaces): names that
/// start with it first, then the rest, each in the order given.
pub fn matching<'a>(
    scripts: impl IntoIterator<Item = &'a Arc<LocalScript>>,
    query: &str,
) -> Vec<&'a Arc<LocalScript>> {
    let needle = query.trim().to_lowercase();
    let (mut prefix, mut inside) = (Vec::new(), Vec::new());
    for script in scripts {
        let name = script.name.to_lowercase();
        if needle.is_empty() || name.starts_with(&needle) {
            prefix.push(script);
        } else if name.contains(&needle) {
            inside.push(script);
        }
    }
    prefix.extend(inside);
    prefix
}

#[cfg(test)]
pub(crate) fn sample(id: &str, name: &str, script_type: ScriptType) -> LocalScript {
    LocalScript {
        id: id.to_owned(),
        name: name.to_owned(),
        script_type,
        source: format!("//@version=6\nindicator(\"{name}\")\nplot(close)\n"),
        latest_revision_id: None,
        created_at_ms: 0,
        modified_at_ms: 0,
        is_favorite: false,
        compile_record: None,
    }
}
