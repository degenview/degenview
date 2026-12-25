//! The app's one view of iCloud Sync: owns the sync worker, applies fetched changes on the app
//! thread, carries out the user's choices, and exposes a plain `SyncView` the interface draws.
//!
//! The pure logic is `sync::*`; this is the stateful bridge. The worker thread runs `SyncCore`
//! and never touches a store the UI holds a lock on for long. Everything that changes what the
//! user sees on screen (applying remote data, reading script files) happens in `tick`, on the app
//! thread, where those owners live.

pub mod scripts;

use crate::clock::now_ms;
use crate::host::sync::scripts::StoreScriptSink;
use crate::i18n::tr;
use crate::store::SharedStore;
use crate::store::scripts::ScriptStore;
use crate::store::sync::ConflictSummary;
use crate::sync::engine::SyncError;
use crate::sync::engine::account::{self, AccountChoice};
use crate::sync::engine::apply::{ApplyCtx, ApplyReport, apply_batch};
use crate::sync::engine::core::{Effect, PauseReason, Phase, RemoteBatch, SyncCore};
use crate::sync::engine::initial::{JoinMode, JoinSummary, finish_join, summarize};
use crate::sync::engine::scripts::scan_scripts;
use crate::sync::record::policy::Category;
use crate::sync::record::scripts::{NoScripts, ScriptCache, ScriptSink};
use crate::sync::transport::{EventSink, SyncTransport, TransportEvent, TransportFactory};
use degenview_market_core::lock::lock;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How often another Mac's changes are looked for even without a push. A fetch with nothing new
/// is one small request, so this can be short; pushes alone arrive late or not at all.
const POLL_INTERVAL: Duration = Duration::from_secs(20);
/// How often rows an older build wrote without queuing them are looked for.
const RECONCILE_INTERVAL: Duration = Duration::from_secs(5 * 60);
/// How often changed script files are looked for.
const SCRIPT_SCAN_INTERVAL: Duration = Duration::from_secs(60);
/// After a script is saved, wait this long for more edits before scanning.
const SCRIPT_SCAN_DEBOUNCE: Duration = Duration::from_secs(3);

/// What the interface asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum SyncAction {
    Enable,
    Disable,
    SyncNow,
    /// The user agreed to use the signed-in Apple Account for this database.
    ConfirmAccount,
    ChooseJoin(JoinMode),
    ResolveAccount(AccountChoice),
    SetCategory(Category, bool),
    /// Let a large delete go to iCloud.
    ConfirmHeldDeletes,
    /// Keep a large delete from reaching iCloud and the other Macs.
    KeepHeldDeletes,
    /// Dismiss the open conflicts of one kind, or all of them.
    DismissConflicts(Option<String>),
    /// Delete every DegenView record in iCloud for the account this Mac syncs with.
    DeleteCloudData,
    /// Dismiss the note about something that finished (such as the deletion).
    DismissNotice,
    /// Another Mac deleted the data in iCloud: upload this Mac's again, or stop.
    ResolveRemoteDeletion {
        reupload: bool,
    },
}

/// Something only the user can decide.
#[derive(Debug, Clone, PartialEq)]
pub enum SyncPrompt {
    /// An Apple Account is signed in; agree to use it before anything is read or sent.
    ConfirmAccount,
    /// iCloud has data (or is empty); choose how to combine it with this Mac's.
    Join(JoinSummary),
    /// A different Apple Account is signed in than the one this database syncs with.
    AccountChanged,
    /// Another Mac deleted DegenView's data in iCloud.
    RemoteDataDeleted,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SyncView {
    /// This build can sync at all; when not, the reason.
    pub unavailable: Option<String>,
    pub enabled: bool,
    pub phase: Phase,
    pub pending: usize,
    pub held: usize,
    pub blocked: usize,
    pub last_send_ms: Option<i64>,
    pub last_fetch_ms: Option<i64>,
    pub last_error: Option<String>,
    pub environment: Option<String>,
    pub device_name: Option<String>,
    pub prompt: Option<SyncPrompt>,
    pub categories: Vec<(Category, bool)>,
    pub conflicts: Vec<ConflictSummary>,
    /// iCloud confirmed that all DegenView data there was deleted at this Mac's request.
    pub cloud_deleted: bool,
    /// A deletion was asked for and iCloud has not answered yet.
    pub deleting: bool,
    /// Why the last deletion did not happen; nothing was changed.
    pub delete_error: Option<String>,
    /// Something that finished and is worth a line until dismissed.
    pub notice: Option<SyncNotice>,
}

/// A note shown on the page after something finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncNotice {
    /// All DegenView data in iCloud was deleted at this Mac's request.
    CloudDeleted,
}

