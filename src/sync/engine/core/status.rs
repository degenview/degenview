//! What the settings page shows, worked out from everything the core knows.

use super::{Account, CloudDelete, PauseReason, Phase, Status, SyncCore};
use crate::store::sync::{OutboxState, SyncState};
use crate::sync::engine::outbox::is_transient;
use crate::sync::transport::{ErrorKind, SyncTransport};
use degenview_market_core::lock::lock;

/// Failed uploads in a row, with no recognised cause, after which the page says so.
const UNEXPLAINED_FAILURES: u32 = 3;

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

    /// Whether a fetch the user would notice is running.
    fn fetching_visibly(&self) -> bool {
        self.fetch_in_flight && !self.quiet_fetch
    }
}
