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

use super::outbox::{Disposition, classify, is_transient};
use crate::model::encoding::sha256_hex;
use crate::store::SharedStore;
use crate::store::sync::{
    InboxRecord, Load, OutboxOp, OutboxRow, OutboxState, REFETCH_SETTING, SyncState,
};
use crate::sync::record::policy::{EntityKind, Merge, merge_of};
use crate::sync::record::validate::{Verdict, validate};
use crate::sync::record::{RecordName, SCHEMA_VERSION, SyncRecord, to_wire};
use crate::sync::transport::{
    AccountChange, AccountStatus, ErrorKind, RawRecord, SendFailure, StagedChange, StagedOp,
    SyncTransport, TransportCommand, TransportEvent, ZoneEvent,
};
use degenview_market_core::lock::lock;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// A Mac that has not fetched for this long starts from scratch: its checkpoint is not trusted.
const STALE_AFTER_MS: i64 = 60 * 24 * 60 * 60 * 1_000;
/// A fetch that has not reported back after this long is asked for again.
const FETCH_STUCK_MS: i64 = 60_000;
/// How soon a fetch is asked for again for deletes the last one did not clear (it failed).
const DELETE_FETCH_RETRY_MS: i64 = 10_000;
/// Deletions found by catching up are applied unless they would remove this many items and over a
/// quarter of what is synced: that looks like a problem, not a clean-up, so nothing is removed.
const STALE_DELETE_LIMIT: usize = 20;

/// Merges tried for one edit before the newer side is simply kept. The apply layer normally
/// settles it in one; this stops a record it cannot merge from bouncing forever.
const MAX_MERGE_ATTEMPTS: i64 = 5;

/// How long an edit waits for the apply layer to merge it with the cloud's newer version.
const MERGE_RETRY_MS: i64 = 5_000;

/// Failed uploads in a row, with no recognised cause, after which the page says so.
const UNEXPLAINED_FAILURES: u32 = 3;

const KEEP_FETCHED: &str = "keep what iCloud sent";
const SAVE_POSITION: &str = "save the sync position";
const READ_QUEUE: &str = "read the changes waiting to upload";
const SCAN_LOCAL: &str = "look for changes made on this Mac";

/// A batch id that is never acknowledged; see `SyncCore::hold_checkpoint`.
const CHECKPOINT_HELD: u64 = u64::MAX;

/// Entries handed to the engine per stage command.
const STAGE_BATCH: usize = 100;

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

/// A staged change with the hash and payload of what it sends.
type Built = (StagedChange, Option<String>, Option<Vec<u8>>);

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
    /// When the fetch in flight was asked for, so one that never reports back cannot block every
    /// later fetch.
    fetch_started_ms: i64,
    /// The fetch in flight is a background poll: the status does not flicker to \"Syncing…\" for it.
    quiet_fetch: bool,
    /// A fetch ran to the end since the checkpoint was last dropped.
    fetch_completed: bool,
    deletes: DeleteGate,
    /// The number of the newest fetch asked for.
    fetches: u64,
    /// Deletes the cloud has confirmed, noted once what was fetched is applied: an edit among it
    /// may bring one of them back, which only then shows.
    deleted: Vec<(i64, RecordName)>,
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
    pause: Option<PauseReason>,
    unapplied: HashSet<u64>,
    /// What each batch not yet applied is going to remove, by record name.
    removing: HashMap<u64, Vec<String>>,
    pending_state: Option<Vec<u8>>,
    next_batch: u64,
    reconcile_needed: bool,
    effects: Vec<Effect>,
    scripts: Option<crate::sync::record::scripts::ScriptCache>,
    /// A requested deletion of all data in iCloud: asked for, then confirmed.
    cloud_delete: CloudDelete,
    /// While catching up from scratch (an expired checkpoint, or a Mac that has been away for
    /// months): the names iCloud still holds. iCloud does not replay deletions to a device that
    /// old, so whatever it no longer lists was deleted while this Mac was away.
    stale_seen: Option<HashSet<String>>,
    /// A fetch of everything that is not finished.
    catch_up: Option<CatchUp>,
    /// Why the last requested deletion failed.
    cloud_delete_error: Option<String>,
}

/// When a delete may be sent. A delete is final in the cloud, which takes it by name alone and
/// cannot refuse one made from an old version. So each goes only once a fetch that began after it
/// was queued has ended and been applied: whatever another Mac had uploaded by then is seen
/// first, and an edit among it calls the delete off. (An upload landing between that fetch and
/// the delete is still lost; the cloud offers nothing that would close the gap.)
///
/// Positions are queue sequence numbers, not times, so no clock decides.
#[derive(Debug, Default)]
struct DeleteGate {
    /// Each fetch still out: its number, and the queue's end when it was asked for.
    asked: Vec<(u64, i64)>,
    /// The same for a fetch that has ended and whose changes are not all applied yet.
    fetched: Option<i64>,
    /// Deletes queued up to here may be sent by the pumps that follow at once.
    clear: Option<i64>,
    /// The newest delete a fetch was asked for on account of, and when.
    wanted: Option<(i64, i64)>,
}

