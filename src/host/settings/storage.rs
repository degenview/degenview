//! Settings ▸ Storage: reading the cache's sizes and clearing it. Walking and deleting the folder
//! are disk work: both run off the UI thread and report back here.

use crate::service::cache::control;
use crate::service::cache::disk::{CacheStats, ClearOutcome};
use crate::service::notify::Notify;
use crate::ui::settings::storage::{StorageAction, StorageState};
use eframe::egui;
use std::sync::mpsc::{self, Receiver, Sender};

/// What the background work reports, on the UI thread's next frame.
enum Event {
    Stats(CacheStats),
    Cleared(ClearOutcome),
}

pub(super) struct StoragePage {
    sender: Sender<Event>,
    receiver: Receiver<Event>,
}

impl Default for StoragePage {
    fn default() -> Self {
        let (sender, receiver) = mpsc::channel();
        Self { sender, receiver }
    }
}

impl StoragePage {
    /// Takes what finished: fresh sizes, or a clear that has completed.
    pub(super) fn refresh(&self, state: &mut StorageState) {
        while let Ok(event) = self.receiver.try_recv() {
            match event {
                Event::Stats(stats) => state.stats = Some(stats),
                Event::Cleared(outcome) => state.finish_clear(outcome),
            }
        }
    }

    pub(super) fn apply(&self, action: StorageAction, ctx: &egui::Context) {
        let sender = self.sender.clone();
        let done = Notify::from(ctx);
        match action {
            StorageAction::Refresh => control::stats_in_background(move |stats| {
                let _ = sender.send(Event::Stats(stats));
                done.notify();
            }),
            StorageAction::Clear => control::clear_in_background(ctx, move |outcome| {
                let _ = sender.send(Event::Cleared(outcome));
                let _ = sender.send(Event::Stats(control::stats()));
                done.notify();
            }),
        }
    }
}
