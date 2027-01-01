//! The sync state machine. It owns no threads and talks to no network: the host feeds it
//! `TransportEvent`s and calls `tick`, and it answers with `TransportCommand`s on the transport
//! and `Effect`s for the host. That keeps every rule here testable against `MockCloud`.
//!
//! Invariants it maintains:
//! * Nothing uploads unless sync is on, the iCloud account matches the one this database is
//!   bound to, and the first-time merge has finished.
//! * An outbox entry is removed only when the cloud accepted that exact entry (`seq`).
//! * A fetched change is applied locally before the engine checkpoint that covers it is saved.
//! * The status is never `UpToDate` while anything is waiting to upload.

mod catch_up;
mod dataset;
mod fetch;
mod sent;
mod status;
mod upload;
mod zone;

pub(in crate::sync) use dataset::dataset_id_of;

use self::dataset::DATASET_SEQ;
use self::zone::delete_failure_text;
use super::outbox::{Disposition, classify};
use crate::store::SharedStore;
use crate::store::sync::SyncState;
use crate::sync::record::policy::EntityKind;
use crate::sync::record::{RecordName, SyncRecord};
use crate::sync::transport::{
    AccountChange, AccountStatus, ErrorKind, SyncTransport, TransportCommand, TransportEvent,
};
use degenview_market_core::lock::lock;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// A Mac that has not fetched for this long starts from scratch: its checkpoint is not trusted.
const STALE_AFTER_MS: i64 = 60 * 24 * 60 * 60 * 1_000;

/// The version that last gave the blocked changes another try.
pub const BLOCKED_RETRIED_BY: &str = "sync.blocked_retried_by";

const SCAN_LOCAL: &str = "look for changes made on this Mac";

/// A batch id that is never acknowledged; see `SyncCore::hold_checkpoint`.
const CHECKPOINT_HELD: u64 = u64::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseReason {
    /// Another Apple Account is signed in; nothing moves until the user chooses.
    AccountChanged,
    /// The cloud data was deleted elsewhere.
    RemoteDataDeleted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Off,
    CheckingAccount,
    /// An iCloud account is signed in but this database is not bound to it yet.
    NeedsSetup,
    /// Bound, and iCloud's data has been read; waiting for the user to choose how to combine it
    /// with this Mac's before anything is applied or uploaded.
    AwaitingJoin,
    Ready,
    Syncing,
    UpToDate,
    WaitingForNetwork,
    WaitingForAccount,
    Paused(PauseReason),
    /// Held, blocked or conflicted items need the user.
    NeedsAttention,
    Error(ErrorKind),
}

/// A fetched record that passed validation, ready for the apply layer.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteRecord {
    pub record: SyncRecord,
    pub value: Value,
    pub system_fields: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RemoteBatch {
    pub id: u64,
    pub records: Vec<RemoteRecord>,
    pub deletions: Vec<RecordName>,
}

/// What the host must do on the core's behalf.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Apply on the app thread, then call `remote_applied(batch.id)`.
    RemoteChanges(RemoteBatch),
    /// An account is signed in but this database has none bound: ask the user.
    NeedsBinding { user_hash: String },
    /// A different account than the bound one: ask the user.
    AccountMismatch { user_hash: String },
}

/// What the UI shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub phase: Phase,
    pub pending: usize,
    pub held: usize,
    pub blocked: usize,
    pub conflicts: usize,
    pub last_send_ms: Option<i64>,
    pub last_fetch_ms: Option<i64>,
    pub last_error: Option<String>,
    /// iCloud confirmed that this Mac's request to delete all DegenView data there is done.
    pub cloud_deleted: bool,
    /// A deletion was requested and iCloud has not answered yet.
    pub cloud_deleting: bool,
    /// Why the requested deletion did not happen. Nothing was changed.
    pub cloud_delete_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Account {
    Unknown,
    Unavailable,
    Available(String),
}

#[derive(Debug, Clone)]
struct Inflight {
    kind: EntityKind,
    sync_id: String,
    hash: Option<String>,
    /// What was sent, to become the common ancestor of the next three-way merge once accepted.
    payload: Option<Vec<u8>>,
}

