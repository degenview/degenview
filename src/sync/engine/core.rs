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
use crate::store::sync::{
    CloudVersion, InboxRecord, Load, OutboxOp, OutboxRow, OutboxState, SyncState,
};
use crate::store::{SharedStore, Store};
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
/// The version that last gave the blocked changes another try.
pub const BLOCKED_RETRIED_BY: &str = "sync.blocked_retried_by";

const KEEP_FETCHED: &str = "keep what iCloud sent";
const SAVE_POSITION: &str = "save the sync position";
const READ_QUEUE: &str = "read the changes waiting to upload";
const SCAN_LOCAL: &str = "look for changes made on this Mac";

/// A batch id that is never acknowledged; see `SyncCore::hold_checkpoint`.
const CHECKPOINT_HELD: u64 = u64::MAX;

/// Entries handed to the engine per stage command.
const STAGE_BATCH: usize = 100;

/// The record that names the data iCloud holds: `{"id": …}`, made once by the first Mac that has
/// none to put there, and never edited. Data deleted and uploaded again has another one, which is
/// how a Mac that comes back later, and was told nothing of the deletion, can tell. It looks like
/// a setting to the apps that know no better, and is kept apart from the ones that do.
const DATASET_RECORD: &str = "setting.sync.dataset";
/// Where this upload's numbers start, in place of an outbox entry's: not a row, never a real
/// number. Each attempt takes the next one, so a late answer for an earlier attempt (from an
/// engine being replaced) is not taken for the answer to this one.
const DATASET_SEQ: i64 = 1 << 52;
/// How long a marker upload that failed for a reason of its own waits.
const DATASET_RETRY_MS: i64 = 30_000;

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
    /// The records whose version here came as the answer to an upload while a fetch was out, each
    /// with that fetch: until it has ended, it may still tell of the time before.
    answered: HashMap<String, u64>,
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
            answered: HashMap::new(),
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
        self.unapplied.insert(CHECKPOINT_HELD, Vec::new());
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
            // An earlier fetch that never answered keeps its older, safer mark.
            let id = self.next_fetch;
            self.next_fetch += 1;
            let mark = lock(&self.store).outbox_high_water().unwrap_or(0);
            self.fetch_mark.get_or_insert((id, mark));
            self.fetch_in_flight = true;
            self.quiet_fetch = quiet;
            self.fetch_started_ms = now;
            self.transport.send(TransportCommand::Fetch { id });
        }
    }

    /// Nothing staged is waited for any longer: it will be sent again. An engine being replaced
    /// still answers for what it was sending, and an answer says only which queue entry it is
    /// for, so each entry gets a new place: a late answer must not be taken for the next send's.
    fn forget_inflight(&mut self) {
        self.dataset_inflight = false;
        let mut seqs: Vec<i64> = self.inflight.keys().copied().collect();
        self.inflight.clear();
        seqs.sort_unstable();
        let renumbered = lock(&self.store).renumber_outbox(&seqs);
        if let Err(error) = renumbered {
            self.note_store_error("queue changes to send again", &error);
        }
    }

    /// No answer to anything asked of the engine before now counts.
    fn forget_fetches(&mut self) {
        self.first_counted_fetch = self.next_fetch;
        self.fetch_in_flight = false;
        self.fetch_mark = None;
        self.fetched_through = 0;
        self.applied_through = 0;
        self.zone_check = None;
    }

    /// The fetch from the start this engine is making has ended and all of it is applied, so
    /// what it was owed for is back.
    fn finish_refetch(&mut self) {
        if self.refetch_serving == 0 || !self.fetch_completed {
            return;
        }
        let finished = lock(&self.store).finish_refetch(self.refetch_serving);
        match finished {
            Ok(()) => self.refetch_serving = 0,
            Err(error) => self.note_store_error("finish fetching again", &error),
        }
    }

    /// Records this Mac dropped have to be handed over again, which only a catch-up from the start
    /// does. Not while a fetch is unanswered: its end would be taken for the catch-up's.
    fn refetch_if_asked(&mut self) {
        if self.fetch_mark.is_none()
            && self.unapplied.is_empty()
            && self.can_sync()
            && lock(&self.store).refetch_owed() > self.refetch_serving
        {
            self.restart_from_scratch();
        }
    }

    /// Whether a fetch the user would notice is running.
    fn fetching_visibly(&self) -> bool {
        self.fetch_in_flight && !self.quiet_fetch
    }

    /// The marker, once a fetch of this session has shown whether iCloud has one already. It is
    /// made new in iCloud only: if one is there, the save is refused and that one is taken.
    fn dataset_change(&mut self, device: &str, now: i64) -> Option<StagedChange> {
        if self.dataset_inflight
            || now < self.dataset_retry_ms
            || !self.fetch_completed
            || self.state()?.dataset_id.is_some()
        {
            return None;
        }
        let id = self
            .dataset_candidate
            .get_or_insert_with(new_dataset_id)
            .clone();
        let payload = serde_json::to_vec(&serde_json::json!({ "id": id })).ok()?;
        let name = RecordName::new(EntityKind::Setting, "sync.dataset")?;
        self.dataset_inflight = true;
        self.dataset_seq += 1;
        Some(StagedChange {
            outbox_seq: self.dataset_seq,
            name: name.clone(),
            op: StagedOp::Save {
                record: SyncRecord {
                    name,
                    schema_version: SCHEMA_VERSION,
                    revision: 1,
                    origin_device: device.to_string(),
                    modified_ms: now,
                    server_modified_ms: None,
                    payload,
                },
                system_fields: None,
            },
        })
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

        // A delete is final in the cloud, so it goes only once a fetch asked for after it was
        // queued has been applied, with no other still unanswered: an edit made elsewhere is
        // seen first and wins. Nor while a fetch from the start is still owed: it may bring
        // some of them back.
        let may_delete = self.fetch_mark.is_none()
            && self.unapplied.is_empty()
            && lock(&self.store).refetch_owed() == 0;
        let mut wants_fetch = false;
        let mut staged = Vec::new();
        for row in due {
            if self.inflight.contains_key(&row.seq)
                || busy.contains(&(row.kind, row.sync_id.clone()))
            {
                continue;
            }
            if row.op == OutboxOp::Delete && !(may_delete && row.seq <= self.applied_through) {
                wants_fetch |= row.seq > self.fetched_through;
                continue;
            }
            if staged.len() >= STAGE_BATCH {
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
        if let Some(change) = self.dataset_change(&device, now) {
            staged.push(change);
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
        // A fetch already unanswered will ask again when it ends.
        if wants_fetch && self.fetch_mark.is_none() {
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
                                server_modified_ms: None,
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

    /// Another Mac deleted the data in iCloud: nothing local goes, and nothing is sent until the
    /// user answers. A catch-up in progress has nothing left to compare with, and would take
    /// the empty zone for everything having been deleted one by one.
    fn pause_for_deleted_data(&mut self) {
        self.pause = Some(PauseReason::RemoteDataDeleted);
        self.stale_seen = None;
        self.zone_check = None;
        let kept = lock(&self.store).set_cloud_data_deleted();
        if let Err(error) = kept {
            self.note_store_error("remember that iCloud's data was deleted", &error);
        }
    }

    /// The marker of the data iCloud holds, as a fetch or a refused upload shows it. A Mac that
    /// knows another one is looking at other data than it joined: deleted, then uploaded again.
    fn on_dataset(&mut self, id: String) {
        let state = self.state();
        let known = state.as_ref().and_then(|s| s.dataset_id.as_deref());
        let joined = state.as_ref().is_some_and(|s| s.initial_sync_done);
        match known {
            Some(mine) if mine == id => {}
            Some(_) if joined && self.pause.is_none() => self.pause_for_deleted_data(),
            Some(_) if joined => {}
            _ => {
                let kept = lock(&self.store).set_dataset_id(Some(&id));
                match kept {
                    Ok(()) => self.dataset_candidate = None,
                    Err(error) => self.note_store_error("remember which data iCloud holds", &error),
                }
            }
        }
    }

    fn on_dataset_saved(&mut self) {
        self.dataset_inflight = false;
        if let Some(id) = self.dataset_candidate.take() {
            let kept = lock(&self.store).set_dataset_id(Some(&id));
            if let Err(error) = kept {
                self.note_store_error("remember which data iCloud holds", &error);
            }
        }
    }

    fn on_dataset_refused(&mut self, failure: SendFailure, now: i64) {
        self.dataset_inflight = false;
        match classify(failure.kind, 0, 0, failure.retry_after_s) {
            Disposition::Conflict => match failure.server_record.as_ref().and_then(dataset_id_of) {
                Some(id) => self.on_dataset(id),
                None => self.dataset_retry_ms = now + DATASET_RETRY_MS,
            },
            Disposition::EnsureZone => {
                // Not again before the fetch asked for has been heard.
                self.dataset_retry_ms = now + DATASET_RETRY_MS;
                self.on_zone_missing_for_send();
            }
            Disposition::StaleToken => self.restart_from_scratch(),
            Disposition::WaitForAccount => self.account = Account::Unavailable,
            // Failed only because another record of the batch did.
            _ if failure.kind == ErrorKind::BatchFailed => {}
            _ => self.dataset_retry_ms = now + DATASET_RETRY_MS,
        }
    }

    /// iCloud refused an upload because the zone is not there. A fetch is asked before judging:
    /// it may bring the reason, a deletion or a reset of encrypted data, that this Mac has not
    /// heard yet.
    fn on_zone_missing_for_send(&mut self) {
        if self.state().is_some_and(|s| s.initial_sync_done) && self.pause.is_none() {
            self.zone_check.get_or_insert(self.next_fetch);
            self.start_fetch(true);
        } else {
            self.on_zone_missing();
        }
    }

    /// Judges the missing zone once a fetch asked after the refusal has ended.
    fn settle_zone_check(&mut self, fetch: u64) {
        let Some(from) = self.zone_check else { return };
        if fetch >= from {
            self.zone_check = None;
            self.on_zone_missing();
        } else {
            self.start_fetch(true);
        }
    }

    /// The zone is not there, and whatever iCloud had to say about it has been heard. A Mac that
    /// still counts items as confirmed in it knows what that means: the data was deleted (iCloud
    /// reports that only once, so a fetch may have brought nothing). Otherwise the zone was
    /// never made, or its encrypted data was reset, and it is made.
    fn on_zone_missing(&mut self) {
        // Missing because this Mac is deleting it.
        if self.pause.is_some()
            || matches!(
                self.cloud_delete,
                CloudDelete::Requested | CloudDelete::Confirmed
            )
        {
            return;
        }
        // Not joined yet: whatever this database remembers, there is nothing to ask about.
        let joined = self.state().is_some_and(|s| s.initial_sync_done);
        let held = lock(&self.store).synced_entities();
        match held {
            Ok(held) if joined && !held.is_empty() => self.pause_for_deleted_data(),
            Ok(_) => self.transport.send(TransportCommand::EnsureZone),
            // Not knowing, make nothing; the next refusal asks again.
            Err(error) => self.note_store_error("check what iCloud held", &error),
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
            ZoneEvent::Deleted | ZoneEvent::Purged => self.pause_for_deleted_data(),
            ZoneEvent::EncryptedDataReset => {
                let store = lock(&self.store);
                let forgot = store.forget_cloud_state();
                // Whatever is uploaded now is new data, with a marker of its own.
                let unnamed = store.set_dataset_id(None);
                let reconciled = store.reconcile_stored();
                drop(store);
                self.dataset_candidate = None;
                for error in [forgot.err(), unnamed.err(), reconciled.err()]
                    .into_iter()
                    .flatten()
                {
                    self.note_store_error("start over after iCloud reset its data", &error);
                }
                self.forget_inflight();
            }
        }
    }

    /// The engine gave up on a whole send, so nothing will say what became of the entries staged
    /// for it. They are still in the outbox; free them and send again after a pause that grows
    /// while it keeps happening. (Waiting for a per-record result that never comes would leave them
    /// "in flight" until the next launch.)
    fn on_send_failed(&mut self, kind: ErrorKind, message: String) {
        if matches!(classify(kind, 0, 0, None), Disposition::EnsureZone) {
            self.last_error = Some((kind, message));
            self.on_zone_missing_for_send();
        } else {
            self.on_error(kind, message);
        }
        self.forget_inflight();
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

    fn on_fetch_failed(&mut self, id: u64, kind: ErrorKind, message: String) {
        if id < self.first_counted_fetch {
            return;
        }
        self.fetch_in_flight = false;
        self.forget_answers_during(id);
        self.fetch_failures = self.fetch_failures.saturating_add(1);
        // Kept whatever is done about it: a recovery that does not work must not stay unseen.
        self.fetch_error = Some((kind, message));
        self.recover_from(kind);
    }

    fn forget_fetch_failures(&mut self) {
        self.fetch_error = None;
        self.fetch_failures = 0;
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
        self.forget_fetches();
        // The new engine holds nothing staged by the old one.
        self.forget_inflight();
        if self.state().is_some_and(|s| s.initial_sync_done) {
            self.begin_catch_up();
        }
        // Whatever is owed, this covers it.
        self.refetch_serving = lock(&self.store).refetch_owed();
        if let Some(state) = self.state() {
            self.engines_starting += 1;
            self.transport.send(TransportCommand::Start {
                zone: state.zone_name,
                engine_state: None,
            });
            self.request_fetch();
        }
    }

    /// Starts noting what iCloud holds, to remove the rest when the catch-up ends. Owed on disk
    /// until then: a checkpoint saved half way through would not report those deletions again.
    fn begin_catch_up(&mut self) {
        let owed = lock(&self.store).owe_refetch();
        if let Err(error) = owed {
            self.note_store_error("remember to catch up", &error);
        }
        let forgot = lock(&self.store).forget_deleted_versions();
        if let Err(error) = forgot {
            self.note_store_error("take in what iCloud lists", &error);
        }
        self.stale_seen = Some(HashSet::new());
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

    /// iCloud holds this record, so a catch-up in progress must not take it for deleted. Not
    /// said by an engine being replaced: the new one's fetch from the start is asked after
    /// whatever the old one did, and may rightly no longer list it.
    fn note_in_cloud(&mut self, name: &str) {
        if self.engines_starting > 0 {
            return;
        }
        if let Some(seen) = self.stale_seen.as_mut() {
            seen.insert(name.to_string());
        }
    }

    /// iCloud's answer to an upload said which version of this record it holds. A fetch asked from
    /// now on tells of nothing older; one that is out may.
    fn note_answered(&mut self, name: &str) {
        if self.fetch_in_flight {
            self.answered.insert(name.to_string(), self.next_fetch - 1);
        } else {
            self.answered.remove(name);
        }
    }

    /// Fetch `id` has ended, whichever way, and tells of nothing any more.
    fn forget_answers_during(&mut self, id: u64) {
        self.answered.retain(|_, fetch| *fetch > id);
    }

    /// A deletion names no version. One from a fetch that was out when an upload was answered can be
    /// older than the version of that answer, which iCloud then still holds and lists next.
    fn doubt_if_overtaken(&mut self, name: &str, parsed: &RecordName) {
        if self.answered.remove(name).is_none() {
            return;
        }
        let doubted = lock(&self.store).doubt_deletion(parsed.kind, &parsed.id);
        if let Err(error) = doubted {
            self.note_store_error("take in a deletion", &error);
        }
    }

    // MARK: Fetch

    fn on_fetched(&mut self, raw: Vec<RawRecord>, deletions: Vec<String>) {
        // The marker is not an item: it says which data this is.
        let (markers, raw): (Vec<_>, Vec<_>) = raw
            .into_iter()
            .partition(|record| record.name == DATASET_RECORD);
        let deletions: Vec<String> = deletions
            .into_iter()
            .filter(|name| name != DATASET_RECORD)
            .collect();
        for marker in &markers {
            if let Some(id) = dataset_id_of(marker) {
                self.on_dataset(id);
            }
        }
        // Not another data's items: this Mac is to be asked first, and a fetch from the start
        // follows its answer. What the rest of that fetch brings is dropped with this batch.
        if self.pause == Some(PauseReason::RemoteDataDeleted) {
            return;
        }
        for record in &raw {
            self.note_in_cloud(&record.name);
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
                self.doubt_if_overtaken(name, &parsed);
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
                        server_modified_ms: record.record.server_modified_ms,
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
        self.unapplied.insert(id, deletions.clone());
        self.effects.push(Effect::RemoteChanges(RemoteBatch {
            id,
            records,
            deletions,
        }));
    }

    /// Whether a newer version than the one saved at `server_modified_ms` is here already.
    fn is_late(&self, name: &str, server_modified_ms: Option<i64>) -> bool {
        lock(&self.store)
            .is_late_copy(name, server_modified_ms)
            .unwrap_or(false)
    }

    /// Validates one fetched record. Anything not applied is kept in the inbox, never dropped,
    /// apart from a late copy of a version already replaced here.
    fn admit(&mut self, raw: RawRecord, now: i64) -> Option<RemoteRecord> {
        // Before it can replace what waits, or withdraw a queued delete.
        if self.is_late(&raw.name, raw.server_modified_ms) {
            return None;
        }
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
                    server_modified_ms: raw.server_modified_ms,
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
                // A newer version wrote it, so it was edited: a delete queued here must not go.
                let kept = keep(super::apply::NEWER_SCHEMA, &raw, self).and_then(|()| {
                    lock(&self.store).withdraw_delete(record.name.kind, &record.name.id)
                });
                if let Err(error) = kept {
                    self.hold_checkpoint(&error);
                }
                None
            }
            Verdict::Reject(_) => {
                if let Err(error) = keep(super::apply::INVALID, &raw, self) {
                    self.hold_checkpoint(&error);
                }
                None
            }
            Verdict::Accept(value) => {
                // Our own upload coming back, or a duplicate delivery: already what we hold.
                let known = lock(&self.store)
                    .entity_meta(record.name.kind, &record.name.id)
                    .ok()
                    .flatten();
                if known.is_some_and(|meta| {
                    !meta.deleted
                        && meta.synced_hash.as_deref() == Some(sha256_hex(&record.payload).as_str())
                }) {
                    // The same content, perhaps saved again since (changed, then changed back):
                    // held is this save now, or a copy from in between would pass for newer.
                    if record.server_modified_ms.is_some()
                        && let Err(error) = self.hold_version(&record, &system_fields)
                    {
                        self.hold_checkpoint(&error);
                    }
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

    /// iCloud holds what this Mac does, as `record`.
    fn hold_version(&self, record: &SyncRecord, system_fields: &[u8]) -> rusqlite::Result<()> {
        let version = CloudVersion {
            system_fields,
            server_modified_ms: record.server_modified_ms,
        };
        let store = lock(&self.store);
        store.set_system_fields(record.name.kind, &record.name.id, version)?;
        store.adopt_revision(record.name.kind, &record.name.id, record.revision)
    }

    /// A catch-up from scratch ran to the end. What iCloud no longer lists was deleted while this
    /// Mac was away; remove it here too, unless it was edited since (then the edit wins and it is
    /// uploaded again), or unless so much is missing that something is probably wrong.
    fn on_fetch_complete(&mut self, id: u64) {
        // The end of a fetch asked of a replaced engine or for another account says nothing
        // about what this one has listed.
        if id < self.first_counted_fetch {
            return;
        }
        // Only this ends a fetch: results and state updates arrive while it is still running.
        self.fetch_in_flight = false;
        self.fetch_completed = true;
        self.forget_answers_during(id);
        self.forget_fetch_failures();
        // A late answer to a fetch asked before the marked one vouches for nothing queued since.
        if let Some((first, mark)) = self.fetch_mark
            && id >= first
        {
            self.fetched_through = mark;
            self.fetch_mark = None;
        }
        self.settle_zone_check(id);
        self.flush_state();
        self.refetch_if_asked();
    }

    /// The end of a catch-up from scratch: what iCloud no longer lists was deleted.
    fn remove_unlisted(&mut self) {
        let Some(seen) = self.stale_seen.take() else {
            return;
        };
        let known = lock(&self.store).synced_entities().unwrap_or_default();
        let missing: Vec<RecordName> = known
            .iter()
            .filter_map(|(kind, id)| RecordName::new(*kind, id.clone()))
            .filter(|name| !seen.contains(&name.render()))
            .collect();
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
        self.drop_unlisted_copies(&seen);
        if missing.is_empty() {
            return;
        }
        let id = self.next_batch;
        self.next_batch += 1;
        self.unapplied.insert(id, missing.clone());
        self.effects.push(Effect::RemoteChanges(RemoteBatch {
            id,
            records: Vec::new(),
            deletions: missing,
        }));
    }

    /// A record waiting for its layout or portfolio is for one iCloud holds. Deleted while this
    /// Mac was away, it must not be applied when the parent turns up.
    fn drop_unlisted_copies(&mut self, listed: &HashSet<String>) {
        let dropped = {
            let store = lock(&self.store);
            store.inbox().and_then(|waiting| {
                waiting
                    .iter()
                    .filter(|r| {
                        r.reason == super::apply::ORPHAN && !listed.contains(&r.record_name)
                    })
                    .try_for_each(|r| store.remove_inbox(&r.record_name))
            })
        };
        if let Err(error) = dropped {
            self.note_store_error("drop records deleted in iCloud", &error);
        }
    }

    fn on_state(&mut self, bytes: Vec<u8>) {
        // The replaced engine's checkpoint would undo starting from scratch.
        if self.engines_starting > 0 {
            return;
        }
        self.pending_state = Some(bytes);
        self.flush_state();
    }

    /// The host applied a remote batch locally.
    pub fn remote_applied(&mut self, batch_id: u64) {
        self.unapplied.remove(&batch_id);
        let released = lock(&self.store).release_merged_edits();
        if let Err(error) = released {
            self.note_store_error("release merged changes for upload", &error);
        }
        self.flush_state();
        self.refetch_if_asked();
        self.pump();
    }

    /// Saves the engine checkpoint, but only once everything it covers has been applied.
    fn flush_state(&mut self) {
        if !self.unapplied.is_empty() {
            return;
        }
        // A catch-up compares what iCloud holds with what this Mac holds, so not before all that
        // was fetched is applied. What it removes has to be applied before it counts as done.
        if self.fetch_completed {
            self.remove_unlisted();
            if !self.unapplied.is_empty() {
                return;
            }
        }
        // Caught up: a fetch finished and everything it brought has been applied, whether or not
        // the engine had a new checkpoint to report.
        if self.fetch_completed {
            self.initial_fetch_done = true;
        }
        self.applied_through = self.fetched_through;
        self.finish_refetch();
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
            // The zone took it, so an earlier refusal for want of one is out of date. Judged
            // later, it would take what has been confirmed since for items the zone lost.
            self.zone_check = None;
        }
        let mut copied = false;
        for done in saved {
            if done.outbox_seq >= DATASET_SEQ {
                if self.dataset_inflight && done.outbox_seq == self.dataset_seq {
                    self.on_dataset_saved();
                }
                continue;
            }
            self.note_in_cloud(&done.name);
            self.note_answered(&done.name);
            let entry = self.inflight.remove(&done.outbox_seq);
            let Some(name) = RecordName::parse(&done.name) else {
                continue;
            };
            // Answered only after a newer save was fetched: what was sent is not what is held
            // there now. Whatever still waits goes again, over that one.
            if self.is_late(&done.name, done.server_modified_ms) {
                let retried = lock(&self.store).retry_now(done.outbox_seq);
                if let Err(error) = retried {
                    self.note_store_error("record an upload", &error);
                }
                continue;
            }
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
                                done.version(),
                                now,
                            )
                            .err(),
                    );
                    if let Some(sent) = sent {
                        match keep_landed_child(&store, &name, &sent, done.version(), now) {
                            Ok(kept) => copied |= kept,
                            Err(error) => failed.push(error),
                        }
                        // What this Mac sent is now what both sides agree on. Left as it was, a
                        // later merge reads anything this Mac removed before that upload as still
                        // present here, and drops it when another Mac sets it again.
                        if merge_of(name.kind, &name.id) == Merge::ThreeWay {
                            failed.extend(store.set_base_payload(name.kind, &name.id, &sent).err());
                        }
                    }
                }
                // Unknown what was sent (the entry was forgotten across an account change): keep
                // the new change tag and let the entity upload again; that is harmless.
                None => {
                    failed.extend(
                        store
                            .set_system_fields(name.kind, &name.id, done.version())
                            .err(),
                    );
                }
            }
            failed.extend(store.set_last_send(now).err());
            failed.extend(self.outlives_removal(&store, &name).err());
            drop(store);
            self.finish_upload_bookkeeping(failed);
        }
        if copied {
            self.apply_waiting_records();
        }
        for done in deleted {
            self.inflight.remove(&done.outbox_seq);
            let Some(name) = RecordName::parse(&done.name) else {
                continue;
            };
            let store = lock(&self.store);
            let mut failed = Vec::new();
            failed.extend(
                store
                    .ack_deleted(done.outbox_seq, name.kind, &name.id)
                    .err(),
            );
            failed.extend(store.set_last_send(now).err());
            drop(store);
            self.finish_upload_bookkeeping(failed);
        }
        for failure in failed {
            if failure.server_record.is_some() {
                self.note_in_cloud(&failure.name);
                self.note_answered(&failure.name);
            }
            self.on_failure(failure, now);
        }
    }

    /// iCloud has just accepted a record that a batch still waiting to apply removes: the upload
    /// is the newer word. Applying takes an item with nothing agreed on for an edited one, which
    /// stays and is uploaded again.
    fn outlives_removal(&self, store: &Store, name: &RecordName) -> rusqlite::Result<()> {
        if !self
            .unapplied
            .values()
            .any(|removed| removed.contains(name))
        {
            return Ok(());
        }
        store.forget_synced(name.kind, &name.id)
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
        if failure.outbox_seq >= DATASET_SEQ {
            if self.dataset_inflight && failure.outbox_seq == self.dataset_seq {
                self.on_dataset_refused(failure, now);
            }
            return;
        }
        let entry = self.inflight.remove(&failure.outbox_seq);
        let row = lock(&self.store)
            .outbox()
            .ok()
            .and_then(|rows| rows.into_iter().find(|r| r.seq == failure.outbox_seq));
        // The entry was superseded or already cleared; the next pass handles the new one.
        let Some(row) = row else { return };
        let attempts = row.attempts;
        // Nothing is wrong with this record, so nothing is said about it: it goes again once the
        // one that failed has been dealt with.
        if failure.kind == ErrorKind::BatchFailed {
            let delay = super::outbox::backoff_ms(attempts, row.seq, None);
            let _ = lock(&self.store).fail_outbox(row.seq, now + delay, &failure.message);
            return;
        }
        match classify(failure.kind, attempts, row.seq, failure.retry_after_s) {
            Disposition::RetryAfter(delay) => {
                self.retry_later(row.seq, now + delay, &failure);
            }
            Disposition::Persistent(delay) => {
                self.retry_later(row.seq, now + delay, &failure);
            }
            Disposition::EnsureZone => {
                self.on_zone_missing_for_send();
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
            let store = lock(&self.store);
            let version = CloudVersion {
                system_fields: &fields,
                server_modified_ms: record.server_modified_ms,
            };
            let _ = store.ack_saved(row.seq, row.kind, &row.sync_id, &hash, version, now);
            let _ = store.adopt_revision(row.kind, &row.sync_id, record.revision);
            let mut copied = false;
            if let Some(name) = RecordName::new(row.kind, row.sync_id.clone()) {
                copied = keep_landed_child(&store, &name, &record.payload, version, now)
                    .unwrap_or(false);
                let _ = self.outlives_removal(&store, &name);
            }
            drop(store);
            if copied {
                self.apply_waiting_records();
            }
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
            let version = CloudVersion {
                system_fields: &fields,
                server_modified_ms: record.server_modified_ms,
            };
            let _ = store.save_over(row.kind, &row.sync_id, version, record.revision);
            let _ = store.retry_now(row.seq);
            return;
        }
        if local_wins {
            // Save over the cloud's version: take its change tag and go again.
            let version = CloudVersion {
                system_fields: &fields,
                server_modified_ms: record.server_modified_ms,
            };
            let _ = store.save_over(row.kind, &row.sync_id, version, record.revision);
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
            self.unapplied.insert(id, Vec::new());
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
            last_error: self
                .failing()
                .or(self.last_error.as_ref())
                .map(|(_, message)| message.clone()),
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
        if !self.network_up
            || [&self.last_error, &self.fetch_error]
                .iter()
                .any(|error| matches!(error, Some((ErrorKind::Network, _))))
        {
            return Phase::WaitingForNetwork;
        }
        if let Some((kind, _)) = self.failing() {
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

impl<T: SyncTransport> SyncCore<T> {
    /// The error worth showing: one that cannot pass by itself, or one that has not passed after
    /// several tries. An upload's comes before a fetch's.
    fn failing(&self) -> Option<&(ErrorKind, String)> {
        let upload = self.last_error.as_ref().filter(|(kind, _)| {
            !is_transient(*kind)
                || (*kind == ErrorKind::Unknown && self.failure_streak >= UNEXPLAINED_FAILURES)
        });
        upload.or_else(|| {
            self.fetch_error.as_ref().filter(|(kind, _)| {
                *kind != ErrorKind::Network
                    && (!is_transient(*kind) || self.fetch_failures >= UNEXPLAINED_FAILURES)
            })
        })
    }
}

/// A drawing or transaction iCloud has just taken although this Mac no longer holds it: it went
/// with its layout or portfolio while the upload was on its way. A Mac is not sent its own upload
/// back, so a copy waits as one that arrived before its parent does.
fn keep_landed_child(
    store: &Store,
    name: &RecordName,
    payload: &[u8],
    // The version iCloud took.
    version: CloudVersion,
    now: i64,
) -> rusqlite::Result<bool> {
    let child = matches!(
        name.kind,
        EntityKind::LayoutDrawing | EntityKind::PortfolioTransaction
    );
    if !child || store.outbox_entry(name.kind, &name.id)?.is_some() {
        return Ok(false);
    }
    let Some(meta) = store
        .entity_meta(name.kind, &name.id)?
        .filter(|m| m.deleted)
    else {
        return Ok(false);
    };
    store.put_inbox_copy(
        &InboxRecord {
            record_name: name.render(),
            entity_type: name.kind.prefix().to_string(),
            schema_version: SCHEMA_VERSION,
            reason: super::apply::ORPHAN.to_string(),
            payload: payload.to_vec(),
            system_fields: Some(version.system_fields.to_vec()),
            revision: meta.revision.max(1) as u64,
            origin_device: meta.origin_device,
            modified_ms: now,
            server_modified_ms: version.server_modified_ms,
        },
        now,
    )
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

fn new_dataset_id() -> String {
    crate::store::sync::new_device_id()
}

/// The id a marker record carries; `None` when it is not one this version reads.
pub(in crate::sync) fn dataset_id_of(record: &RawRecord) -> Option<String> {
    let payload = crate::sync::record::from_wire(record.payload.clone())?;
    let value: Value = serde_json::from_slice(&payload).ok()?;
    let id = value.get("id")?.as_str()?;
    let legal = !id.is_empty()
        && id.len() <= 64
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    legal.then(|| id.to_string())
}
