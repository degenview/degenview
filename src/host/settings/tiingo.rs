//! Settings ▸ Market Data ▸ Tiingo: the history kept on this computer, and deleting it.

use crate::i18n::tr;
use crate::service::archive;
use crate::service::notify::Notify;
use crate::store::Store;
use crate::ui::settings::tiingo::{History, TiingoAction, TiingoState};
use eframe::egui;
use std::sync::mpsc::{self, Receiver, Sender};

/// How a deletion ended, for the UI thread's next frame.
type Deletion = Result<(), archive::DeleteError>;

pub(super) struct TiingoPage {
    sender: Sender<Deletion>,
    receiver: Receiver<Deletion>,
}

impl Default for TiingoPage {
    fn default() -> Self {
        let (sender, receiver) = mpsc::channel();
        Self { sender, receiver }
    }
}

impl TiingoPage {
    /// Takes the outcome of a deletion that has finished.
    pub(super) fn refresh(&self, store: &Store, state: &mut TiingoState) {
        while let Ok(result) = self.receiver.try_recv() {
            state.deleting = false;
            state.error = result.err().map(|error| match error {
                archive::DeleteError::Delete(error) => {
                    tr!("The history could not be deleted: {error}", error = error)
                }
                archive::DeleteError::Compact(error) => tr!(
                    "The history was deleted, but its file could not be made smaller: {error}",
                    error = error
                ),
            });
            state.history = Some(read_history(store));
        }
    }

    pub(super) fn apply(
        &self,
        action: TiingoAction,
        store: &Store,
        ctx: &egui::Context,
        state: &mut TiingoState,
    ) {
        match action {
            TiingoAction::Refresh => {}
            TiingoAction::SetBackground(on) => {
                // The switch shows what is read back, so a write that failed puts it back.
                if let Err(error) = store.set_setting(archive::SETTING_KEY, &on) {
                    eprintln!("DegenView: could not save the Tiingo download switch: {error}");
                } else {
                    archive::set_enabled(on);
                }
            }
            TiingoAction::Delete => {
                // Rewriting a large file takes a while: off the UI thread.
                let sender = self.sender.clone();
                let done = Notify::from(ctx);
                archive::delete_history_in_background(move |result| {
                    let _ = sender.send(result);
                    done.notify();
                });
            }
        }
        state.history = Some(read_history(store));
    }
}

fn read_history(store: &Store) -> History {
    History {
        background: store.setting(archive::SETTING_KEY).unwrap_or(false),
        location: crate::service::candle_archive_path()
            .map(|path| path.display().to_string())
            .unwrap_or_default(),
        bytes: archive::bytes_on_disk(),
    }
}