impl SyncView {
    /// The last error is iCloud refusing a schema not deployed to Production yet: the page explains
    /// that instead of showing CloudKit's words.
    pub fn schema_not_deployed(&self) -> bool {
        self.last_error
            .as_deref()
            .is_some_and(crate::sync::transport::schema_not_deployed)
    }

    pub(crate) fn initial(unavailable: Option<String>) -> Self {
        Self {
            unavailable,
            enabled: false,
            phase: Phase::Off,
            pending: 0,
            held: 0,
            blocked: 0,
            last_send_ms: None,
            last_fetch_ms: None,
            last_error: None,
            environment: None,
            device_name: None,
            prompt: None,
            categories: Category::ALL.iter().map(|c| (*c, true)).collect(),
            conflicts: Vec::new(),
            cloud_deleted: false,
            deleting: false,
            delete_error: None,
            notice: None,
        }
    }
}

enum WorkerMsg {
    Event(TransportEvent),
    Applied(u64),
    Start,
    Stop,
    Restart,
    ClearPause,
    SyncNow,
    DeleteCloudData,
    Tick,
    /// Only tests end the worker early; the process exiting ends it otherwise.
    #[cfg_attr(not(test), allow(dead_code))]
    Shutdown,
}

struct Worker {
    tx: Sender<WorkerMsg>,
    #[cfg_attr(not(test), allow(dead_code))]
    handle: Option<std::thread::JoinHandle<()>>,
}

#[derive(Default)]
struct Shared {
    view: Option<SyncView>,
    effects: Vec<Effect>,
    actions: Vec<SyncAction>,
    reports: Vec<ApplyReport>,
    unsaved_scripts: HashSet<String>,
    pending_account: Option<String>,
    mismatched_account: Option<String>,
    scripts_changed_at: Option<Instant>,
    last_script_scan: Option<Instant>,
    /// When the app thread last ran `tick`: it only runs while a window is drawing.
    last_tick: Option<Instant>,
    /// Set while a fetched batch could not be saved. Its batch stays at the front of `effects`
    /// and is tried again once `not_before` has passed.
    apply_retry: Option<ApplyRetry>,
    /// Why the last attempt failed, shown until a batch applies.
    apply_error: Option<String>,
    /// Why the last thing the user asked for did not happen, shown until they ask for another.
    host_error: Option<String>,
}

struct ApplyRetry {
    attempts: u32,
    not_before: Instant,
}

/// How long to wait before saving a fetched batch again after it failed. Capped, so a fault that
/// goes away (a full disk, a locked database) is picked up soon without hammering a broken one.
fn apply_backoff(attempts: u32) -> Duration {
    #[cfg(not(test))]
    {
        Duration::from_secs(2u64.saturating_pow(attempts.min(6)).min(60))
    }
    #[cfg(test)]
    {
        Duration::from_millis(40 * u64::from(attempts.min(5)))
    }
}

/// How long the interface may go without a frame before the worker applies fetched changes itself.
/// A covered or hidden window draws nothing, and changes waiting for a frame would wait for the
/// user to look.
#[cfg(not(test))]
const UI_IDLE: Duration = Duration::from_secs(3);
#[cfg(test)]
const UI_IDLE: Duration = Duration::from_millis(300);

/// What applying fetched changes needs, shared by the app thread and the worker.
#[derive(Clone)]
struct Applier {
    store: SharedStore,
    shared: Arc<Mutex<Shared>>,
    scripts: Arc<Mutex<Option<ScriptStore>>>,
    repaint: Arc<dyn Fn() + Send + Sync>,
    /// Held by the worker from the moment it finds the interface idle until its report is in, so a
    /// frame that begins meanwhile waits for the report instead of writing over what was applied.
    idle_turn: Arc<Mutex<()>>,
}

impl Applier {
    fn apply_ctx(&self) -> Option<ApplyCtx> {
        let state = lock(&self.store).sync_state().ok().flatten()?;
        Some(ApplyCtx {
            device_id: state.device_id,
            device_name: state.device_name,
            now_ms: now_ms(),
            date: today(),
        })
    }

    /// Runs `f` with the script library as a sink (or none, when there is no library).
    fn with_scripts<R>(&self, f: impl FnOnce(&mut dyn ScriptSink) -> R) -> R {
        let unsaved = lock(&self.shared).unsaved_scripts.clone();
        let mut library = lock(&self.scripts);
        match library.as_mut() {
            Some(store) => f(&mut StoreScriptSink { store, unsaved }),
            None => f(&mut NoScripts),
        }
    }

