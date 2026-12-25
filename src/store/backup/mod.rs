//! SQLite and ScriptStore capture and replacement for the portable backup format.

pub(super) mod envelope;
pub(crate) mod files;
mod journal;
mod preferences;
mod validation;

use crate::clock::now_ms;
use crate::model::SavedView;
use crate::model::annotation::asset::{StoredAsset, verified_bytes};
use crate::model::app_theme::CustomTheme;
use crate::model::chart::template::ChartAppearanceTemplate;
use crate::model::drawings::{synced::SyncedDrawing, template::DrawingTemplate};
use crate::model::editor_theme::EditorTheme;
use crate::model::tab::session::PersistedTab;
use crate::model::watchlist::Watchlist;
use envelope as backup;
pub(crate) use envelope::Passphrase;

#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error("backup I/O failed")]
    Io(#[from] std::io::Error),
    #[error("backup storage failed")]
    Storage(#[from] rusqlite::Error),
    #[error("backup exceeds a size limit")]
    TooLarge,
    #[error("unrecognized backup")]
    Format,
    #[error("unsupported backup version")]
    Version,
    #[error("backup authentication failed")]
    Authentication,
    #[error("invalid backup content")]
    Content,
    #[error("unavailable secure random source")]
    Random,
    #[error("backup requires exclusive profile access")]
    Busy,
    #[error("iCloud Sync is enabled")]
    Sync,
    #[error("Pine alert {0} depends on a chart or script that would change")]
    Alert(u64),
    #[error("the profile changed after review")]
    Changed,
    #[error("the script library contains an unsafe or conflicting name")]
    ScriptFiles,
    #[error("profile recovery is required at {0}")]
    Recovery(std::path::PathBuf),
}

use crate::store::scripts::{ScriptStore, backup::Script};
use crate::store::{SharedStore, Store};
use degenview_market_core::{DataSource, lock::lock};
use preferences::Preferences;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const COMMIT_MARKER: &str = "backup.committed";
pub(crate) const SELECTED_TAB: &str = "session.selected_tab";
pub(crate) const NEXT_TAB: &str = "session.next_id";
const GUI_LOCK: &str = ".profile-gui.lock";
/// How long an exclusive step waits for the background alert service to finish its check.
const LOCK_WAIT: Duration = Duration::from_secs(5);
/// The running app's share of the profile. Replacing content takes it exclusively.
static PROFILE: Mutex<Profile> = Mutex::new(Profile(None));
const WRITER_LOCK: &str = ".profile-writers.lock";

#[derive(Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Payload {
    version: u8,
    created_ms: i64,
    app_version: String,
    watchlists: Vec<Watchlist>,
    layouts: Vec<SavedView>,
    chart_templates: Vec<ChartAppearanceTemplate>,
    drawing_templates: Vec<DrawingTemplate>,
    editor_themes: Vec<EditorTheme>,
    #[serde(default)]
    app_themes: Vec<CustomTheme>,
    shared_drawings: Vec<SyncedDrawing>,
    assets: Vec<StoredAsset>,
    scripts: Vec<Script>,
    tabs: Vec<PersistedTab>,
    selected_tab: Option<u64>,
    preferences: Preferences,
    portfolio_dependencies: BTreeMap<u64, String>,
}

pub(crate) struct Review {
    incoming: Payload,
    local: Payload,
    input: PathBuf,
    pub recovery: PathBuf,
    /// Cards that will cover all portfolios because theirs is not on this computer.
    pub retargeted_cards: usize,
    pub missing_credentials: Vec<DataSource>,
    passphrase: Passphrase,
}

impl Review {
    pub fn created_ms(&self) -> i64 {
        self.incoming.created_ms
    }

    pub fn app_version(&self) -> &str {
        &self.incoming.app_version
    }

    pub fn sources(&self) -> Vec<DataSource> {
        self.incoming.sources()
    }

    pub fn counts(&self) -> [(usize, usize); 13] {
        let local = self.local.counts();
        let incoming = self.incoming.counts();
        std::array::from_fn(|index| (local[index], incoming[index]))
    }
}

impl Payload {
    fn counts(&self) -> [usize; 13] {
        [
            self.watchlists.len(),
            self.layouts.len(),
            self.tabs.len(),
            self.chart_templates.len(),
            self.drawing_templates.len(),
            self.editor_themes.len(),
            self.app_themes.len(),
            self.shared_drawings.len(),
            self.charts().map(|chart| chart.drawings.count()).sum(),
            self.assets.len(),
            self.scripts.len(),
            self.scripts
                .iter()
                .filter(|script| script.draft.is_some())
                .count(),
            self.scripts
                .iter()
                .map(|script| script.revisions.len())
                .sum(),
        ]
    }
}

