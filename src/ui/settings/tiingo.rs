//! Settings ▸ Tiingo, below the key: the history kept on this computer. This view only draws and
//! returns what was asked for; the host reads and saves.

use crate::i18n::tr;
use crate::ui::icons::Icon;
use crate::ui::{kit, settings::card, theme};
use eframe::egui;

#[derive(Default)]
pub struct TiingoState {
    /// What the host read of the history; `None` until it answers.
    pub history: Option<History>,
    /// The history was asked for on this visit to the page.
    requested: bool,
}

/// What the page shows of the history.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    /// Whether it is downloaded in the background.
    pub background: bool,
    /// The file it is kept in.
    pub location: String,
}

impl TiingoState {
    /// The page is no longer showing: the next visit reads the history again.
    pub fn leave(&mut self) {
        self.requested = false;
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TiingoAction {
    /// Read the history's state and hand it back.
    Refresh,
    /// Switch the background download on or off.
    SetBackground(bool),
}

pub fn history_body(ui: &mut egui::Ui, state: &mut TiingoState, actions: &mut Vec<TiingoAction>) {
    if !state.requested {
        state.requested = true;
        actions.push(TiingoAction::Refresh);
    }
    let Some(history) = &mut state.history else {
        return;
    };
    kit::notice_card(
        ui,
        Icon::InfoCircle,
        theme::text_secondary(),
        tr!("History is kept on this computer"),
        Some(&tr!(
            "Each pair's half-hour candles are downloaded once and kept in {path}. Charts from 30 minutes to a month are built from them, and the socket keeps them current. The free plan allows 50 requests an hour.",
            path = history.location
        )),
        None,
    );
    let title = tr!("Download history in the background");
    card::card(
        ui,
        Icon::Download,
        title,
        Some(tr!(
            "The 30 main pairs back to January 2020, a part at a time while the app runs: about 170 MB on disk, and more to download. Charts download what they show either way."
        )),
        |ui| {
            if kit::switch(ui, &mut history.background, title).clicked() {
                actions.push(TiingoAction::SetBackground(history.background));
            }
        },
    );
}
