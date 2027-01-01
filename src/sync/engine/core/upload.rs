//! Uploading: staging the outbox entries that are due, and taking them back when a send never ran.

use super::SyncCore;
use super::state::InFlight;
use crate::store::sync::{Load, OutboxOp, OutboxRow, OutboxState};
use crate::sync::engine::outbox::{Disposition, classify};
use crate::sync::record::{RecordName, SCHEMA_VERSION, SyncRecord, to_wire};
use crate::sync::transport::{ErrorKind, StagedChange, StagedOp, SyncTransport, TransportCommand};
use degenview_market_core::lock::lock;

const READ_QUEUE: &str = "read the changes waiting to upload";
/// Entries handed to the engine per stage command.
const STAGE_BATCH: usize = 100;
/// A staged change with the hash and payload of what it sends.
type Built = (StagedChange, Option<String>, Option<Vec<u8>>);

impl<T: SyncTransport> SyncCore<T> {
    /// Stages every due outbox entry that is not already on its way, and sends.
    pub fn pump(&mut self) {
        if !self.can_upload() {
            return;
        }
        let now = self.now();
        if self.sending.on_hold(now) {
            return;
        }
        let device = self.state().map(|s| s.device_id).unwrap_or_default();
        let busy = self.sending.items();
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
        let may_delete = !self.fetching.unanswered()
            && self.incoming.all_applied()
            && lock(&self.store).refetch_owed() == 0;
        let mut wants_fetch = false;
        let mut staged = Vec::new();
        for row in due {
            if self.sending.is_sending(row.seq) || busy.contains(&(row.kind, row.sync_id.clone())) {
                continue;
            }
            if row.op == OutboxOp::Delete
                && !(may_delete && self.fetching.has_applied_since(row.seq))
            {
                wants_fetch |= !self.fetching.has_fetched_since(row.seq);
                continue;
            }
            if staged.len() >= STAGE_BATCH {
                break;
            }
            if let Some((change, hash, payload)) = self.build(&row, &device) {
                self.sending.stage(
                    row.seq,
                    InFlight {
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
            let Some(account_hash) = self.session.account_hash() else {
                return;
            };
            self.transport.send(TransportCommand::Stage {
                account_hash: account_hash.to_string(),
                changes: staged,
            });
            self.transport.send(TransportCommand::Send);
        }
        // A fetch already unanswered will ask again when it ends.
        if wants_fetch && !self.fetching.unanswered() {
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

    pub(super) fn block(&mut self, seq: i64, reason: &str) {
        let result = lock(&self.store).set_outbox_state(seq, OutboxState::Blocked, Some(reason));
        if let Err(error) = result {
            self.note_store_error("mark a change as too large to upload", &error);
        }
    }

    /// Nothing staged is waited for any longer: it will be sent again. An engine being replaced
    /// still answers for what it was sending, and an answer says only which queue entry it is
    /// for, so each entry gets a new place: a late answer must not be taken for the next send's.
    pub(super) fn forget_inflight(&mut self) {
        self.marker.forget();
        let seqs = self.sending.forget();
        let renumbered = lock(&self.store).renumber_outbox(&seqs);
        if let Err(error) = renumbered {
            self.note_store_error("queue changes to send again", &error);
        }
    }

    /// The engine gave up on a whole send, so nothing will say what became of the entries staged
    /// for it. They are still in the outbox; free them and send again after a pause that grows
    /// while it keeps happening. (Waiting for a per-record result that never comes would leave them
    /// "in flight" until the next launch.)
    pub(super) fn on_send_failed(&mut self, kind: ErrorKind, message: String) {
        if matches!(classify(kind, 0, 0, None), Disposition::EnsureZone) {
            self.errors.tell(kind, message);
            self.on_zone_missing_for_send();
        } else {
            self.on_error(kind, message);
        }
        self.forget_inflight();
        self.sending.send_failed(self.now());
    }
}