/// Everything being fetched again, noted on disk ([`REFETCH_SETTING`]) until it has all arrived
/// and been applied. No checkpoint is saved meanwhile: one from a fetch still out when this
/// began would, after a quit, resume past records iCloud then never sends again.
#[derive(Debug, Clone, Copy)]
struct CatchUp {
    /// The setting's value this fetch answers.
    asked: u64,
    /// The first fetch that can end it. One asked before may still report, and has listed
    /// nothing: taken for the whole list, it would delete everything here.
    from: u64,
    fetched: bool,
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
            fetch_started_ms: 0,
            quiet_fetch: false,
            fetch_completed: false,
            deletes: DeleteGate::default(),
            fetches: 0,
            deleted: Vec::new(),
            initial_fetch_done: false,
            last_error: None,
            store_error_what: None,
            send_failures: 0,
            send_hold_until_ms: 0,
            failure_streak: 0,
            pause: None,
            unapplied: HashSet::new(),
            removing: HashMap::new(),
            pending_state: None,
            next_batch: 1,
            reconcile_needed: false,
            effects: Vec::new(),
            scripts: None,
            cloud_delete: CloudDelete::Idle,
            stale_seen: None,
            catch_up: None,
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
            let id = self.next_batch;
            self.next_batch += 1;
            self.unapplied.insert(id);
            self.effects.push(Effect::RemoteChanges(RemoteBatch {
                id,
                records: Vec::new(),
                deletions: Vec::new(),
            }));
        }
        // An older build running beside this one (or before it) writes rows without queuing them.
        self.reconcile_needed = true;
        // The checkpoint is only valid for the account it was saved under, and only trusted if
        // this Mac has fetched recently.
        let away = state
            .last_fetch_ms
            .is_some_and(|last| self.now() - last > STALE_AFTER_MS);
        if away && state.initial_sync_done {
            self.stale_seen = Some(HashSet::new());
            self.want_catch_up();
        }
        // One this Mac quit in the middle of starts over.
        let unfinished = self.refetch_asked() > 0;
        if unfinished {
            self.begin_catch_up();
        }
        let engine_state = match (&state.engine_state, &state.engine_state_account_hash) {
            (Some(bytes), Some(owner))
                if state.account_hash.as_ref() == Some(owner) && !away && !unfinished =>
            {
                Some(bytes.clone())
            }
            _ => None,
        };
        self.transport.send(TransportCommand::Start {
            zone: state.zone_name,
            engine_state,
        });
        self.transport.send(TransportCommand::AccountCheck);
    }

    pub fn stop(&mut self) {
        if self.started {
            self.transport.send(TransportCommand::Stop);
        }
        self.started = false;
        self.cloud_delete = CloudDelete::Idle;
        self.cloud_delete_error = None;
        self.account = Account::Unknown;
        self.inflight.clear();
        self.deleted.clear();
        self.fetch_in_flight = false;
        self.deletes = DeleteGate::default();
    }

    /// Resumes after the user resolved a pause.
    pub fn clear_pause(&mut self) {
        self.pause = None;
        self.reconcile_needed = true;
    }

    /// Asks iCloud to delete every DegenView record for this account. Nothing local is touched
    /// here; `Status::cloud_deleted` turns true once iCloud confirms, and only then should the
    /// caller forget the binding.
    pub fn delete_cloud_data(&mut self) {
        // Only ever the account this database is bound to: never whichever one happens to be
        // signed in.
        if !self.started || !self.bound_account() {
            return;
        }
        self.cloud_delete = CloudDelete::Requested;
        self.cloud_delete_error = None;
        self.transport.send(TransportCommand::DeleteZone);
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

    /// Fetched data could not be set aside durably. The checkpoint must not move past it, so a
    /// batch id that is never acknowledged keeps `flush_state` closed until the session restarts
    /// and iCloud sends it again.
    fn hold_checkpoint(&mut self, error: &impl std::fmt::Display) {
        self.unapplied.insert(CHECKPOINT_HELD);
        self.note_store_error(KEEP_FETCHED, error);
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

    // MARK: Upload

    fn request_fetch(&mut self) {
        self.start_fetch(false);
    }

    fn start_fetch(&mut self, quiet: bool) {
        let now = self.now();
        // Someone is waiting on this one: a fetch already running is no longer a quiet one.
        self.quiet_fetch = self.quiet_fetch && quiet;
        let stuck = self.fetch_in_flight && now - self.fetch_started_ms > FETCH_STUCK_MS;
        if self.can_sync() && (!self.fetch_in_flight || stuck) {
            self.fetch_in_flight = true;
            self.quiet_fetch = quiet;
            self.fetch_started_ms = now;
            self.fetches += 1;
            let id = self.fetches;
            let end = lock(&self.store).outbox_end();
            match end {
                Ok(end) => self.deletes.asked.push((id, end)),
                // It still fetches; it just vouches for no delete.
                Err(error) => self.note_store_error(READ_QUEUE, &error),
            }
            self.transport.send(TransportCommand::Fetch { id });
        }
    }

    /// Whether a fetch the user would notice is running.
    fn fetching_visibly(&self) -> bool {
        self.fetch_in_flight && !self.quiet_fetch
    }

    /// Stages every due outbox entry that is not already on its way, and sends.
    pub fn pump(&mut self) {
        if !self.can_upload() {
            return;
        }
        let now = self.now();
        if now < self.send_hold_until_ms {
            return;
        }
        let device = self.state().map(|s| s.device_id).unwrap_or_default();
        let busy: HashSet<(EntityKind, String)> = self
            .inflight
            .values()
            .map(|entry| (entry.kind, entry.sync_id.clone()))
            .collect();
        let due = lock(&self.store).outbox_due(now);
        let due = match due {
            Ok(due) => {
                self.clear_store_error(READ_QUEUE);
                due
            }
            Err(error) => {
                // Not "nothing is due": the queue could not be read.
                self.note_store_error(READ_QUEUE, &error);
                return;
            }
        };

        let mut staged = Vec::new();
        // The newest delete that has to wait for a fetch.
        let mut unseen = None;
        let mut full = false;
        for row in due {
            if self.inflight.contains_key(&row.seq)
                || busy.contains(&(row.kind, row.sync_id.clone()))
            {
                continue;
            }
            // Never delete what another Mac may have changed since this one last looked: an edit
            // made elsewhere should win ([`DeleteGate`]).
            if row.op == OutboxOp::Delete && self.deletes.clear.is_none_or(|end| row.seq > end) {
                unseen = Some(row.seq);
                continue;
            }
            if staged.len() >= STAGE_BATCH {
                full = true;
                break;
            }
            if let Some((change, hash, payload)) = self.build(&row, &device) {
                self.inflight.insert(
                    row.seq,
                    Inflight {
                        kind: row.kind,
                        sync_id: row.sync_id.clone(),
                        hash,
                        payload,
                    },
                );
                staged.push(change);
            }
        }
        if !staged.is_empty() {
            // The account the data is bound to travels with it, so the bridge can refuse to stage
            // for whichever account happens to be signed in by the time the command arrives.
            let Account::Available(account_hash) = &self.account else {
                return;
            };
            self.transport.send(TransportCommand::Stage {
                account_hash: account_hash.clone(),
                changes: staged,
            });
            self.transport.send(TransportCommand::Send);
        }
        // A clearance is for now: what did not fit the batch goes with the next, anything else
        // that fails or comes later needs a fetch of its own.
        if !full {
            self.deletes.clear = None;
        }
        if let Some(seq) = unseen {
            self.fetch_for_deletes(seq);
        }
    }

    /// Asks for the fetch that deletes up to `seq` wait for, once per newest delete and again
    /// after a while if it did not clear them.
    fn fetch_for_deletes(&mut self, seq: i64) {
        let now = self.now();
        let asked_lately = self
            .deletes
            .wanted
            .is_some_and(|(wanted, at)| wanted >= seq && now - at < DELETE_FETCH_RETRY_MS);
        if !asked_lately && !self.fetch_in_flight {
            self.deletes.wanted = Some((seq, now));
            self.start_fetch(true);
        }
    }

    /// Projects the live entity for an outbox row. `None` when nothing should be sent now.
    fn build(&mut self, row: &OutboxRow, device: &str) -> Option<Built> {
        let Some(name) = RecordName::new(row.kind, row.sync_id.clone()) else {
            self.block(row.seq, "illegal record name");
            return None;
        };
        let (meta, load) = {
            let store = lock(&self.store);
            (
                store.entity_meta(row.kind, &row.sync_id).ok().flatten(),
                store.load_projected(row.kind, &row.sync_id).ok(),
            )
        };
        let system_fields = meta.as_ref().and_then(|m| m.system_fields.clone());
        match row.op {
            OutboxOp::Delete => Some((
                StagedChange {
                    outbox_seq: row.seq,
                    name,
                    op: StagedOp::Delete,
                },
                None,
                None,
            )),
            OutboxOp::Upsert => {
                let entity = match load? {
                    Load::Found(entity) => entity,
                    Load::Gone => {
                        // The row vanished without a delete being queued: an out-of-band change.
                        let _ = lock(&self.store).remove_outbox(row.seq);
                        self.reconcile_needed = true;
                        return None;
                    }
                    // Scripts are files: the app thread keeps their projections in a shared cache.
                    Load::NotStored => self
                        .scripts
                        .as_ref()
                        .and_then(|cache| cache.lock().ok()?.get(&row.sync_id).cloned())?,
                };
                // Over one record as written is deflated; over it even then is blocked.
                let Some(wire) = to_wire(&entity.payload) else {
                    self.block(row.seq, "too large to sync");
                    return None;
                };
                let revision = meta.as_ref().map_or(1, |m| m.revision.max(1)) as u64;
                let hash = entity.hash.clone();
                let sent = entity.payload.clone();
                Some((
                    StagedChange {
                        outbox_seq: row.seq,
                        name: name.clone(),
                        op: StagedOp::Save {
                            record: SyncRecord {
                                name,
                                schema_version: SCHEMA_VERSION,
                                revision,
                                origin_device: device.to_string(),
                                modified_ms: row.queued_ms,
                                payload: wire,
                            },
                            system_fields,
                        },
                    },
                    Some(hash),
                    Some(sent),
                ))
            }
        }
    }

    fn block(&mut self, seq: i64, reason: &str) {
        let result = lock(&self.store).set_outbox_state(seq, OutboxState::Blocked, Some(reason));
        if let Err(error) = result {
            self.note_store_error("mark a change as too large to upload", &error);
        }
    }

    // MARK: Events

    pub fn handle(&mut self, event: TransportEvent) -> Vec<Effect> {
        match event {
            TransportEvent::Ready => {}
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
                // What was fetched before says nothing about what is in the cloud now.
                self.deletes = DeleteGate::default();
                if available {
                    self.last_error = self
                        .last_error
                        .take()
                        .filter(|(kind, _)| *kind != ErrorKind::Network);
                    self.request_fetch();
                }
            }
            TransportEvent::Error { kind, message } => self.on_error(kind, message),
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
        self.inflight.clear();
        self.deleted.clear();
        self.fetch_in_flight = false;
        self.deletes = DeleteGate::default();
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
                self.transport.send(TransportCommand::EnsureZone);
                self.request_fetch();
            }
            Some(_) => {
                self.pause = Some(PauseReason::AccountChanged);
                self.effects.push(Effect::AccountMismatch { user_hash });
            }
        }
    }

    fn on_zone(&mut self, event: ZoneEvent) {
        match event {
            // Our own requested deletion surfacing as a zone change is not another Mac's doing.
            ZoneEvent::Deleted | ZoneEvent::Purged if self.cloud_delete != CloudDelete::Idle => {
                self.cloud_delete = CloudDelete::Confirmed;
            }
            // A Mac that has not joined yet has nothing in iCloud to lose, and the zone's old
            // deletion is reported to every fresh fetch until the zone exists again. Pausing on it
            // would stop the zone from ever being created again; create it instead.
            ZoneEvent::Deleted | ZoneEvent::Purged
                if !self.state().is_some_and(|s| s.initial_sync_done) =>
            {
                self.transport.send(TransportCommand::EnsureZone);
            }
            ZoneEvent::Deleted | ZoneEvent::Purged => {
                self.pause = Some(PauseReason::RemoteDataDeleted);
            }
            ZoneEvent::EncryptedDataReset => {
                let store = lock(&self.store);
                let forgot = store.forget_cloud_state();
                let reconciled = store.reconcile_stored();
                drop(store);
                for error in [forgot.err(), reconciled.err()].into_iter().flatten() {
                    self.note_store_error("start over after iCloud reset its data", &error);
                }
                self.inflight.clear();
                self.deleted.clear();
            }
        }
    }

    /// The engine gave up on a whole send, so nothing will say what became of the entries staged
    /// for it. They are still in the outbox; free them and send again after a pause that grows
    /// while it keeps happening. (Waiting for a per-record result that never comes would leave them
    /// "in flight" until the next launch.)
    fn on_send_failed(&mut self, kind: ErrorKind, message: String) {
        self.on_error(kind, message);
        self.inflight.clear();
        self.deleted.clear();
        let delay = super::outbox::backoff_ms(self.send_failures, 0, None);
        self.send_failures = self.send_failures.saturating_add(1);
        self.send_hold_until_ms = self.now() + delay;
    }

    fn on_error(&mut self, kind: ErrorKind, message: String) {
        // A deletion that hits an error did not happen; say so instead of waiting forever.
        if self.cloud_delete == CloudDelete::Requested {
            self.cloud_delete = CloudDelete::Failed;
            self.cloud_delete_error = Some(delete_failure_text(kind, &message));
        }
        match classify(kind, 0, 0, None) {
            Disposition::WaitForAccount => self.account = Account::Unavailable,
            Disposition::StaleToken => self.restart_from_scratch(),
            Disposition::EnsureZone => self.transport.send(TransportCommand::EnsureZone),
            _ => {
                // The engine's own "failed to send changes" follows the record's real reason;
                // keep the reason.
                let has_reason = kind == ErrorKind::Unknown
                    && self.failure_streak > 0
                    && matches!(self.last_error, Some((ErrorKind::Unknown, _)));
                if !has_reason {
                    self.last_error = Some((kind, message));
                }
            }
        }
        self.fetch_in_flight = false;
    }

    /// Drops the checkpoint and fetches everything again.
    fn restart_from_scratch(&mut self) {
        let saved = lock(&self.store).save_engine_state(None, None, self.now());
        if let Err(error) = saved {
            self.note_store_error("forget the old sync position", &error);
        }
        self.pending_state = None;
        self.initial_fetch_done = false;
        self.fetch_completed = false;
        self.fetch_in_flight = false;
        self.deletes = DeleteGate::default();
        self.want_catch_up();
        self.begin_catch_up();
        if let Some(state) = self.state() {
            self.transport.send(TransportCommand::Start {
                zone: state.zone_name,
                engine_state: None,
            });
            self.request_fetch();
        }
    }

    // MARK: Fetch

    fn on_fetched(&mut self, raw: Vec<RawRecord>, deletions: Vec<String>) {
        self.fetch_in_flight = false;
        if let Some(seen) = self.stale_seen.as_mut() {
            seen.extend(raw.iter().map(|record| record.name.clone()));
        }
        let now = self.now();
        let mut records = Vec::new();
        for raw in raw {
            if let Some(accepted) = self.admit(raw, now) {
                records.push(accepted);
            }
        }
        // A deletion names a record this version may have set aside (a kind it does not know, a
        // schema it cannot read, or a first fetch still waiting for the user's choice). The copy
        // must go, or it comes back when an update teaches this version to read it.
        let initial_done = self.state().is_some_and(|s| s.initial_sync_done);
        let mut named = Vec::new();
        for name in &deletions {
            let reasons: &[&str] = if initial_done {
                &[
                    super::apply::UNKNOWN_TYPE,
                    super::apply::NEWER_SCHEMA,
                    super::apply::INVALID,
                ]
            } else {
                &[
                    super::apply::UNKNOWN_TYPE,
                    super::apply::NEWER_SCHEMA,
                    super::apply::INVALID,
                    "initial_pending",
                ]
            };
            let _ = lock(&self.store).remove_inbox_if_reason(name, reasons);
            if let Some(parsed) = RecordName::parse(name) {
                named.push(parsed);
            }
        }
        let deletions = named;
        if records.is_empty() && deletions.is_empty() {
            return;
        }
        // Before the first-time merge nothing is applied: the records wait in the inbox, durably,
        // until the user chooses how to combine iCloud's data with this Mac's.
        if !self.state().is_some_and(|s| s.initial_sync_done) {
            let store = lock(&self.store);
            let mut failed = None;
            for record in &records {
                let kept = store.put_inbox(
                    &InboxRecord {
                        record_name: record.record.name.render(),
                        entity_type: record.record.name.kind.prefix().to_string(),
                        schema_version: record.record.schema_version,
                        reason: "initial_pending".to_string(),
                        payload: record.record.payload.clone(),
                        system_fields: Some(record.system_fields.clone()),
                        revision: record.record.revision,
                        origin_device: record.record.origin_device.clone(),
                        modified_ms: record.record.modified_ms,
                    },
                    now,
                );
                if let Err(error) = kept {
                    failed = Some(error);
                }
            }
            drop(store);
            if let Some(error) = failed {
                self.hold_checkpoint(&error);
            }
            return;
        }
        let id = self.next_batch;
        self.next_batch += 1;
        self.unapplied.insert(id);
        if !deletions.is_empty() {
            let names = deletions.iter().map(RecordName::render).collect();
            self.removing.insert(id, names);
        }
        self.effects.push(Effect::RemoteChanges(RemoteBatch {
            id,
            records,
            deletions,
        }));
    }

    /// Validates one fetched record. Anything not applied is kept in the inbox, never dropped.
    fn admit(&mut self, raw: RawRecord, now: i64) -> Option<RemoteRecord> {
        let keep = |reason: &str, raw: &RawRecord, this: &Self| -> rusqlite::Result<()> {
            let entity_type = raw.name.split('.').next().unwrap_or_default().to_string();
            lock(&this.store).put_inbox(
                &InboxRecord {
                    record_name: raw.name.clone(),
                    entity_type,
                    schema_version: raw.schema_version,
                    reason: reason.to_string(),
                    payload: raw.payload.clone(),
                    system_fields: Some(raw.system_fields.clone()),
                    revision: raw.revision,
                    origin_device: raw.origin_device.clone(),
                    modified_ms: raw.modified_ms,
                },
                now,
            )
        };
        let (record, system_fields) = match raw.clone().into_record() {
            Ok(parsed) => parsed,
            Err(unknown) => {
                if let Err(error) = keep(super::apply::UNKNOWN_TYPE, &unknown, self) {
                    self.hold_checkpoint(&error);
                }
                return None;
            }
        };
        match validate(&record) {
            Verdict::NewerSchema => {
                self.call_off_delete_unread(&raw);
                if let Err(error) = keep(super::apply::NEWER_SCHEMA, &raw, self) {
                    self.hold_checkpoint(&error);
                }
                None
            }
            Verdict::Reject(_) => {
                self.call_off_delete_unread(&raw);
                if let Err(error) = keep(super::apply::INVALID, &raw, self) {
                    self.hold_checkpoint(&error);
                }
                None
            }
            Verdict::Accept(value) => {
                // Our own upload coming back, or a duplicate delivery: already what we hold,
                // or, with a delete of it waiting, the very version the user deleted. Not so
                // while a batch still to be applied removes it: this is then what comes after.
                let known = lock(&self.store)
                    .entity_meta(record.name.kind, &record.name.id)
                    .ok()
                    .flatten();
                let going = self
                    .removing
                    .values()
                    .flatten()
                    .any(|name| *name == raw.name);
                if !going
                    && known.is_some_and(|meta| {
                        meta.synced_hash.as_deref() == Some(sha256_hex(&record.payload).as_str())
                    })
                {
                    return None;
                }
                Some(RemoteRecord {
                    record,
                    value,
                    system_fields,
                })
            }
        }
    }

    /// For a record that will not be applied ([`crate::store::Store::call_off_delete`] says the
    /// rest; the apply layer does it for those that will). The same copy delivered again is not
    /// news.
    fn call_off_delete_unread(&mut self, raw: &RawRecord) {
        let Some(name) = RecordName::parse(&raw.name) else {
            return;
        };
        let result = {
            let store = lock(&self.store);
            store.inbox().and_then(|inbox| {
                let seen = inbox
                    .iter()
                    .any(|held| held.record_name == raw.name && held.payload == raw.payload);
                if seen {
                    Ok(())
                } else {
                    store.call_off_delete(name.kind, &name.id, None)
                }
            })
        };
        if let Err(error) = result {
            // The delete may still be queued: do not move past what should have stopped it.
            self.hold_checkpoint(&error);
        }
    }

    /// Something this Mac had removed turned out to be wanted. The cloud does not send again what
    /// has not changed there, so everything is asked for. Returns whether it was.
    fn refetch_if_asked(&mut self) -> bool {
        let answered = self.catch_up.map_or(0, |catch_up| catch_up.asked);
        let asked = self.refetch_asked() > answered;
        if asked {
            self.restart_from_scratch();
        }
        asked
    }

    fn refetch_asked(&self) -> u64 {
        lock(&self.store)
            .setting::<u64>(REFETCH_SETTING)
            .unwrap_or(0)
    }

    fn set_refetch(&mut self, value: u64) {
        let saved = lock(&self.store).set_setting(REFETCH_SETTING, &value);
        if let Err(error) = saved {
            self.note_store_error("note what has to be fetched again", &error);
        }
    }

    /// Notes on disk that everything has to be fetched, if nothing has yet.
    fn want_catch_up(&mut self) {
        if self.refetch_asked() == 0 {
            self.set_refetch(1);
        }
    }

    /// The fetches asked for from here on are of everything.
    fn begin_catch_up(&mut self) {
        self.catch_up = Some(CatchUp {
            asked: self.refetch_asked(),
            from: self.fetches + 1,
            fetched: false,
        });
        if self.state().is_some_and(|s| s.initial_sync_done) {
            self.stale_seen.get_or_insert_with(HashSet::new);
        }
    }

    /// A catch-up from scratch ran to the end. What iCloud no longer lists was deleted while this
    /// Mac was away; remove it here too, unless it was edited since (then the edit wins and it is
    /// uploaded again), or unless so much is missing that something is probably wrong.
    fn on_fetch_complete(&mut self, id: u64) {
        // A fetch that found nothing new sends no state update, so this is the only sign it ended.
        self.fetch_in_flight = false;
        if self.refetch_if_asked() {
            return;
        }
        self.fetch_completed = true;
        let earlier = self.catch_up.is_some_and(|catch_up| id < catch_up.from);
        if let Some(catch_up) = self.catch_up.as_mut() {
            catch_up.fetched |= !earlier;
        }
        let vouched = self.deletes.asked.iter().find(|(asked, _)| *asked == id);
        if let Some((_, end)) = vouched {
            self.deletes.fetched = self.deletes.fetched.max(Some(*end));
        }
        // An earlier one that never reported back never will now.
        self.deletes.asked.retain(|(asked, _)| *asked > id);
        self.flush_state();
        if earlier {
            return;
        }
        let Some(seen) = self.stale_seen.take() else {
            return;
        };
        let known = lock(&self.store).synced_entities().unwrap_or_default();
        let missing: Vec<RecordName> = known
            .iter()
            .filter_map(|(kind, id)| RecordName::new(*kind, id.clone()))
            .filter(|name| !seen.contains(&name.render()))
            .collect();
        if missing.is_empty() {
            return;
        }
        if missing.len() > STALE_DELETE_LIMIT && missing.len() * 4 > known.len() {
            self.last_error = Some((
                ErrorKind::Unknown,
                format!(
                    "iCloud no longer has {} items that are still on this Mac. They were kept.",
                    missing.len()
                ),
            ));
            return;
        }
        let id = self.next_batch;
        self.next_batch += 1;
        self.unapplied.insert(id);
        self.effects.push(Effect::RemoteChanges(RemoteBatch {
            id,
            records: Vec::new(),
            deletions: missing,
        }));
    }

    fn on_state(&mut self, bytes: Vec<u8>) {
        self.fetch_in_flight = false;
        self.pending_state = Some(bytes);
        self.flush_state();
    }

    /// The host applied a remote batch locally.
    pub fn remote_applied(&mut self, batch_id: u64) {
        self.unapplied.remove(&batch_id);
        self.removing.remove(&batch_id);
        let released = lock(&self.store).release_merged_edits();
        if let Err(error) = released {
            self.note_store_error("release merged changes for upload", &error);
        }
        self.note_deleted();
        if self.refetch_if_asked() {
            return;
        }
        self.flush_state();
        self.pump();
    }

    /// Saves the engine checkpoint, but only once everything it covers has been applied.
    fn flush_state(&mut self) {
        if !self.unapplied.is_empty() {
            return;
        }
        if let Some(end) = self.deletes.fetched.take() {
            self.deletes.clear = Some(end);
        }
        // Caught up: a fetch finished and everything it brought has been applied, whether or not
        // the engine had a new checkpoint to report.
        if self.fetch_completed {
            self.initial_fetch_done = true;
        }
        if let Some(catch_up) = self.catch_up {
            if !catch_up.fetched {
                return;
            }
            // A reason raised since is still to be answered.
            if self.refetch_asked() == catch_up.asked {
                self.set_refetch(0);
                self.catch_up = None;
            }
        }
        let Some(bytes) = self.pending_state.take() else {
            return;
        };
        let account = match &self.account {
            Account::Available(hash) => Some(hash.clone()),
            _ => None,
        };
        let saved =
            lock(&self.store).save_engine_state(Some(&bytes), account.as_deref(), self.now());
        match saved {
            Ok(()) => self.clear_store_error(SAVE_POSITION),
            Err(error) => {
                // Not saved: keep it, and try again with the next acknowledgement or fetch.
                self.pending_state = Some(bytes);
                self.note_store_error(SAVE_POSITION, &error);
            }
        }
        self.initial_fetch_done = true;
    }

    // MARK: Upload results

    fn on_sent(
        &mut self,
        saved: Vec<crate::sync::transport::SentSaved>,
        deleted: Vec<crate::sync::transport::SentDeleted>,
        failed: Vec<SendFailure>,
    ) {
        let now = self.now();
        if !saved.is_empty() || !deleted.is_empty() {
            self.send_failures = 0;
        }
        for done in saved {
            let entry = self.inflight.remove(&done.outbox_seq);
            let Some(name) = RecordName::parse(&done.name) else {
                continue;
            };
            let store = lock(&self.store);
            let (hash, sent) = entry.map_or((None, None), |entry| (entry.hash, entry.payload));
            // None of this is fatal when it fails: the entry stays queued and is sent again, which
            // the cloud accepts as a no-op. It is reported, so a broken database is not silent.
            let mut failed = Vec::new();
            match hash {
                Some(hash) => {
                    failed.extend(
                        store
                            .ack_saved(
                                done.outbox_seq,
                                name.kind,
                                &name.id,
                                &hash,
                                &done.system_fields,
                                now,
                            )
                            .err(),
                    );
                    // What this Mac sent is now what both sides agree on. Left as it was, a later
                    // merge reads anything this Mac removed before that upload as still present
                    // here, and drops it when another Mac sets it again.
                    if merge_of(name.kind, &name.id) == Merge::ThreeWay
                        && let Some(sent) = sent
                    {
                        failed.extend(store.set_base_payload(name.kind, &name.id, &sent).err());
                    }
                }
                // Unknown what was sent (the entry was forgotten across an account change): keep
                // the new change tag and let the entity upload again; that is harmless.
                None => {
                    failed.extend(
                        store
                            .set_system_fields(name.kind, &name.id, &done.system_fields)
                            .err(),
                    );
                }
            }
            failed.extend(store.set_last_send(now).err());
            drop(store);
            self.finish_upload_bookkeeping(failed);
        }
        for done in deleted {
            let Some(name) = RecordName::parse(&done.name) else {
                self.inflight.remove(&done.outbox_seq);
                continue;
            };
            // Still counted as on its way until noted, so it is not sent twice.
            self.deleted.push((done.outbox_seq, name));
        }
        self.note_deleted();
        for failure in failed {
            self.on_failure(failure, now);
        }
    }

    /// An accepted upload clears the old error, unless saving the result failed.
    fn finish_upload_bookkeeping(&mut self, failed: Vec<rusqlite::Error>) {
        self.failure_streak = 0;
        match failed.first() {
            Some(error) => self.note_store_error("record an upload", error),
            // An upload went through; a database problem noted elsewhere is still true.
            None if matches!(self.last_error, Some((ErrorKind::Storage, _))) => {}
            None => self.last_error = None,
        }
    }

    fn on_failure(&mut self, failure: SendFailure, now: i64) {
        let entry = self.inflight.remove(&failure.outbox_seq);
        let row = lock(&self.store)
            .outbox()
            .ok()
            .and_then(|rows| rows.into_iter().find(|r| r.seq == failure.outbox_seq));
        // The entry was superseded or already cleared; the next pass handles the new one.
        let Some(row) = row else { return };
        let attempts = row.attempts;
        match classify(failure.kind, attempts, row.seq, failure.retry_after_s) {
            Disposition::RetryAfter(delay) => {
                self.retry_later(row.seq, now + delay, &failure);
            }
            Disposition::Persistent(delay) => {
                self.retry_later(row.seq, now + delay, &failure);
            }
            Disposition::EnsureZone => {
                self.transport.send(TransportCommand::EnsureZone);
                let delay = super::outbox::backoff_ms(attempts, row.seq, None);
                self.retry_later(row.seq, now + delay, &failure);
            }
            Disposition::Recreate => {
                let store = lock(&self.store);
                let _ = store.clear_system_fields(row.kind, &row.sync_id);
                let _ = store.retry_now(row.seq);
            }
            Disposition::Block => self.block(row.seq, &failure.message),
            Disposition::WaitForAccount => self.account = Account::Unavailable,
            Disposition::StaleToken => self.restart_from_scratch(),
            Disposition::Conflict => self.on_conflict(&row, entry, failure),
        }
    }

    fn retry_later(&mut self, seq: i64, at_ms: i64, failure: &SendFailure) {
        // Best effort: when this write fails the entry keeps its old state and is staged again on
        // the next pass, so nothing is lost; the failure itself is already what is shown.
        let _ = lock(&self.store).fail_outbox(seq, at_ms, &failure.message);
        self.last_error = Some((failure.kind, failure.message.clone()));
        self.failure_streak = if failure.kind == ErrorKind::Unknown {
            self.failure_streak + 1
        } else {
            0
        };
    }

    fn note_deleted(&mut self) {
        if !self.unapplied.is_empty() {
            return;
        }
        let now = self.now();
        for (seq, name) in std::mem::take(&mut self.deleted) {
            self.inflight.remove(&seq);
            let store = lock(&self.store);
            let mut failed = Vec::new();
            failed.extend(store.ack_deleted(seq, name.kind, &name.id).err());
            failed.extend(store.set_last_send(now).err());
            drop(store);
            self.finish_upload_bookkeeping(failed);
        }
    }

    /// The cloud changed this record since we last saw it. Stage 5 resolves last-writer-wins;
    /// per-entity merges replace `resolve` later.
    fn on_conflict(&mut self, row: &OutboxRow, entry: Option<Inflight>, failure: SendFailure) {
        let now = self.now();
        let Some(server) = failure.server_record.clone() else {
            self.retry_later(row.seq, now + 1_000, &failure);
            return;
        };
        let (record, fields) = match server.clone().into_record() {
            Ok(parsed) => parsed,
            Err(_) => {
                self.retry_later(row.seq, now + 60_000, &failure);
                return;
            }
        };
        // Our upload had in fact landed (a crash before the acknowledgement): treat as accepted.
        if let Some(hash) = entry.and_then(|entry| entry.hash)
            && sha256_hex(&record.payload) == hash
        {
            let _ =
                lock(&self.store).ack_saved(row.seq, row.kind, &row.sync_id, &hash, &fields, now);
            return;
        }
        let meta = lock(&self.store)
            .entity_meta(row.kind, &row.sync_id)
            .ok()
            .flatten();
        let device = self.state().map(|s| s.device_id).unwrap_or_default();
        // Only an entity whose edits cannot be combined may be saved over the cloud's version. The
        // others go to the apply layer with the cloud's record, which merges both Macs' changes.
        let merge_first = row.op == OutboxOp::Upsert
            && row.kind.combines_edits()
            && row.attempts < MAX_MERGE_ATTEMPTS;
        let local_wins = row.op == OutboxOp::Upsert
            && !merge_first
            && meta.as_ref().is_some_and(|meta| {
                (meta.revision.max(1) as u64, row.queued_ms, device.as_str())
                    > (
                        record.revision,
                        record.modified_ms,
                        record.origin_device.as_str(),
                    )
            });
        let store = lock(&self.store);
        // This exact cloud version was already merged in (an upload staged before the merge went
        // out with the old change tag): merging it again would only repeat the work, and for a
        // keep-both entity add a second conflict copy. Take its tag and send what is stored now.
        if merge_first
            && let Verdict::Accept(value) = validate(&record)
            && meta.as_ref().is_some_and(|meta| {
                meta.synced_hash.as_deref()
                    == Some(
                        sha256_hex(&crate::sync::record::project::canonical_json(&value)).as_str(),
                    )
            })
        {
            let _ = store.set_system_fields(row.kind, &row.sync_id, &fields);
            let _ = store.retry_now(row.seq);
            return;
        }
        if local_wins {
            // Save over the cloud's version: take its change tag and go again.
            let _ = store.set_system_fields(row.kind, &row.sync_id, &fields);
            let _ = store.retry_now(row.seq);
            return;
        }
        if merge_first {
            // Keep the edit queued: the apply layer merges it with the cloud's record, and what
            // that produces is uploaded over the cloud's version once its change tag is known.
            let _ = store.fail_outbox(
                row.seq,
                now + MERGE_RETRY_MS,
                crate::store::sync::OUTBOX_MERGING,
            );
        } else {
            // The cloud's version wins (and an edit always beats a local delete).
            let _ = store.remove_outbox(row.seq);
        }
        drop(store);
        if let Verdict::Accept(value) = validate(&record) {
            let id = self.next_batch;
            self.next_batch += 1;
            self.unapplied.insert(id);
            self.effects.push(Effect::RemoteChanges(RemoteBatch {
                id,
                records: vec![RemoteRecord {
                    record,
                    value,
                    system_fields: fields,
                }],
                deletions: Vec::new(),
            }));
        }
    }

    // MARK: Status

    pub fn status(&self) -> Status {
        let store = lock(&self.store);
        let state = store.sync_state().ok().flatten();
        let outbox = store.outbox().unwrap_or_default();
        let conflicts = store.open_conflict_count().unwrap_or(0);
        drop(store);
        let count = |wanted: OutboxState| outbox.iter().filter(|r| r.state == wanted).count();
        let pending = count(OutboxState::Pending);
        let held = count(OutboxState::Held);
        let blocked = count(OutboxState::Blocked);
        let phase = self.phase_with(state.as_ref(), pending, held + blocked + conflicts);
        Status {
            phase,
            pending,
            held,
            blocked,
            conflicts,
            last_send_ms: state.as_ref().and_then(|s| s.last_send_ms),
            last_fetch_ms: state.as_ref().and_then(|s| s.last_fetch_ms),
            last_error: self.last_error.as_ref().map(|(_, message)| message.clone()),
            cloud_deleted: self.cloud_delete == CloudDelete::Confirmed,
            cloud_deleting: self.cloud_delete == CloudDelete::Requested,
            cloud_delete_error: self.cloud_delete_error.clone(),
        }
    }

    #[cfg(test)]
    pub fn phase(&self) -> Phase {
        self.status().phase
    }

    fn phase_with(&self, state: Option<&SyncState>, pending: usize, attention: usize) -> Phase {
        let Some(state) = state.filter(|s| s.enabled) else {
            return Phase::Off;
        };
        if let Some(reason) = self.pause {
            return Phase::Paused(reason);
        }
        match &self.account {
            Account::Unknown => return Phase::CheckingAccount,
            Account::Unavailable => return Phase::WaitingForAccount,
            Account::Available(hash) => {
                if state.account_hash.is_none() {
                    return Phase::NeedsSetup;
                }
                if state.account_hash.as_deref() != Some(hash.as_str()) {
                    return Phase::Paused(PauseReason::AccountChanged);
                }
            }
        }
        if !self.network_up || matches!(self.last_error, Some((ErrorKind::Network, _))) {
            return Phase::WaitingForNetwork;
        }
        if let Some((kind, _)) = &self.last_error
            && (!is_transient(*kind)
                || (*kind == ErrorKind::Unknown && self.failure_streak >= UNEXPLAINED_FAILURES))
        {
            return Phase::Error(*kind);
        }
        if self.cloud_delete == CloudDelete::Requested {
            return Phase::Syncing;
        }
        if !state.initial_sync_done {
            // The join prompt stays up while a background poll runs behind it.
            return if self.initial_fetch_done {
                Phase::AwaitingJoin
            } else if self.fetching_visibly() {
                Phase::Syncing
            } else {
                Phase::Ready
            };
        }
        if pending > 0
            || !self.inflight.is_empty()
            || self.fetching_visibly()
            || !self.unapplied.is_empty()
        {
            return Phase::Syncing;
        }
        if attention > 0 {
            return Phase::NeedsAttention;
        }
        if self.initial_fetch_done {
            Phase::UpToDate
        } else {
            Phase::Ready
        }
    }
}

/// What the user is told when iCloud could not delete their data.
fn delete_failure_text(kind: ErrorKind, message: &str) -> String {
    match kind {
        ErrorKind::Network => "DegenView couldn't reach iCloud.".to_string(),
        ErrorKind::AccountUnavailable => "iCloud isn't available right now.".to_string(),
        ErrorKind::Permission => "DegenView isn't allowed to change this iCloud data.".to_string(),
        _ if message.is_empty() => "iCloud didn't confirm the deletion.".to_string(),
        _ => format!("iCloud didn't confirm the deletion ({message})."),
    }
}
