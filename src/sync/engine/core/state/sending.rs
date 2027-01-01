//! What is on its way to iCloud, and when the next send may start.

use crate::sync::engine::outbox::backoff_ms;
use crate::sync::record::policy::EntityKind;
use std::collections::{HashMap, HashSet};

/// An outbox entry handed to the engine and not answered yet.
#[derive(Debug, Clone)]
pub struct InFlight {
    pub kind: EntityKind,
    pub sync_id: String,
    pub hash: Option<String>,
    /// What was sent, to become the common ancestor of the next three-way merge once accepted.
    pub payload: Option<Vec<u8>>,
}

#[derive(Debug, Default)]
pub struct Sending {
    /// By outbox entry (`seq`).
    in_flight: HashMap<i64, InFlight>,
    /// Sends in a row the engine could not carry out at all, and when the next may start.
    failed_sends: i64,
    hold_until_ms: i64,
}

impl Sending {
    pub fn on_hold(&self, now: i64) -> bool {
        now < self.hold_until_ms
    }

    pub fn stage(&mut self, seq: i64, entry: InFlight) {
        self.in_flight.insert(seq, entry);
    }

    /// iCloud answered for this entry, one way or the other.
    pub fn answered(&mut self, seq: i64) -> Option<InFlight> {
        self.in_flight.remove(&seq)
    }

    pub fn is_idle(&self) -> bool {
        self.in_flight.is_empty()
    }

    pub fn is_sending(&self, seq: i64) -> bool {
        self.in_flight.contains_key(&seq)
    }

    /// The items something is on its way for.
    pub fn items(&self) -> HashSet<(EntityKind, String)> {
        self.in_flight
            .values()
            .map(|entry| (entry.kind, entry.sync_id.clone()))
            .collect()
    }

    /// Waits for no answer any longer. Returns the entries that were on their way, oldest first.
    pub fn forget(&mut self) -> Vec<i64> {
        let mut seqs: Vec<i64> = self.in_flight.drain().map(|(seq, _)| seq).collect();
        seqs.sort_unstable();
        seqs
    }

    /// The engine could not carry out a send: the next waits, longer each time it happens again.
    pub fn send_failed(&mut self, now: i64) {
        let delay = backoff_ms(self.failed_sends, 0, None);
        self.failed_sends = self.failed_sends.saturating_add(1);
        self.hold_until_ms = now + delay;
    }

    /// iCloud took something, so sends are carried out again.
    pub fn send_worked(&mut self) {
        self.failed_sends = 0;
    }
}