    /// Saves one fetched batch. `Err` says why it was not saved: nothing of it was kept.
    fn apply(&self, batch: &RemoteBatch) -> Result<ApplyReport, String> {
        let ctx = self.apply_ctx().ok_or_else(|| {
            tr!("Could not read the sync state to save iCloud's changes.").to_string()
        })?;
        let report = self.with_scripts(|sink| {
            let store = lock(&self.store);
            apply_batch(&store, sink, batch, &ctx)
        });
        let report = report
            .map_err(|error| tr!("Could not save changes from iCloud: {error}", error = error))?;
        if !report.tables.is_empty() || !report.settings.is_empty() {
            (self.repaint)();
        }
        Ok(report)
    }

    /// Saves fetched batches in the order they arrived and stops at the first that fails. Returns
    /// the ids that were saved and the batches left, the failed one first.
    ///
    /// A batch that did not save must not be acknowledged: the core would move the engine's
    /// checkpoint past data this Mac never got, and it would not be fetched again. So it is kept,
    /// tried again after a growing pause, and the batches behind it wait: applying a later one
    /// first could bring back something an earlier one deleted.
    fn apply_in_order(&self, batches: Vec<RemoteBatch>) -> (Vec<u64>, Vec<RemoteBatch>) {
        if batches.is_empty() {
            return (Vec::new(), Vec::new());
        }
        let waiting = lock(&self.shared)
            .apply_retry
            .as_ref()
            .is_some_and(|retry| Instant::now() < retry.not_before);
        if waiting {
            return (Vec::new(), batches);
        }
        let mut saved = Vec::new();
        let mut batches = batches.into_iter();
        while let Some(batch) = batches.next() {
            match self.apply(&batch) {
                Ok(report) => {
                    let mut shared = lock(&self.shared);
                    shared.reports.push(report);
                    shared.apply_retry = None;
                    shared.apply_error = None;
                    saved.push(batch.id);
                }
                Err(message) => {
                    let mut shared = lock(&self.shared);
                    let attempts = shared.apply_retry.as_ref().map_or(0, |r| r.attempts) + 1;
                    shared.apply_retry = Some(ApplyRetry {
                        attempts,
                        not_before: Instant::now() + apply_backoff(attempts),
                    });
                    if let Some(view) = shared.view.as_mut() {
                        view.last_error = Some(message.clone());
                    }
                    shared.apply_error = Some(message);
                    drop(shared);
                    let mut left = vec![batch];
                    left.extend(batches);
                    return (saved, left);
                }
            }
        }
        (saved, Vec::new())
    }

    /// Puts batches that were not saved back at the front of the queue, before newer ones.
    fn requeue(&self, left: Vec<RemoteBatch>) {
        if left.is_empty() {
            return;
        }
        let mut shared = lock(&self.shared);
        let front = left.into_iter().map(Effect::RemoteChanges);
        shared.effects.splice(0..0, front);
    }
}

#[derive(Clone)]
pub struct SyncHost {
    store: SharedStore,
    factory: Option<Arc<dyn TransportFactory>>,
    shared: Arc<Mutex<Shared>>,
    worker: Arc<Mutex<Option<Worker>>>,
    script_cache: ScriptCache,
    applier: Applier,
    repaint: Arc<dyn Fn() + Send + Sync>,
    backups_dir: PathBuf,
    /// Which hardware this is; replaced in tests to stand in for another Mac.
    hardware: Arc<dyn Fn() -> Option<String> + Send + Sync>,
}

impl SyncHost {
    /// `scripts` is the user's script library (a separate handle on the same files as the Pine
    /// Studio's); `None` leaves scripts out of sync.
    pub fn new(
        store: SharedStore,
        factory: Option<Arc<dyn TransportFactory>>,
        scripts: Option<ScriptStore>,
        backups_dir: PathBuf,
        repaint: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        Self::with_hardware(
            store,
            factory,
            scripts,
            backups_dir,
            repaint,
            Arc::new(hardware_id),
        )
    }

    pub(crate) fn with_hardware(
        store: SharedStore,
        factory: Option<Arc<dyn TransportFactory>>,
        scripts: Option<ScriptStore>,
        backups_dir: PathBuf,
        repaint: Arc<dyn Fn() + Send + Sync>,
        hardware: Arc<dyn Fn() -> Option<String> + Send + Sync>,
    ) -> Self {
        let unavailable = match &factory {
            None => {
                Some(tr!("iCloud Sync is not included in this build of DegenView.").to_string())
            }
            Some(factory) => factory.environment().err(),
        };
        let shared = Arc::new(Mutex::new(Shared {
            view: Some(SyncView::initial(unavailable.clone())),
            ..Default::default()
        }));
        let scripts = Arc::new(Mutex::new(scripts));
        let host = Self {
            applier: Applier {
                store: store.clone(),
                shared: shared.clone(),
                scripts: scripts.clone(),
                repaint: repaint.clone(),
                idle_turn: Arc::default(),
            },
            store,
            factory,
            shared,
            worker: Arc::new(Mutex::new(None)),
            script_cache: ScriptCache::default(),
            repaint,
            backups_dir,
            hardware,
        };
        host.refresh_view();
        if unavailable.is_none() && host.store_enabled() {
            // A database that now runs on other hardware becomes its own device before anything
            // syncs; when that cannot be done, syncing waits rather than using the old identity.
            // (The app has normally done this already, before it loaded anything; see
            // `adopt_this_mac`.)
            match account::check_device_identity(&lock(&host.store), (host.hardware)().as_deref()) {
                Ok(_) => host.start_worker(),
                Err(error) => host.refuse_to_start(&error),
            }
        }
        host
    }

