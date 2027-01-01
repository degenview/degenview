//! Catching up from scratch: everything is fetched again, and what iCloud no longer lists by the end
//! was deleted while this Mac was away.

use super::{Effect, RemoteBatch, SyncCore};
use crate::sync::engine::apply;
use crate::sync::record::RecordName;
use crate::sync::transport::{ErrorKind, SyncTransport, TransportCommand};
use degenview_market_core::lock::lock;
use std::collections::HashSet;

/// Deletions found by catching up are applied unless they would remove this many items and over a
/// quarter of what is synced: that looks like a problem, not a clean-up, so nothing is removed.
const STALE_DELETE_LIMIT: usize = 20;

impl<T: SyncTransport> SyncCore<T> {
    /// Starts noting what iCloud holds, to remove the rest when the catch-up ends. Owed on disk
    /// until then: a checkpoint saved half way through would not report those deletions again.
    pub(super) fn begin_catch_up(&mut self) {
        let owed = lock(&self.store).owe_refetch();
        if let Err(error) = owed {
            self.note_store_error("remember to catch up", &error);
        }
        self.stale_seen = Some(HashSet::new());
    }

    /// Drops the checkpoint and fetches everything again.
    pub(super) fn restart_from_scratch(&mut self) {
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

    /// Records this Mac dropped have to be handed over again, which only a catch-up from the start
    /// does. Not while a fetch is unanswered: its end would be taken for the catch-up's.
    pub(super) fn refetch_if_asked(&mut self) {
        if self.fetch_mark.is_none()
            && self.unapplied.is_empty()
            && self.can_sync()
            && lock(&self.store).refetch_owed() > self.refetch_serving
        {
            self.restart_from_scratch();
        }
    }

    /// iCloud holds this record, so a catch-up in progress must not take it for deleted. Not
    /// said by an engine being replaced: the new one's fetch from the start is asked after
    /// whatever the old one did, and may rightly no longer list it.
    pub(super) fn note_in_cloud(&mut self, name: &str) {
        if self.engines_starting > 0 {
            return;
        }
        if let Some(seen) = self.stale_seen.as_mut() {
            seen.insert(name.to_string());
        }
    }

    /// The end of a catch-up from scratch: what iCloud no longer lists was deleted.
    pub(super) fn remove_unlisted(&mut self) {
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
                    .filter(|r| r.reason == apply::ORPHAN && !listed.contains(&r.record_name))
                    .try_for_each(|r| store.remove_inbox(&r.record_name))
            })
        };
        if let Err(error) = dropped {
            self.note_store_error("drop records deleted in iCloud", &error);
        }
    }

    /// The fetch from the start this engine is making has ended and all of it is applied, so
    /// what it was owed for is back.
    pub(super) fn finish_refetch(&mut self) {
        if self.refetch_serving == 0 || !self.fetch_completed {
            return;
        }
        let finished = lock(&self.store).finish_refetch(self.refetch_serving);
        match finished {
            Ok(()) => self.refetch_serving = 0,
            Err(error) => self.note_store_error("finish fetching again", &error),
        }
    }
}
