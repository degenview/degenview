//! Fetching: asking iCloud what changed, judging each record it sends, handing what passes to the
//! host, and saving the engine's checkpoint once all of it is applied.

use super::dataset::DATASET_RECORD;
use super::{PauseReason, RemoteRecord, SyncCore, dataset_id_of};
use crate::model::encoding::sha256_hex;
use crate::store::sync::{CloudVersion, InboxRecord};
use crate::sync::engine::apply;
use crate::sync::record::validate::{Verdict, validate};
use crate::sync::record::{RecordName, SyncRecord};
use crate::sync::transport::{ErrorKind, RawRecord, SyncTransport, TransportCommand};
use degenview_market_core::lock::lock;

const KEEP_FETCHED: &str = "keep what iCloud sent";
const SAVE_POSITION: &str = "save the sync position";

impl<T: SyncTransport> SyncCore<T> {
    pub(super) fn request_fetch(&mut self) {
        self.start_fetch(false);
    }

    pub(super) fn start_fetch(&mut self, quiet: bool) {
        let now = self.now();
        self.fetching.want(quiet);
        if self.can_sync() && self.fetching.may_ask(now) {
            let queue = lock(&self.store).outbox_high_water().unwrap_or(0);
            let id = self.fetching.ask(quiet, now, queue);
            self.transport.send(TransportCommand::Fetch { id });
        }
    }

    /// No answer to anything asked of the engine before now counts.
    pub(super) fn forget_fetches(&mut self) {
        self.fetching.forget();
        self.zone.forget_check();
    }

    pub(super) fn on_fetched(&mut self, raw: Vec<RawRecord>, deletions: Vec<String>) {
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
        if self.session.pause() == Some(PauseReason::RemoteDataDeleted) {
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
                &[apply::UNKNOWN_TYPE, apply::NEWER_SCHEMA, apply::INVALID]
            } else {
                &[
                    apply::UNKNOWN_TYPE,
                    apply::NEWER_SCHEMA,
                    apply::INVALID,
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
        self.hand_over(records, deletions);
    }

    /// Whether a newer version than the one saved at `server_modified_ms` is here already.
    pub(super) fn is_late(&self, name: &str, server_modified_ms: Option<i64>) -> bool {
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
                if let Err(error) = keep(apply::UNKNOWN_TYPE, &unknown, self) {
                    self.hold_checkpoint(&error);
                }
                return None;
            }
        };
        match validate(&record) {
            Verdict::NewerSchema => {
                // A newer version wrote it, so it was edited: a delete queued here must not go.
                let kept = keep(apply::NEWER_SCHEMA, &raw, self).and_then(|()| {
                    lock(&self.store).withdraw_delete(record.name.kind, &record.name.id)
                });
                if let Err(error) = kept {
                    self.hold_checkpoint(&error);
                }
                None
            }
            Verdict::Reject(_) => {
                if let Err(error) = keep(apply::INVALID, &raw, self) {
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

    /// Fetched data could not be set aside durably. The checkpoint must not move past it, so it
    /// counts as never applied, which keeps `flush_state` closed until the app is launched again
    /// and iCloud sends it once more.
    fn hold_checkpoint(&mut self, error: &impl std::fmt::Display) {
        self.incoming.lose();
        self.note_store_error(KEEP_FETCHED, error);
    }

    /// A catch-up from scratch ran to the end. What iCloud no longer lists was deleted while this
    /// Mac was away; remove it here too, unless it was edited since (then the edit wins and it is
    /// uploaded again), or unless so much is missing that something is probably wrong.
    pub(super) fn on_fetch_complete(&mut self, id: u64) {
        if !self.fetching.finished(id) {
            return;
        }
        self.errors.forget_fetch_failures();
        self.settle_zone_check(id);
        self.flush_state();
        self.refetch_if_asked();
    }

    pub(super) fn on_fetch_failed(&mut self, id: u64, kind: ErrorKind, message: String) {
        if !self.fetching.failed(id) {
            return;
        }
        // Kept whatever is done about it: a recovery that does not work must not stay unseen.
        self.errors.fetch_failed(kind, message);
        self.recover_from(kind);
    }

    pub(super) fn on_state(&mut self, bytes: Vec<u8>) {
        // The replaced engine's checkpoint would undo starting from scratch.
        if self.session.hears_replaced_engine() {
            return;
        }
        self.incoming.keep_checkpoint(bytes);
        self.flush_state();
    }

    /// The host applied a remote batch locally.
    pub fn remote_applied(&mut self, batch_id: u64) {
        self.incoming.applied(batch_id);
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
        if !self.incoming.all_applied() {
            return;
        }
        // A catch-up compares what iCloud holds with what this Mac holds, so not before all that
        // was fetched is applied. What it removes has to be applied before it counts as done.
        if self.fetching.completed() {
            self.remove_unlisted();
            if !self.incoming.all_applied() {
                return;
            }
        }
        self.fetching.all_applied();
        self.finish_refetch();
        let Some(bytes) = self.incoming.take_checkpoint() else {
            return;
        };
        let account = self.session.account_hash();
        let saved = lock(&self.store).save_engine_state(Some(&bytes), account, self.now());
        match saved {
            Ok(()) => self.clear_store_error(SAVE_POSITION),
            Err(error) => {
                // Not saved: keep it, and try again with the next acknowledgement or fetch.
                self.incoming.keep_checkpoint(bytes);
                self.note_store_error(SAVE_POSITION, &error);
            }
        }
        self.fetching.reached_checkpoint();
    }
}