    fn refuse_to_start(&self, error: &SyncError) {
        if let Some(view) = lock(&self.shared).view.as_mut() {
            view.last_error = Some(tr!(
                "iCloud Sync did not start: could not set up this Mac ({error}).",
                error = error
            ));
        }
    }

    fn store_enabled(&self) -> bool {
        lock(&self.store).sync_enabled()
    }

    /// What the interface draws.
    pub fn view(&self) -> SyncView {
        lock(&self.shared)
            .view
            .clone()
            .unwrap_or_else(|| SyncView::initial(None))
    }

    /// Queues an action for the next `tick`; the interface never blocks on sync.
    pub fn act(&self, action: SyncAction) {
        lock(&self.shared).actions.push(action);
        (self.repaint)();
    }

    /// Text typed but not saved in the Pine Studio, which sync must never overwrite.
    pub fn set_unsaved_scripts(&self, ids: HashSet<String>) {
        lock(&self.shared).unsaved_scripts = ids;
    }

    /// A script was saved, renamed or deleted: look for changes soon.
    pub fn note_scripts_changed(&self) {
        lock(&self.shared).scripts_changed_at = Some(Instant::now());
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn shutdown(&self) {
        if let Some(mut worker) = lock(&self.worker).take() {
            let _ = worker.tx.send(WorkerMsg::Shutdown);
            if let Some(handle) = worker.handle.take() {
                let _ = handle.join();
            }
        }
    }

    // MARK: Worker

    fn sender(&self) -> Option<Sender<WorkerMsg>> {
        lock(&self.worker).as_ref().map(|worker| worker.tx.clone())
    }

    fn start_worker(&self) {
        let Some(factory) = self.factory.clone() else {
            return;
        };
        let mut guard = lock(&self.worker);
        if let Some(worker) = guard.as_ref() {
            let _ = worker.tx.send(WorkerMsg::Start);
            return;
        }
        let (tx, rx) = mpsc::channel::<WorkerMsg>();
        let sink: EventSink = {
            let tx = tx.clone();
            Arc::new(move |event| {
                let _ = tx.send(WorkerMsg::Event(event));
            })
        };
        let transport = factory.create(sink);
        let mut core = SyncCore::new(self.store.clone(), transport, Box::new(now_ms));
        core.set_script_cache(self.script_cache.clone());
        let shared = self.shared.clone();
        let store = self.store.clone();
        let repaint = self.repaint.clone();
        let applier = self.applier.clone();
        let handle = std::thread::Builder::new()
            .name("degenview-sync".into())
            .spawn(move || run_worker(core, rx, shared, store, repaint, applier))
            .ok();
        *guard = Some(Worker { tx, handle });
        drop(guard);
        if let Some(tx) = self.sender() {
            let _ = tx.send(WorkerMsg::Start);
        }
    }

    fn tell(&self, message: WorkerMsg) {
        if let Some(tx) = self.sender() {
            let _ = tx.send(message);
        }
    }

    // MARK: App thread

    /// Carries out queued actions, applies fetched changes, and refreshes what the interface
    /// shows. Returns what was applied so the app can reload the stores it holds in memory, which it
    /// has to do before it writes any of them.
    pub fn tick(&self) -> Vec<ApplyReport> {
        lock(&self.shared).last_tick = Some(Instant::now());
        // The worker applies nothing more from here on; what it is applying now is waited for.
        drop(lock(&self.applier.idle_turn));
        let actions = std::mem::take(&mut lock(&self.shared).actions);
        for action in actions {
            self.run(action);
        }
        let effects = std::mem::take(&mut lock(&self.shared).effects);
        let mut remote = Vec::new();
        for effect in effects {
            match effect {
                Effect::RemoteChanges(batch) => remote.push(batch),
                Effect::NeedsBinding { user_hash } => {
                    lock(&self.shared).pending_account = Some(user_hash);
                }
                Effect::AccountMismatch { user_hash } => {
                    lock(&self.shared).mismatched_account = Some(user_hash);
                }
            }
        }
        // Only what was saved is acknowledged; the rest is tried again on a later frame.
        let (saved, left) = self.applier.apply_in_order(remote);
        for id in saved {
            self.tell(WorkerMsg::Applied(id));
        }
        self.applier.requeue(left);
        // iCloud confirmed the deletion this Mac asked for: forget the binding and stop.
        let confirmed = lock(&self.shared)
            .view
            .as_ref()
            .is_some_and(|view| view.cloud_deleted);
        if confirmed {
            // iCloud has deleted the data. Forgetting the binding here must work before this says
            // so: otherwise the next launch would create the zone and upload it all again. If it
            // fails, `cloud_deleted` stays set and the next frame tries again.
            let result = account::after_cloud_delete(&lock(&self.store));
            if self
                .guard(
                    |error| {
                        tr!(
                            "Could not finish deleting iCloud data: {error}",
                            error = error
                        )
                    },
                    result,
                )
                .is_some()
            {
                self.tell(WorkerMsg::Stop);
                if let Some(view) = lock(&self.shared).view.as_mut() {
                    view.cloud_deleted = false;
                    view.deleting = false;
                    view.notice = Some(SyncNotice::CloudDeleted);
                }
            }
        }
        self.scan_scripts_if_due();
        self.refresh_view();
        std::mem::take(&mut lock(&self.shared).reports)
    }

    fn scan_scripts_if_due(&self) {
        if self.sender().is_none() || !self.store_enabled() {
            return;
        }
        let due = {
            let mut shared = lock(&self.shared);
            let debounced = shared
                .scripts_changed_at
                .is_some_and(|at| at.elapsed() >= SCRIPT_SCAN_DEBOUNCE);
            let periodic = shared
                .last_script_scan
                .is_none_or(|at| at.elapsed() >= SCRIPT_SCAN_INTERVAL);
            if debounced || periodic {
                shared.scripts_changed_at = None;
                shared.last_script_scan = Some(Instant::now());
                true
            } else {
                false
            }
        };
        if !due {
            return;
        }
        // Until the first-time merge has run, scripts are not queued: it decides what goes where.
        let ready = lock(&self.store)
            .sync_state()
            .ok()
            .flatten()
            .is_some_and(|s| s.initial_sync_done);
        if !ready {
            return;
        }
        let queued = self.applier.with_scripts(|sink| {
            let store = lock(&self.store);
            scan_scripts(&store, sink, &self.script_cache)
        });
        if queued.is_ok_and(|done| done.upserts + done.deletes > 0) {
            self.tell(WorkerMsg::Tick);
        }
    }

    /// A database write the user's choice depends on. When it fails nothing else happens: the
    /// worker is not told, the page says why, and the choice can be made again.
    fn guard<T, E: std::fmt::Display>(
        &self,
        failure: impl FnOnce(String) -> String,
        result: Result<T, E>,
    ) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(error) => {
                let message = failure(error.to_string());
                let mut shared = lock(&self.shared);
                if let Some(view) = shared.view.as_mut() {
                    view.last_error = Some(message.clone());
                }
                shared.host_error = Some(message);
                None
            }
        }
    }

    fn run(&self, action: SyncAction) {
        lock(&self.shared).host_error = None;
        match action {
            SyncAction::Enable => self.enable(),
            SyncAction::Disable => {
                let result = account::disable(&lock(&self.store));
                if self
                    .guard(
                        |error| tr!("Could not turn iCloud Sync off: {error}", error = error),
                        result,
                    )
                    .is_some()
                {
                    self.tell(WorkerMsg::Stop);
                }
            }
            SyncAction::SyncNow => {
                self.tell(WorkerMsg::SyncNow);
                self.note_scripts_changed();
            }
            SyncAction::ConfirmAccount => {
                let hash = lock(&self.shared).pending_account.take();
                if let Some(hash) = hash {
                    let result = account::bind(&lock(&self.store), &hash, now_ms());
                    if self
                        .guard(
                            |error| tr!("Could not use this Apple Account: {error}", error = error),
                            result,
                        )
                        .is_some()
                    {
                        self.tell(WorkerMsg::Restart);
                    } else {
                        // Still waiting for the answer: the user can agree again.
                        lock(&self.shared).pending_account = Some(hash);
                    }
                }
            }
            SyncAction::ChooseJoin(mode) => self.join(mode),
            SyncAction::ResolveAccount(choice) => self.resolve_account(choice),
            SyncAction::SetCategory(category, on) => {
                let store = lock(&self.store);
                let saved = store.set_category_enabled(category, on);
                if self
                    .guard(
                        |error| tr!("Could not save that choice: {error}", error = error),
                        saved,
                    )
                    .is_none()
                {
                    return;
                }
                if on {
                    let found = store.reconcile_stored();
                    self.guard(
                        |error| {
                            tr!(
                                "Could not look for changes made on this Mac: {error}",
                                error = error
                            )
                        },
                        found,
                    );
                }
                drop(store);
                if on {
                    // Records held back while it was off, and script changes made meanwhile.
                    let empty = crate::sync::engine::core::RemoteBatch {
                        id: 0,
                        records: Vec::new(),
                        deletions: Vec::new(),
                    };
                    if let Ok(report) = self.applier.apply(&empty) {
                        lock(&self.shared).reports.push(report);
                    }
                    self.note_scripts_changed();
                    self.tell(WorkerMsg::Tick);
                }
            }
            SyncAction::ConfirmHeldDeletes => {
                let result = lock(&self.store).release_held();
                if self
                    .guard(
                        |error| tr!("Could not send those deletions: {error}", error = error),
                        result,
                    )
                    .is_some()
                {
                    self.tell(WorkerMsg::Tick);
                }
            }
            SyncAction::KeepHeldDeletes => {
                let result = lock(&self.store).drop_held();
                self.guard(
                    |error| {
                        tr!(
                            "Could not keep those items in iCloud: {error}",
                            error = error
                        )
                    },
                    result,
                );
            }
            SyncAction::DismissConflicts(kind) => {
                let result = lock(&self.store).dismiss_conflicts(kind.as_deref(), now_ms());
                self.guard(
                    |error| tr!("Could not dismiss those notes: {error}", error = error),
                    result,
                );
            }
            SyncAction::DeleteCloudData => {
                // Show progress at once rather than after the worker's next pass.
                if let Some(view) = lock(&self.shared).view.as_mut() {
                    view.deleting = true;
                    view.delete_error = None;
                    view.notice = None;
                }
                self.tell(WorkerMsg::DeleteCloudData);
            }
            SyncAction::DismissNotice => {
                if let Some(view) = lock(&self.shared).view.as_mut() {
                    view.notice = None;
                }
            }
            SyncAction::ResolveRemoteDeletion { reupload } => {
                let result = account::resolve_remote_deletion(&lock(&self.store), reupload);
                if self
                    .guard(
                        |error| tr!("Could not act on that choice: {error}", error = error),
                        result,
                    )
                    .is_none()
                {
                    return;
                }
                if reupload {
                    self.tell(WorkerMsg::ClearPause);
                    self.tell(WorkerMsg::Restart);
                } else {
                    self.tell(WorkerMsg::Stop);
                }
            }
        }
    }

    fn enable(&self) {
        let Some(factory) = &self.factory else { return };
        let Ok(environment) = factory.environment() else {
            return;
        };
        let enabled = account::enable(
            &lock(&self.store),
            &device_name(),
            &hardware_hash_to_store(),
            &environment,
        );
        if self
            .guard(
                |error| tr!("Could not turn iCloud Sync on: {error}", error = error),
                enabled,
            )
            .is_none()
        {
            return;
        }
        let identity =
            account::check_device_identity(&lock(&self.store), (self.hardware)().as_deref());
        if self
            .guard(
                |error| {
                    tr!(
                        "Could not set up this Mac for iCloud Sync: {error}",
                        error = error
                    )
                },
                identity,
            )
            .is_none()
        {
            return;
        }
        self.start_worker();
    }

    fn join(&self, mode: JoinMode) {
        let Some(ctx) = self.applier.apply_ctx() else {
            return;
        };
        let backups = self.backups_dir.clone();
        let cache = self.script_cache.clone();
        let outcome = self.applier.with_scripts(|sink| {
            let store = lock(&self.store);
            finish_join(&store, sink, &cache, mode, &backups, &ctx)
        });
        match self.guard(
            |error| {
                tr!(
                    "Could not combine this Mac's data with iCloud's: {error}",
                    error = error
                )
            },
            outcome,
        ) {
            Some(outcome) => lock(&self.shared).reports.push(outcome.report),
            // The choice stays open; nothing was stopped or started.
            None => return,
        }
        if mode == JoinMode::KeepLocalOnly {
            self.tell(WorkerMsg::Stop);
        } else {
            self.tell(WorkerMsg::Tick);
        }
    }

    fn resolve_account(&self, choice: AccountChoice) {
        let Some(hash) = lock(&self.shared).mismatched_account.take() else {
            return;
        };
        let resolution = account::resolve_account_change(
            &lock(&self.store),
            choice,
            &hash,
            &self.backups_dir,
            now_ms(),
        );
        match self.guard(
            |error| {
                tr!(
                    "Could not switch to that Apple Account: {error}",
                    error = error
                )
            },
            resolution,
        ) {
            Some(resolution) if resolution.needs_join => {
                self.tell(WorkerMsg::ClearPause);
                self.tell(WorkerMsg::Restart);
            }
            Some(_) => self.tell(WorkerMsg::Stop),
            None => {
                // Still the same question: the user can choose again.
                lock(&self.shared).mismatched_account = Some(hash);
            }
        }
    }

    // MARK: View

    fn refresh_view(&self) {
        let (state, conflicts, status) = {
            let store = lock(&self.store);
            (
                store.sync_state().ok().flatten(),
                store.open_conflicts().unwrap_or_default(),
                store.outbox().unwrap_or_default(),
            )
        };
        let mut shared = lock(&self.shared);
        let Some(mut view) = shared.view.take() else {
            return;
        };
        let before = (
            view.pending,
            view.held,
            view.blocked,
            view.conflicts.len(),
            view.last_send_ms,
            view.last_fetch_ms,
            view.enabled,
            view.prompt.clone(),
        );
        view.enabled = state.as_ref().is_some_and(|s| s.enabled);
        view.environment = state.as_ref().and_then(|s| s.environment.clone());
        view.device_name = state.as_ref().map(|s| s.device_name.clone());
        view.last_send_ms = state.as_ref().and_then(|s| s.last_send_ms);
        view.last_fetch_ms = state.as_ref().and_then(|s| s.last_fetch_ms);
        use crate::store::sync::OutboxState;
        view.pending = status
            .iter()
            .filter(|r| r.state == OutboxState::Pending)
            .count();
        view.held = status
            .iter()
            .filter(|r| r.state == OutboxState::Held)
            .count();
        view.blocked = status
            .iter()
            .filter(|r| r.state == OutboxState::Blocked)
            .count();
        view.conflicts = conflicts;
        let off = lock(&self.store).disabled_categories();
        view.categories = Category::ALL
            .iter()
            .map(|c| (*c, !off.contains(c)))
            .collect();
        if !view.enabled {
            view.phase = Phase::Off;
            view.prompt = None;
        }
        let pending_account = shared.pending_account.is_some();
        let mismatched = shared.mismatched_account.is_some();
        drop(shared);

        view.prompt = if !view.enabled {
            None
        } else if mismatched || matches!(view.phase, Phase::Paused(PauseReason::AccountChanged)) {
            Some(SyncPrompt::AccountChanged)
        } else if matches!(view.phase, Phase::Paused(PauseReason::RemoteDataDeleted)) {
            Some(SyncPrompt::RemoteDataDeleted)
        } else if pending_account {
            Some(SyncPrompt::ConfirmAccount)
        } else if view.phase == Phase::AwaitingJoin {
            let local_scripts = self
                .applier
                .with_scripts(|sink| sink.all().map_or(0, |all| all.len()));
            let summary = summarize(&lock(&self.store), local_scripts).ok();
            summary.map(SyncPrompt::Join)
        } else {
            None
        };
        let after = (
            view.pending,
            view.held,
            view.blocked,
            view.conflicts.len(),
            view.last_send_ms,
            view.last_fetch_ms,
            view.enabled,
            view.prompt.clone(),
        );
        lock(&self.shared).view = Some(view);
        // The worker sets the phase on its own while these are read here, so a frame can show a
        // new phase beside an old count ("Up to date", "10 changes waiting"); one more frame fixes it.
        if before != after {
            (self.repaint)();
        }
    }
}

