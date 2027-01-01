//! The saved scripts a chart can run, as the "+" menu and the chart settings list them, and the
//! reads of the Scripts folder the views ask for.
//!
//! Listing the scripts rescans the folder and compiles what changed in it, so it is done on a
//! worker, at most every [`REFRESH`], while a menu or the Scripts page is open and asks. Every chart
//! and the settings sheet share the list, and the last one stays up while the next is read.

use crate::i18n::tr;
use crate::model::pine::script::{LocalScript, ScriptType};
use crate::service::work_queue::{self, Pending};
use crate::store::scripts::{ScriptStore, saved};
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

/// What one read of the folder found, `None` if it failed.
struct Scan {
    scripts: Option<Vec<LocalScript>>,
    /// How many scripts the app had met by then.
    known: usize,
    /// Nobody may ask for a while, so the list is as old as the read, not as its arrival.
    at: Instant,
}

impl Scan {
    fn of(scripts: Option<Vec<LocalScript>>) -> Self {
        Self {
            scripts,
            known: saved::count(),
            at: Instant::now(),
        }
    }
}

#[derive(Default)]
struct Catalog {
    scripts: Scripts,
    /// When the folder was last read, or could not be.
    read_at: Option<Instant>,
    /// How many scripts the app had met by then: see [`Self::is_loading`].
    known: usize,
    scan: Option<Pending<Scan>>,
}

impl Catalog {
    /// Takes in a finished scan, and has `start` begin one if the list is older than [`REFRESH`].
    fn refresh(&mut self, start: impl FnOnce() -> Pending<Scan>) {
        if let Some(scan) = self
            .scan
            .as_mut()
            .and_then(|pending| pending.poll_or(|| Scan::of(None)))
        {
            self.scan = None;
            self.take(scan);
        }
        let fresh = self.read_at.is_some_and(|at| at.elapsed() < REFRESH);
        if self.scan.is_none() && !fresh {
            self.scan = Some(start());
        }
    }

    /// A failed read keeps the last list rather than emptying the menu.
    fn take(&mut self, scan: Scan) {
        if let Some(all) = scan.scripts {
            self.scripts = Arc::new(runnable(all).into_iter().map(Arc::new).collect());
        }
        self.read_at = Some(scan.at);
        self.known = scan.known;
    }

    /// Whether the list is empty only because the read that fills it is not done: the folder was
    /// never read, or the app has saved a script since it was.
    fn is_loading(&self) -> bool {
        self.scripts.is_empty()
            && self.scan.is_some()
            && (self.read_at.is_none() || self.known != saved::count())
    }

    /// Shows the script `id` with or without its star. What a running scan brings may have been
    /// read before the star was saved, so it is not waited for.
    fn star(&mut self, id: &str, favorite: bool) {
        self.scan = None;
        let all = self
            .scripts
            .iter()
            .map(|script| {
                let mut script = LocalScript::clone(script);
                if script.id == id {
                    script.is_favorite = favorite;
                }
                script
            })
            .collect();
        self.take(Scan::of(Some(all)));
    }
}

/// The list all windows share.
fn catalog(ctx: &egui::Context) -> Arc<Mutex<Catalog>> {
    ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<Arc<Mutex<Catalog>>>(egui::Id::unique("script-catalog"))
            .clone()
    })
}

/// The saved scripts as last read. A list older than [`REFRESH`] is read again in the background,
/// and the window that asked is drawn again with it.
pub fn scripts(ctx: &egui::Context) -> Scripts {
    let catalog = catalog(ctx);
    let mut catalog = lock(&catalog);
    // A test's scripts are only the published ones, never the folder.
    if !cfg!(test) {
        catalog.refresh(|| work_queue::SCRIPTS.start(Some(ctx.into()), || Scan::of(read().ok())));
    }
    catalog.scripts.clone()
}

/// Whether [`scripts`] is empty only because the scripts are still being read.
pub fn is_loading(ctx: &egui::Context) -> bool {
    lock(&catalog(ctx)).is_loading()
}

/// Stars the script `id`, or takes its star away, and shows it in the list at once.
pub fn set_favorite(ctx: &egui::Context, id: &str, favorite: bool) {
    if !cfg!(test)
        && let Some(store) = ScriptStore::default_location()
        && store.star(id, favorite).is_err()
    {
        return;
    }
    lock(&catalog(ctx)).star(id, favorite);
}

/// Makes `all` the list [`scripts`] returns until the next read.
pub fn publish(ctx: &egui::Context, all: Vec<LocalScript>) {
    lock(&catalog(ctx)).take(Scan::of(Some(all)));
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