pub struct SyncCore<T: SyncTransport> {
    store: SharedStore,
    transport: T,
    clock: Box<dyn Fn() -> i64 + Send>,
    started: bool,
    account: Account,
    network_up: bool,
    inflight: HashMap<i64, Inflight>,
    fetch_in_flight: bool,
    /// Engines asked for and not yet ready. While any is, what arrives is from a replaced one;
    /// each answers once, so two replacements in a row take two answers.
    engines_starting: u32,
    /// The id the next fetch is asked under, and the oldest one whose answer still counts.
    next_fetch: u64,
    first_counted_fetch: u64,
    /// When the fetch in flight was asked for, so one that never reports back cannot block every
    /// later fetch.
    fetch_started_ms: i64,
    /// The fetch in flight is a background poll: the status does not flicker to \"Syncing…\" for it.
    quiet_fetch: bool,
    /// A fetch ran to the end since the checkpoint was last dropped.
    fetch_completed: bool,
    /// The oldest fetch not yet answered: its id, and the queue position when it was asked for.
    /// Neither it nor a later one can tell this Mac anything about what was queued after that.
    fetch_mark: Option<(u64, i64)>,
    /// `fetch_mark` of the last fetch that ran to the end, and of the last one whose changes are
    /// all applied. Deletes queued up to the latter may be sent.
    fetched_through: i64,
    applied_through: i64,
    /// How many requests for a fetch from the start (see `Store::refetch_owed`) the running
    /// engine is fetching for; zero when it is not.
    refetch_serving: u64,
    initial_fetch_done: bool,
    last_error: Option<(ErrorKind, String)>,
    /// Which operation `last_error` is about, when it is a database error.
    store_error_what: Option<&'static str>,
    /// Sends in a row the engine could not carry out at all, and when the next may start.
    send_failures: i64,
    send_hold_until_ms: i64,
    /// Uploads in a row that failed for no reason the engine recognises. A few are noise; a run of
    /// them is something the user should be told about.
    failure_streak: u32,
    /// Why the latest fetch failed, and how many have failed in a row. A fetch that succeeds
    /// forgets both; an upload that succeeds says nothing about them.
    fetch_error: Option<(ErrorKind, String)>,
    fetch_failures: u32,
    pause: Option<PauseReason>,
    /// Batches handed to the host and not yet applied, each with the records it removes.
    unapplied: HashMap<u64, Vec<RecordName>>,
    pending_state: Option<Vec<u8>>,
    next_batch: u64,
    reconcile_needed: bool,
    effects: Vec<Effect>,
    scripts: Option<crate::sync::record::scripts::ScriptCache>,
    /// A requested deletion of all data in iCloud: asked for, then confirmed.
    cloud_delete: CloudDelete,
    /// While catching up from scratch (an expired checkpoint, or a Mac that has been away for
    /// months): the names iCloud is known to hold, listed by a fetch or saved by this Mac. iCloud does not replay deletions to a device that
    /// old, so whatever it no longer lists was deleted while this Mac was away.
    stale_seen: Option<HashSet<String>>,
    /// An upload found no zone: judged when the first fetch asked from then on has ended.
    zone_check: Option<u64>,
    /// The id this Mac wants to put in iCloud, while it has not been accepted.
    dataset_candidate: Option<String>,
    dataset_inflight: bool,
    /// The number the attempt in flight, or the last one, went out under.
    dataset_seq: i64,
    dataset_retry_ms: i64,
    /// Why the last requested deletion failed.
    cloud_delete_error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CloudDelete {
    Idle,
    Requested,
    Confirmed,
    Failed,
}

impl<T: SyncTransport> SyncCore<T> {
    pub fn new(store: SharedStore, transport: T, clock: Box<dyn Fn() -> i64 + Send>) -> Self {
        Self {
            store,
            transport,
            clock,
            started: false,
            account: Account::Unknown,
            network_up: true,
            inflight: HashMap::new(),
            fetch_in_flight: false,
            engines_starting: 0,
            next_fetch: 1,
            first_counted_fetch: 1,
            fetch_started_ms: 0,
            quiet_fetch: false,
            fetch_completed: false,
            fetch_mark: None,
            fetched_through: 0,
            applied_through: 0,
            refetch_serving: 0,
            initial_fetch_done: false,
            last_error: None,
            store_error_what: None,
            send_failures: 0,
            send_hold_until_ms: 0,
            failure_streak: 0,
            fetch_error: None,
            fetch_failures: 0,
            pause: None,
            unapplied: HashMap::new(),
            pending_state: None,
            next_batch: 1,
            reconcile_needed: false,
            effects: Vec::new(),
            scripts: None,
            cloud_delete: CloudDelete::Idle,
            stale_seen: None,
            zone_check: None,
            dataset_candidate: None,
            dataset_inflight: false,
            dataset_seq: DATASET_SEQ,
            dataset_retry_ms: 0,
            cloud_delete_error: None,
        }
    }