fn run_worker<T: SyncTransport>(
    mut core: SyncCore<T>,
    rx: mpsc::Receiver<WorkerMsg>,
    shared: Arc<Mutex<Shared>>,
    store: SharedStore,
    repaint: Arc<dyn Fn() + Send + Sync>,
    applier: Applier,
) {
    // CloudKit pushes wake the engine, but a Developer ID app cannot rely on them alone: also look
    // for other Macs' changes every few minutes.
    let mut last_poll = Instant::now();
    let mut last_reconcile = Instant::now();
    let mut shown_phase = None;
    loop {
        let message = rx.recv_timeout(Duration::from_secs(1));
        if last_reconcile.elapsed() >= RECONCILE_INTERVAL {
            last_reconcile = Instant::now();
            last_poll = last_reconcile;
            core.request_sync();
        } else if last_poll.elapsed() >= POLL_INTERVAL {
            last_poll = Instant::now();
            core.poll();
        }
        let mut effects = Vec::new();
        match message {
            Ok(WorkerMsg::Event(event)) => effects = core.handle(event),
            Ok(WorkerMsg::Applied(id)) => core.remote_applied(id),
            Ok(WorkerMsg::Start) => core.start(),
            Ok(WorkerMsg::Stop) => core.stop(),
            Ok(WorkerMsg::Restart) => {
                core.stop();
                core.start();
            }
            Ok(WorkerMsg::ClearPause) => core.clear_pause(),
            Ok(WorkerMsg::SyncNow) => core.request_sync(),
            Ok(WorkerMsg::DeleteCloudData) => core.delete_cloud_data(),
            Ok(WorkerMsg::Tick) | Err(RecvTimeoutError::Timeout) => core.tick(),
            Ok(WorkerMsg::Shutdown) | Err(RecvTimeoutError::Disconnected) => {
                core.stop();
                return;
            }
        }
        effects.extend(core.take_effects());
        let status = core.status();
        {
            let mut shared = lock(&shared);
            let apply_error = shared
                .apply_error
                .clone()
                .or_else(|| shared.host_error.clone());
            // A change of status is something to draw: without a frame the page keeps showing the
            // old one (a join prompt that has been answered, "Syncing…" long after it finished).
            let phase_changed = shown_phase != Some(status.phase);
            shown_phase = Some(status.phase);
            let had_effects = !effects.is_empty() || phase_changed;
            shared.effects.extend(effects);
            if let Some(view) = shared.view.as_mut() {
                view.phase = status.phase;
                view.last_error = status.last_error.clone().or_else(|| apply_error.clone());
                view.cloud_deleted = status.cloud_deleted;
                view.deleting = status.cloud_deleting;
                view.delete_error = status.cloud_delete_error.clone();
            }
            if had_effects {
                drop(shared);
                repaint();
            }
        }
        apply_while_ui_is_idle(&mut core, &shared, &applier);
        let _ = &store;
    }
}