/// One app instance's hold on a profile: shared while it runs, exclusive while it replaces
/// content. `None` where the file system has no locks.
struct Profile(Option<File>);

impl Profile {
    /// Finishes an interrupted restore, then takes a share. Any number of app instances may use a
    /// profile; only one that is alone may recover it.
    fn open(directory: &Path, store: &Store) -> Result<Self, Error> {
        fs::create_dir_all(directory)?;
        let path = directory.join(GUI_LOCK);
        let lease = match files::lock(&path, false) {
            Ok(lease) => {
                recover(directory, store)?;
                lease.unlock()?;
                lease
            }
            Err(Error::Busy) if !journal::pending(directory)? => files::open_lock(&path)?,
            Err(Error::Busy) => return Err(Error::Recovery(directory.to_owned())),
            // The app works without locks; backups report the failure themselves.
            Err(Error::Io(_)) if !journal::pending(directory)? => return Ok(Self(None)),
            Err(error) => return Err(error),
        };
        match lease.try_lock_shared() {
            Ok(()) => Ok(Self(Some(lease))),
            // Another instance is replacing the profile right now.
            Err(std::fs::TryLockError::WouldBlock) => Err(Error::Busy),
            Err(std::fs::TryLockError::Error(error)) => Err(error.into()),
        }
    }

    /// Makes this the only instance, failing while another one runs.
    fn claim(&self) -> Result<(), Error> {
        let Some(lease) = &self.0 else {
            return Ok(());
        };
        lease.unlock()?;
        if lease.try_lock().is_err() {
            self.share();
            return Err(Error::Busy);
        }
        Ok(())
    }

    fn share(&self) {
        if let Some(lease) = &self.0 {
            let _ = lease.unlock();
            let _ = lease.try_lock_shared();
        }
    }
}

/// Runs before anything loads this profile's state, and holds until the process ends.
pub(crate) fn open_profile(directory: &Path, store: &Store) -> Result<(), Error> {
    let profile = Profile::open(directory, store)?;
    *lock(&PROFILE) = profile;
    Ok(())
}

/// The exclusive hold on the writers' lock, waiting out the alert service's short check.
fn exclusive_writers(directory: &Path) -> Result<File, Error> {
    let started = Instant::now();
    loop {
        match files::lock(&directory.join(WRITER_LOCK), false) {
            Err(Error::Busy) if started.elapsed() < LOCK_WAIT => {
                std::thread::sleep(Duration::from_millis(50));
            }
            result => return result,
        }
    }
}

pub(crate) fn agent_lease(directory: &Path) -> Result<File, Error> {
    let lease = files::lock(&directory.join(WRITER_LOCK), true)?;
    if journal::pending(directory)? {
        return Err(Error::Recovery(directory.to_owned()));
    }
    Ok(lease)
}

/// Takes part in profile exclusion for a background job that can save script files or
/// portable rows after its originating viewport has gone away.
pub(crate) fn writer_lease(directory: &Path) -> Result<Option<File>, Error> {
    if !directory.is_dir() {
        return Ok(None);
    }
    agent_lease(directory).map(Some)
}

impl Store {
    pub(crate) fn backup_writer_lease(&self) -> Result<Option<File>, Error> {
        let Some(directory) = self
            .connection
            .path()
            .filter(|path| !path.is_empty())
            .map(Path::new)
            .and_then(Path::parent)
        else {
            return Ok(None);
        };
        writer_lease(directory)
    }

