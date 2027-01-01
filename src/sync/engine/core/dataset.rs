//! The marker record: which data iCloud holds, so that data deleted and uploaded again is told from
//! the data this Mac joined.

use super::{Account, SyncCore};
use crate::sync::engine::outbox::{Disposition, classify};
use crate::sync::record::policy::EntityKind;
use crate::sync::record::{RecordName, SCHEMA_VERSION, SyncRecord};
use crate::sync::transport::{
    ErrorKind, RawRecord, SendFailure, StagedChange, StagedOp, SyncTransport,
};
use degenview_market_core::lock::lock;
use serde_json::Value;

/// The record that names the data iCloud holds: `{"id": …}`, made once by the first Mac that has
/// none to put there, and never edited. Data deleted and uploaded again has another one, which is
/// how a Mac that comes back later, and was told nothing of the deletion, can tell. It looks like
/// a setting to the apps that know no better, and is kept apart from the ones that do.
pub(super) const DATASET_RECORD: &str = "setting.sync.dataset";
/// Where this upload's numbers start, in place of an outbox entry's: not a row, never a real
/// number. Each attempt takes the next one, so a late answer for an earlier attempt (from an
/// engine being replaced) is not taken for the answer to this one.
pub(super) const DATASET_SEQ: i64 = 1 << 52;
/// How long a marker upload that failed for a reason of its own waits.
const DATASET_RETRY_MS: i64 = 30_000;

impl<T: SyncTransport> SyncCore<T> {
    /// The marker, once a fetch of this session has shown whether iCloud has one already. It is
    /// made new in iCloud only: if one is there, the save is refused and that one is taken.
    pub(super) fn dataset_change(&mut self, device: &str, now: i64) -> Option<StagedChange> {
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

    /// The marker of the data iCloud holds, as a fetch or a refused upload shows it. A Mac that
    /// knows another one is looking at other data than it joined: deleted, then uploaded again.
    pub(super) fn on_dataset(&mut self, id: String) {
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

    pub(super) fn on_dataset_saved(&mut self) {
        self.dataset_inflight = false;
        if let Some(id) = self.dataset_candidate.take() {
            let kept = lock(&self.store).set_dataset_id(Some(&id));
            if let Err(error) = kept {
                self.note_store_error("remember which data iCloud holds", &error);
            }
        }
    }

    pub(super) fn on_dataset_refused(&mut self, failure: SendFailure, now: i64) {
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