/// With no window drawing, nothing on the app thread would apply what was fetched. The interface
/// cannot write while it draws nothing, so the worker applies it; the app thread reloads what it
/// holds in memory from the reports on its first frame back.
fn apply_while_ui_is_idle<T: SyncTransport>(
    core: &mut SyncCore<T>,
    shared: &Mutex<Shared>,
    applier: &Applier,
) {
    let _turn = lock(&applier.idle_turn);
    let batches: Vec<RemoteBatch> = {
        let mut shared = lock(shared);
        let idle = shared
            .last_tick
            .is_some_and(|tick| tick.elapsed() > UI_IDLE);
        if !idle {
            return;
        }
        let (remote, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut shared.effects)
            .into_iter()
            .partition(|effect| matches!(effect, Effect::RemoteChanges(_)));
        shared.effects = rest;
        remote
            .into_iter()
            .filter_map(|effect| match effect {
                Effect::RemoteChanges(batch) => Some(batch),
                _ => None,
            })
            .collect()
    };
    let (saved, left) = applier.apply_in_order(batches);
    for id in saved {
        core.remote_applied(id);
    }
    applier.requeue(left);
    let more = core.take_effects();
    if !more.is_empty() {
        lock(shared).effects.extend(more);
    }
}

/// `YYYY-MM-DD` of today, UTC, for naming conflict copies.
fn today() -> String {
    let days = now_ms().div_euclid(86_400_000);
    // Civil-from-days (Howard Hinnant), so no date crate is needed.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    format!("{year:04}-{month:02}-{day:02}")
}

