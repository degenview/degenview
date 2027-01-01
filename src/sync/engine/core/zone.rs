//! The zone in iCloud that holds the data: this Mac deleting it, another Mac having deleted it, and
//! an upload finding none.

use super::{CloudDelete, PauseReason, SyncCore};
use crate::sync::transport::{ErrorKind, SyncTransport, TransportCommand, ZoneEvent};
use degenview_market_core::lock::lock;

impl<T: SyncTransport> SyncCore<T> {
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

    /// Another Mac deleted the data in iCloud: nothing local goes, and nothing is sent until the
    /// user answers. A catch-up in progress has nothing left to compare with, and would take
    /// the empty zone for everything having been deleted one by one.
    pub(super) fn pause_for_deleted_data(&mut self) {
        self.pause = Some(PauseReason::RemoteDataDeleted);
        self.stale_seen = None;
        self.zone_check = None;
        let kept = lock(&self.store).set_cloud_data_deleted();
        if let Err(error) = kept {
            self.note_store_error("remember that iCloud's data was deleted", &error);
        }
    }

    pub(super) fn on_zone(&mut self, event: ZoneEvent) {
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

    /// iCloud refused an upload because the zone is not there. A fetch is asked before judging:
    /// it may bring the reason, a deletion or a reset of encrypted data, that this Mac has not
    /// heard yet.
    pub(super) fn on_zone_missing_for_send(&mut self) {
        if self.state().is_some_and(|s| s.initial_sync_done) && self.pause.is_none() {
            self.zone_check.get_or_insert(self.next_fetch);
            self.start_fetch(true);
        } else {
            self.on_zone_missing();
        }
    }

    /// Judges the missing zone once a fetch asked after the refusal has ended.
    pub(super) fn settle_zone_check(&mut self, fetch: u64) {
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
    pub(super) fn on_zone_missing(&mut self) {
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
}

/// What the user is told when iCloud could not delete their data.
pub(super) fn delete_failure_text(kind: ErrorKind, message: &str) -> String {
    match kind {
        ErrorKind::Network => "DegenView couldn't reach iCloud.".to_string(),
        ErrorKind::AccountUnavailable => "iCloud isn't available right now.".to_string(),
        ErrorKind::Permission => "DegenView isn't allowed to change this iCloud data.".to_string(),
        _ if message.is_empty() => "iCloud didn't confirm the deletion.".to_string(),
        _ => format!("iCloud didn't confirm the deletion ({message})."),
    }
}
