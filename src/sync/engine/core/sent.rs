//! What iCloud answered to an upload: accepted, refused, or changed there since.

use super::dataset::DATASET_SEQ;
use super::{Account, Effect, Inflight, RemoteBatch, RemoteRecord, SyncCore};
use crate::model::encoding::sha256_hex;
use crate::store::Store;
use crate::store::sync::{CloudVersion, InboxRecord, OutboxOp, OutboxRow};
use crate::sync::engine::apply;
use crate::sync::engine::outbox::{Disposition, backoff_ms, classify};
use crate::sync::record::policy::{EntityKind, Merge, merge_of};
use crate::sync::record::validate::{Verdict, validate};
use crate::sync::record::{RecordName, SCHEMA_VERSION};
use crate::sync::transport::{ErrorKind, SendFailure, SyncTransport};
use degenview_market_core::lock::lock;

/// Merges tried for one edit before the newer side is simply kept. The apply layer normally
/// settles it in one; this stops a record it cannot merge from bouncing forever.
const MAX_MERGE_ATTEMPTS: i64 = 5;
/// How long an edit waits for the apply layer to merge it with the cloud's newer version.
const MERGE_RETRY_MS: i64 = 5_000;

impl<T: SyncTransport> SyncCore<T> {
    pub(super) fn on_sent(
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
            let delay = backoff_ms(attempts, row.seq, None);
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
                let delay = backoff_ms(attempts, row.seq, None);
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
            reason: apply::ORPHAN.to_string(),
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