/// What this Mac is called in the interface and in conflict copies.
pub fn device_name() -> String {
    #[cfg(target_os = "macos")]
    if let Ok(output) = std::process::Command::new("scutil")
        .args(["--get", "ComputerName"])
        .output()
    {
        let name = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !name.is_empty() {
            return name;
        }
    }
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .unwrap_or_else(|_| "This Mac".to_string())
}

/// A stable identifier for this computer, hashed; `None` where it cannot be read. A failure to read
/// it must not look like a different Mac, so callers compare nothing then.
pub fn hardware_id() -> Option<String> {
    #[cfg(target_os = "macos")]
    if let Ok(output) = std::process::Command::new("ioreg")
        .args(["-rd1", "-c", "IOPlatformExpertDevice"])
        .output()
    {
        let text = String::from_utf8_lossy(&output.stdout);
        if let Some(uuid) = text
            .lines()
            .find(|line| line.contains("IOPlatformUUID"))
            .and_then(|line| line.split('"').nth(3))
        {
            return Some(crate::model::encoding::sha256_hex(uuid.as_bytes()));
        }
    }
    None
}

/// What is stored when turning sync on: the identifier, or a marked stand-in made from the name.
fn hardware_hash_to_store() -> String {
    hardware_id().unwrap_or_else(|| {
        format!(
            "{}{}",
            account::NAME_HASH_PREFIX,
            crate::model::encoding::sha256_hex(device_name().as_bytes())
        )
    })
}

/// Before the app loads anything: if this database was copied to other hardware, take it over now,
/// while no engine or window holds the ids that are about to change.
pub fn adopt_this_mac(store: &SharedStore) {
    let store = lock(store);
    if !store.sync_enabled() {
        return;
    }
    if let Err(error) = account::check_device_identity(&store, hardware_id().as_deref()) {
        eprintln!("DegenView: could not check which Mac this database belongs to: {error}");
    }
}

#[cfg(test)]
mod tests;