    /// Where uploads of script files read their content from; see `scripts::scan_scripts`.
    pub fn set_script_cache(&mut self, cache: crate::sync::record::scripts::ScriptCache) {
        self.scripts = Some(cache);
    }

    #[cfg(test)]
    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }

    fn now(&self) -> i64 {
        (self.clock)()
    }

    fn state(&self) -> Option<SyncState> {
        lock(&self.store).sync_state().ok().flatten()
    }

    // MARK: Lifecycle

    /// Starts the engine if sync is on. Safe to call repeatedly.
    pub fn start(&mut self) {
        let Some(state) = self.state() else { return };
        if !state.enabled || self.started {
            return;
        }
        self.started = true;
        // A pause is this session's: only an unanswered question about deleted data outlasts it.
        self.pause = lock(&self.store)
            .cloud_data_deleted()
            .then_some(PauseReason::RemoteDataDeleted);
        let dated = lock(&self.store)
            .date_cloud_versions(|system_fields| self.transport.server_modified(system_fields));
        if let Err(error) = dated {
            self.note_store_error("read when items were saved to iCloud", &error);
        }
        // Records an earlier launch had to set aside (a kind, schema or value it did not know)
        // are looked at again, now that this one may.
        let waiting = {
            let store = lock(&self.store);
            let mut reasons = vec![
                super::apply::UNKNOWN_TYPE,
                super::apply::NEWER_SCHEMA,
                super::apply::LOCAL_UNREADABLE,
                super::apply::DELETE_PENDING,
            ];
            let seen_by = store.setting::<String>(super::apply::INVALID_SEEN_BY);
            if seen_by.as_deref() != Some(env!("CARGO_PKG_VERSION")) {
                reasons.push(super::apply::INVALID);
            }
            store.inbox_count(&reasons).is_ok_and(|waiting| waiting > 0)
        };
        if state.initial_sync_done && waiting {
            self.apply_waiting_records();
        }
        self.retry_blocked_after_update();
        // An older build running beside this one (or before it) writes rows without queuing them.
        self.reconcile_needed = true;
        // The checkpoint is only valid for the account it was saved under, and only trusted if
        // this Mac has fetched recently.
        let away = state
            .last_fetch_ms
            .is_some_and(|last| self.now() - last > STALE_AFTER_MS);
        let again = away || lock(&self.store).refetch_owed() > 0;
        if again && state.initial_sync_done {
            self.begin_catch_up();
        }
        self.refetch_serving = lock(&self.store).refetch_owed();
        self.fetch_completed = false;
        let engine_state = match (&state.engine_state, &state.engine_state_account_hash) {
            (Some(bytes), Some(owner)) if state.account_hash.as_ref() == Some(owner) && !again => {
                Some(bytes.clone())
            }
            _ => None,
        };
        self.engines_starting += 1;
        self.transport.send(TransportCommand::Start {
            zone: state.zone_name,
            engine_state,
        });
        self.transport.send(TransportCommand::AccountCheck);
    }

