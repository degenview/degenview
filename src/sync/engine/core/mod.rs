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
mod state;
mod status;
mod upload;
mod zone;

pub(in crate::sync) use dataset::dataset_id_of;

use self::state::{CatchUp, CloudZone, Errors, Fetching, Incoming, Marker, Sending, Session};
use self::zone::delete_failure_text;
use super::outbox::{Disposition, classify};
use crate::store::SharedStore;
use crate::store::sync::SyncState;
use crate::sync::record::{RecordName, SyncRecord};
use crate::sync::transport::{
    AccountChange, AccountStatus, ErrorKind, SyncTransport, TransportCommand, TransportEvent,
};
use degenview_market_core::lock::lock;
use serde_json::Value;

/// A Mac that has not fetched for this long starts from scratch: its checkpoint is not trusted.
const STALE_AFTER_MS: i64 = 60 * 24 * 60 * 60 * 1_000;

/// The version that last gave the blocked changes another try.
pub const BLOCKED_RETRIED_BY: &str = "sync.blocked_retried_by";

const SCAN_LOCAL: &str = "look for changes made on this Mac";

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

/// Routes what the host and the transport say between the concerns in [`state`], and does on the
/// store and the transport what follows.
pub struct SyncCore<T: SyncTransport> {
    store: SharedStore,
    transport: T,
    clock: Box<dyn Fn() -> i64 + Send>,
    scripts: Option<crate::sync::record::scripts::ScriptCache>,
    session: Session,
    fetching: Fetching,
    incoming: Incoming,
    sending: Sending,
    catch_up: CatchUp,
    zone: CloudZone,
    marker: Marker,
    errors: Errors,
    reconcile_needed: bool,
    effects: Vec<Effect>,
}

impl<T: SyncTransport> SyncCore<T> {
    pub fn new(store: SharedStore, transport: T, clock: Box<dyn Fn() -> i64 + Send>) -> Self {
        Self {
            store,
            transport,
            clock,
            scripts: None,
            session: Session::default(),
            fetching: Fetching::default(),
            incoming: Incoming::default(),
            sending: Sending::default(),
            catch_up: CatchUp::default(),
            zone: CloudZone::default(),
            marker: Marker::default(),
            errors: Errors::default(),
            reconcile_needed: false,
            effects: Vec::new(),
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
        if !state.enabled || self.session.is_started() {
            return;
        }
        // A pause is this session's: only an unanswered question about deleted data outlasts it.
        let unanswered = lock(&self.store)
            .cloud_data_deleted()
            .then_some(PauseReason::RemoteDataDeleted);
        self.session.start(unanswered);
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
        self.catch_up.serve(lock(&self.store).refetch_owed());
        self.fetching.engine_starts();
        let engine_state = match (&state.engine_state, &state.engine_state_account_hash) {
            (Some(bytes), Some(owner)) if state.account_hash.as_ref() == Some(owner) && !again => {
                Some(bytes.clone())
            }
            _ => None,
        };
        self.session.engine_asked_for();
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
        if self.session.is_started() {
            self.transport.send(TransportCommand::Stop);
        }
        self.session.stop();
        self.zone.forget_deletion();
        self.forget_inflight();
        self.forget_fetches();
    }

    /// Resumes after the user resolved a pause.
    pub fn clear_pause(&mut self) {
        self.session.resume();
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
        self.errors.store_failed(what, error);
    }

    /// The operation that failed as `what` worked again. Only its own message goes: another
    /// operation's failure, or an unrelated upload error, is still true.
    fn clear_store_error(&mut self, what: &'static str) {
        self.errors.store_works(what);
    }

    // MARK: Gates

    fn bound_account(&self) -> bool {
        let Some(hash) = self.session.account_hash() else {
            return false;
        };
        self.state()
            .is_some_and(|state| state.account_hash.as_deref() == Some(hash))
    }

    fn can_sync(&self) -> bool {
        self.session.is_open() && self.bound_account()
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
            TransportEvent::Ready => self.session.engine_ready(),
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
                if self.zone.deleting() {
                    self.zone.deletion_confirmed();
                }
            }
            TransportEvent::Network { available } => {
                self.session.set_network(available);
                if available {
                    self.errors.network_is_back();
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
            | AccountStatus::TemporarilyUnavailable => self.session.no_account(),
        }
    }

    fn on_account_change(&mut self, change: AccountChange) {
        // The engine forgets what it had staged on any account change; the outbox is the record.
        self.forget_inflight();
        self.forget_fetches();
        self.errors.forget_fetch_failures();
        match change {
            AccountChange::SignOut => self.session.no_account(),
            AccountChange::SignIn { user_hash } | AccountChange::Switch { user_hash } => {
                self.on_available(user_hash)
            }
        }
    }

    fn on_available(&mut self, user_hash: String) {
        self.session.signed_in(user_hash.clone());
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
                self.session.pause_for(PauseReason::AccountChanged);
                self.effects.push(Effect::AccountMismatch { user_hash });
            }
        }
    }

    fn on_error(&mut self, kind: ErrorKind, message: String) {
        // A deletion that hits an error did not happen; say so instead of waiting forever.
        if self.zone.deleting() {
            self.zone
                .deletion_failed(delete_failure_text(kind, &message));
        }
        if !self.recover_from(kind) {
            self.errors.engine_failed(kind, message);
        }
    }

    /// Does what an error of this kind calls for. False when there is nothing to do but tell.
    fn recover_from(&mut self, kind: ErrorKind) -> bool {
        match classify(kind, 0, 0, None) {
            Disposition::WaitForAccount => self.session.no_account(),
            Disposition::StaleToken => self.restart_from_scratch(),
            Disposition::EnsureZone if self.session.pause().is_none() => self.on_zone_missing(),
            _ => return false,
        }
        true
    }

    /// Has the host apply an empty batch, which looks at what waits in the inbox again.
    fn apply_waiting_records(&mut self) {
        self.hand_over(Vec::new(), Vec::new());
    }

    /// Has the host apply these.
    fn hand_over(&mut self, records: Vec<RemoteRecord>, deletions: Vec<RecordName>) {
        let batch = self.incoming.hand_over(records, deletions);
        self.effects.push(Effect::RemoteChanges(batch));
    }
}
