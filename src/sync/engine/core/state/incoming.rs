//! What was handed to the host and not applied yet, and the engine checkpoint that waits for it.

use crate::sync::engine::core::{RemoteBatch, RemoteRecord};
use crate::sync::record::RecordName;
use std::collections::HashMap;

#[derive(Debug)]
pub struct Incoming {
    next_batch: u64,
    /// Batches handed to the host and not yet applied, each with the records it removes.
    unapplied: HashMap<u64, Vec<RecordName>>,
    /// Something fetched was neither applied nor set aside, so nothing counts as applied any more.
    lost: bool,
    /// The newest checkpoint the engine reported that is not saved.
    checkpoint: Option<Vec<u8>>,
}

impl Default for Incoming {
    fn default() -> Self {
        Self {
            next_batch: 1,
            unapplied: HashMap::new(),
            lost: false,
            checkpoint: None,
        }
    }
}

impl Incoming {
    /// A batch for the host to apply, waited for until [`Self::applied`].
    pub fn hand_over(
        &mut self,
        records: Vec<RemoteRecord>,
        deletions: Vec<RecordName>,
    ) -> RemoteBatch {
        let id = self.next_batch;
        self.next_batch += 1;
        self.unapplied.insert(id, deletions.clone());
        RemoteBatch {
            id,
            records,
            deletions,
        }
    }

    pub fn applied(&mut self, batch: u64) {
        self.unapplied.remove(&batch);
    }

    /// Fetched data could not be set aside durably. The checkpoint must not move past it, so it
    /// stays where it is until the app is launched again and iCloud sends that data once more.
    pub fn lose(&mut self) {
        self.lost = true;
    }

    pub fn all_applied(&self) -> bool {
        self.unapplied.is_empty() && !self.lost
    }

    /// Whether a batch still waiting to be applied removes this record.
    pub fn removes(&self, name: &RecordName) -> bool {
        self.unapplied
            .values()
            .any(|removed| removed.contains(name))
    }

    /// The engine reported a checkpoint, or one could not be saved and is to be tried again.
    pub fn keep_checkpoint(&mut self, bytes: Vec<u8>) {
        self.checkpoint = Some(bytes);
    }

    pub fn take_checkpoint(&mut self) -> Option<Vec<u8>> {
        self.checkpoint.take()
    }

    pub fn drop_checkpoint(&mut self) {
        self.checkpoint = None;
    }
}