    /// A change an earlier version gave up on gets one more try from each new one: the reason may
    /// have been that version's.
    fn retry_blocked_after_update(&mut self) {
        let version = env!("CARGO_PKG_VERSION").to_string();
        let result = {
            let store = lock(&self.store);
            if store.setting::<String>(BLOCKED_RETRIED_BY).as_ref() == Some(&version) {
                return;
            }
            store
                .unblock_outbox()
                .and_then(|()| store.set_setting(BLOCKED_RETRIED_BY, &version))
        };
        if let Err(error) = result {
            self.note_store_error("try blocked changes again", &error);
        }
    }

    pub fn stop(&mut self) {
        if self.started {
            self.transport.send(TransportCommand::Stop);
        }
        self.started = false;
        self.cloud_delete = CloudDelete::Idle;
        self.cloud_delete_error = None;
        self.account = Account::Unknown;
        self.forget_inflight();
        self.forget_fetches();
    }

    /// Resumes after the user resolved a pause.
    pub fn clear_pause(&mut self) {
        self.pause = None;
        self.reconcile_needed = true;
    }

    /// "Sync Now": fetch and upload, without discarding or resetting anything.
    pub fn request_sync(&mut self) {
        // The worker also calls this on its five-minute poll, so rows an older build wrote without
        // queuing them are found within one interval.
        self.reconcile_needed = true;
        self.request_fetch();
        self.pump();
    }

    /// Looks for other Macs' changes without scanning local rows. CloudKit pushes reach a
    /// Developer ID app only now and then, so the host calls this often.
    pub fn poll(&mut self) {
        self.start_fetch(true);
    }

    /// Periodic housekeeping: retry due entries and pick up local changes.
    pub fn tick(&mut self) {
        if self.reconcile_needed && self.can_sync() {
            self.reconcile_needed = false;
            let result = lock(&self.store).reconcile_stored();
            match result {
                Ok(_) => self.clear_store_error(SCAN_LOCAL),
                Err(error) => {
                    // Local changes made outside the write hook are not queued yet: look again.
                    self.reconcile_needed = true;
                    self.note_store_error(SCAN_LOCAL, &error);
                }
            }
        }
        self.pump();
    }

    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    // MARK: Database errors

    /// A database write or read this session needed failed. Say so (the status line shows it),
    /// and carry on: the caller decides whether the work is retried or the checkpoint is held.
    fn note_store_error(&mut self, what: &'static str, error: &impl std::fmt::Display) {
        self.last_error = Some((ErrorKind::Storage, format!("Could not {what}: {error}")));
        self.store_error_what = Some(what);
    }

    /// The operation that failed as `what` worked again. Only its own message goes: another
    /// operation's failure, or an unrelated upload error, is still true.
    fn clear_store_error(&mut self, what: &'static str) {
        if self.store_error_what == Some(what)
            && matches!(self.last_error, Some((ErrorKind::Storage, _)))
        {
            self.last_error = None;
            self.store_error_what = None;
        }
    }

    // MARK: Gates

    fn bound_account(&self) -> bool {
        let Account::Available(hash) = &self.account else {
            return false;
        };
        self.state()
            .is_some_and(|state| state.account_hash.as_deref() == Some(hash.as_str()))
    }

    fn can_sync(&self) -> bool {
        self.started && self.pause.is_none() && self.network_up && self.bound_account()
    }

    fn can_upload(&self) -> bool {
        self.can_sync()
            && self
                .state()
                .is_some_and(|s| s.enabled && s.initial_sync_done)
    }

    // MARK: Events