    fn bounded_backup_rows(&self) -> Result<(), Error> {
        let mut bytes = 0i64;
        for table in [
            "watchlist",
            "saved_view",
            "chart_template",
            "drawing_template",
            "editor_theme",
            "app_theme",
            "synced_drawing",
            "tab",
        ] {
            let (count, length): (i64, i64) = self.connection.query_row(
                &format!(
                    "SELECT count(*), coalesce(sum(length(CAST(payload AS BLOB))), 0) FROM {table}"
                ),
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            bytes = bytes.saturating_add(length);
            if count > validation::MAX_DOCUMENTS as i64 || bytes > backup::MAX_FILE_BYTES as i64 {
                return Err(Error::TooLarge);
            }
        }
        Ok(())
    }
}

fn recover(directory: &Path, store: &Store) -> Result<(), Error> {
    if journal::pending(directory)? {
        let _lease = exclusive_writers(directory)?;
        journal::recover(directory, store)?;
    } else {
        journal::cleanup(directory);
    }
    Ok(())
}

pub(crate) fn commit_marker(store: &Store) -> Result<Option<String>, Error> {
    Ok(store.setting_strict(COMMIT_MARKER)?)
}

fn scripts(directory: &Path) -> ScriptStore {
    ScriptStore::new(directory.join("Scripts"), directory.join("ScriptMetadata"))
}

fn capture(store: &Store, scripts: &ScriptStore) -> Result<Payload, Error> {
    // All database rows are read within one SQLite snapshot. Reading the managed files twice
    // catches independent editors that can change the library without the app's locks.
    let first = scripts.backup_scripts()?;
    let payload = store.in_transaction(|| {
        store.bounded_backup_rows()?;
        let mut payload = Payload {
            version: 1,
            created_ms: now_ms(),
            app_version: env!("CARGO_PKG_VERSION").into(),
            watchlists: store.documents_strict("watchlist")?,
            layouts: store.documents_strict("saved_view")?,
            chart_templates: store.chart_templates_strict()?,
            drawing_templates: store.documents_strict("drawing_template")?,
            editor_themes: store.editor_themes_strict()?,
            app_themes: store.documents_strict("app_theme")?,
            shared_drawings: store.documents_strict("synced_drawing")?,
            assets: Vec::new(),
            scripts: first,
            tabs: store.documents_strict("tab")?,
            selected_tab: store.setting_strict(SELECTED_TAB)?,
            preferences: Preferences::capture(store)?,
            portfolio_dependencies: BTreeMap::new(),
        };
        // The focused window's tab may be one the session does not keep.
        payload.selected_tab = payload
            .selected_tab
            .filter(|id| payload.tabs.iter().any(|tab| tab.id() == *id));
        let mut encoded_asset_bytes = 0usize;
        for id in payload.asset_references() {
            // A picture that has not arrived from another Mac, or is damaged, shows as
            // unavailable here and in the restored copy alike.
            let Some(asset) = store
                .asset(&id)?
                .filter(|asset| asset.id == id && verified_bytes(asset).is_some())
            else {
                continue;
            };
            encoded_asset_bytes += asset.data.len();
            if encoded_asset_bytes > backup::MAX_FILE_BYTES {
                return Err(Error::TooLarge);
            }
            payload.assets.push(asset);
        }
        payload.portfolio_dependencies = validation::portfolios(store, payload.portfolio_ids())?;
        Ok::<_, Error>(payload)
    })?;
    if payload.scripts != scripts.backup_scripts()? {
        return Err(Error::Changed);
    }
    payload.validate()?;
    Ok(payload)
}

pub(crate) fn export(
    directory: &Path,
    store: &SharedStore,
    destination: &Path,
    passphrase: &Passphrase,
) -> Result<(), Error> {
    // A selected path inside the profile could replace a script or the database. Recovery
    // exports use their own reserved sibling path and bypass the public export entry point.
    if journal::within_profile(directory, destination)? {
        return Err(Error::ScriptFiles);
    }
    let payload = {
        let _lease = exclusive_writers(directory)?;
        let mut scripts = scripts(directory);
        adopt_loose_scripts(&mut scripts)?;
        capture(&lock(store), &scripts)?
    };
    backup::write(destination, &payload, passphrase)
}

pub(crate) fn review(
    directory: &Path,
    store: &SharedStore,
    input: PathBuf,
    passphrase: Passphrase,
) -> Result<Review, Error> {
    let input = input.canonicalize()?;
    let recovery = journal::recovery_path(directory, &input)?;
    let mut incoming: Payload = backup::read(&input, &passphrase)?;
    incoming.validate()?;
    let mut scripts = scripts(directory);
    let mut retargeted_cards = 0;
    let local = {
        let _lease = exclusive_writers(directory)?;
        adopt_loose_scripts(&mut scripts)?;
        let store = lock(store);
        restore_available(&store)?;
        let local = capture(&store, &scripts)?;
        let here = validation::portfolios(&store, incoming.portfolio_ids())?;
        retargeted_cards += incoming.retarget_cards(&here);
        validation::check_dependencies(&store, &local, &incoming)?;
        local
    };
    journal::check_collisions(&scripts, &incoming.scripts)?;
    Ok(Review {
        incoming,
        local,
        input,
        recovery,
        retargeted_cards,
        missing_credentials: Vec::new(),
        passphrase,
    })
}

/// The Pine library as Pine Studio would show it: files added, renamed or removed outside the
/// app are taken into its index before they are backed up or replaced.
fn adopt_loose_scripts(scripts: &mut ScriptStore) -> Result<(), Error> {
    // Refuse links and unsafe index entries before anything is written through them.
    scripts.backup_index()?;
    scripts.all_scripts().map_err(|_| Error::ScriptFiles)?;
    Ok(())
}

fn restore_available(store: &Store) -> Result<(), Error> {
    if store.sync_state()?.is_some_and(|state| state.enabled) {
        return Err(Error::Sync);
    }
    Ok(())
}

pub(crate) fn restore(
    directory: &Path,
    store: &SharedStore,
    review: Review,
) -> Result<File, Error> {
    lock(&PROFILE).claim()?;
    let result = replace(directory, store, review);
    if result.is_err() {
        lock(&PROFILE).share();
    }
    result
}

fn replace(directory: &Path, store: &SharedStore, review: Review) -> Result<File, Error> {
    let lease = exclusive_writers(directory)?;
    let scripts = scripts(directory);
    {
        let store = lock(store);
        restore_available(&store)?;
        let mut current = capture(&store, &scripts)?;
        current.created_ms = review.local.created_ms;
        if current != review.local {
            return Err(Error::Changed);
        }
        validation::check_dependencies(&store, &current, &review.incoming)?;
    }

    let plan = match journal::prepare(directory, &scripts, &review) {
        Ok(plan) => plan,
        Err(error) => {
            if journal::pending(directory)? {
                journal::recover(directory, &lock(store))?;
            } else {
                journal::cleanup(directory);
            }
            return Err(error);
        }
    };
    let store = lock(store);
    let result = (|| {
        // The WAL commit marker must survive a power loss before the journal can be cleaned.
        store
            .connection
            .pragma_update(None, "synchronous", "FULL")?;
        store.in_transaction(|| {
            restore_available(&store)?;
            let mut current = capture(&store, &scripts)?;
            current.created_ms = review.local.created_ms;
            if current != review.local {
                return Err(Error::Changed);
            }
            validation::check_dependencies(&store, &current, &review.incoming)?;
            plan.install(directory)?;
            plan.verify_installed(directory, &current.scripts, &review.incoming.scripts)?;
            // The portfolios the review matched cards against must still be there.
            let here = validation::portfolios(&store, review.incoming.portfolio_ids())?;
            if here != review.incoming.portfolio_dependencies {
                return Err(Error::Changed);
            }
            review.incoming.apply(&store)?;
            // A later join must merge, never read what the backup lacks as deleted here.
            crate::sync::engine::account::after_cloud_delete(&store).map_err(|_| Error::Content)?;
            store.set_setting(COMMIT_MARKER, &plan.id)?;
            Ok::<(), Error>(())
        })
    })();
    let committed = commit_marker(&store)
        .map_err(|_| Error::Recovery(directory.to_owned()))?
        .as_deref()
        == Some(&plan.id);
    journal::recover(directory, &store)?;
    if committed {
        Ok(lease)
    } else {
        result.and(Err(Error::Recovery(directory.to_owned())))
    }
}

impl Payload {
    fn apply(&self, store: &Store) -> Result<(), Error> {
        store.replace_documents("watchlist", &self.watchlists)?;
        store.replace_documents("saved_view", &self.layouts)?;
        store.replace_documents("chart_template", &self.chart_templates)?;
        store.replace_documents("drawing_template", &self.drawing_templates)?;
        store.replace_editor_themes(&self.editor_themes)?;
        store.replace_app_themes(&self.app_themes)?;
        store.replace_documents("synced_drawing", &self.shared_drawings)?;
        // Pictures are stored by their content and never deleted (docs/icloud-sync.md).
        for asset in &self.assets {
            store.put_asset(asset)?;
        }
        store.replace_documents("tab", &self.tabs)?;
        store.set_setting(crate::store::scripts::DEMOS_SEEDED_KEY, &true)?;
        self.preferences.preserve_local_fields(store)?;
        if let Some(selected) = self.selected_tab {
            store.set_setting(SELECTED_TAB, &selected)?;
        } else {
            store.remove_setting(SELECTED_TAB)?;
        }
        let current = store.setting_strict::<u64>(NEXT_TAB)?.unwrap_or(2);
        let imported = self.tabs.iter().map(PersistedTab::id).max().unwrap_or(1);
        store.set_setting(NEXT_TAB, &current.max(imported + 1))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
