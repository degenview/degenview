//! What the settings page shows, worked out from everything the core knows.

use super::state::Account;
use super::{PauseReason, Phase, Status, SyncCore};
use crate::store::sync::{OutboxState, SyncState};
use crate::sync::transport::SyncTransport;
use degenview_market_core::lock::lock;

impl<T: SyncTransport> SyncCore<T> {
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
            last_error: self.errors.message().map(String::from),
            cloud_deleted: self.zone.deleted(),
            cloud_deleting: self.zone.deleting(),
            cloud_delete_error: self.zone.deletion_error().map(String::from),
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
        if let Some(reason) = self.session.pause() {
            return Phase::Paused(reason);
        }
        match self.session.account() {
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
        if !self.session.network_up() || self.errors.lost_network() {
            return Phase::WaitingForNetwork;
        }
        if let Some((kind, _)) = self.errors.failing() {
            return Phase::Error(kind);
        }
        if self.zone.deleting() {
            return Phase::Syncing;
        }
        if !state.initial_sync_done {
            // The join prompt stays up while a background poll runs behind it.
            return if self.fetching.caught_up() {
                Phase::AwaitingJoin
            } else if self.fetching.visible() {
                Phase::Syncing
            } else {
                Phase::Ready
            };
        }
        if pending > 0
            || !self.sending.is_idle()
            || self.fetching.visible()
            || !self.incoming.all_applied()
        {
            return Phase::Syncing;
        }
        if attention > 0 {
            return Phase::NeedsAttention;
        }
        if self.fetching.caught_up() {
            Phase::UpToDate
        } else {
            Phase::Ready
        }
    }
}