    pub fn handle(&mut self, event: TransportEvent) -> Vec<Effect> {
        match event {
            TransportEvent::Ready => {
                self.engines_starting = self.engines_starting.saturating_sub(1)
            }
            TransportEvent::Account(status) => self.on_account(status),
            TransportEvent::AccountChange(change) => self.on_account_change(change),
            TransportEvent::Fetched { records, deletions } => self.on_fetched(records, deletions),
            TransportEvent::State(bytes) => self.on_state(bytes),
            TransportEvent::Sent {
                saved,
                deleted,
                failed,
            } => self.on_sent(saved, deleted, failed),
            TransportEvent::Zone(event) => self.on_zone(event),
            TransportEvent::FetchComplete { id } => self.on_fetch_complete(id),
            TransportEvent::ZoneDeleted => {
                if self.cloud_delete == CloudDelete::Requested {
                    self.cloud_delete = CloudDelete::Confirmed;
                }
            }
            TransportEvent::Network { available } => {
                self.network_up = available;
                if available {
                    self.last_error = self
                        .last_error
                        .take()
                        .filter(|(kind, _)| *kind != ErrorKind::Network);
                    self.request_fetch();
                }
            }
            TransportEvent::Error { kind, message } => self.on_error(kind, message),
            TransportEvent::FetchFailed { id, kind, message } => {
                self.on_fetch_failed(id, kind, message)
            }
            TransportEvent::SendFailed { kind, message } => self.on_send_failed(kind, message),
        }
        self.pump();
        self.take_effects()
    }

    fn on_account(&mut self, status: AccountStatus) {
        match status {
            AccountStatus::Available { user_hash } => self.on_available(user_hash),
            AccountStatus::NoAccount
            | AccountStatus::Restricted
            | AccountStatus::CouldNotDetermine
            | AccountStatus::TemporarilyUnavailable => self.account = Account::Unavailable,
        }
    }

    fn on_account_change(&mut self, change: AccountChange) {
        // The engine forgets what it had staged on any account change; the outbox is the record.
        self.forget_inflight();
        self.forget_fetches();
        self.forget_fetch_failures();
        match change {
            AccountChange::SignOut => self.account = Account::Unavailable,
            AccountChange::SignIn { user_hash } | AccountChange::Switch { user_hash } => {
                self.on_available(user_hash)
            }
        }
    }

    fn on_available(&mut self, user_hash: String) {
        self.account = Account::Available(user_hash.clone());
        match self.state().and_then(|s| s.account_hash) {
            None => self.effects.push(Effect::NeedsBinding { user_hash }),
            Some(bound) if bound == user_hash => {
                // Only while joining. Later a missing zone means the data was deleted, and
                // asking for it again would undo that before the user has been asked.
                if !self.state().is_some_and(|s| s.initial_sync_done) {
                    self.transport.send(TransportCommand::EnsureZone);
                }
                self.request_fetch();
            }
            Some(_) => {
                self.pause = Some(PauseReason::AccountChanged);
                self.effects.push(Effect::AccountMismatch { user_hash });
            }
        }
    }

    fn on_error(&mut self, kind: ErrorKind, message: String) {
        // A deletion that hits an error did not happen; say so instead of waiting forever.
        if self.cloud_delete == CloudDelete::Requested {
            self.cloud_delete = CloudDelete::Failed;
            self.cloud_delete_error = Some(delete_failure_text(kind, &message));
        }
        if !self.recover_from(kind) {
            // The engine's own "failed to send changes" follows the record's real reason; keep
            // the reason.
            let has_reason = kind == ErrorKind::Unknown
                && self.failure_streak > 0
                && matches!(self.last_error, Some((ErrorKind::Unknown, _)));
            if !has_reason {
                self.last_error = Some((kind, message));
            }
        }
    }

    /// Does what an error of this kind calls for. False when there is nothing to do but tell.
    fn recover_from(&mut self, kind: ErrorKind) -> bool {
        match classify(kind, 0, 0, None) {
            Disposition::WaitForAccount => self.account = Account::Unavailable,
            Disposition::StaleToken => self.restart_from_scratch(),
            Disposition::EnsureZone if self.pause.is_none() => self.on_zone_missing(),
            _ => return false,
        }
        true
    }

    /// Has the host apply an empty batch, which looks at what waits in the inbox again.
    fn apply_waiting_records(&mut self) {
        let id = self.next_batch;
        self.next_batch += 1;
        self.unapplied.insert(id, Vec::new());
        self.effects.push(Effect::RemoteChanges(RemoteBatch {
            id,
            records: Vec::new(),
            deletions: Vec::new(),
        }));
    }
}
