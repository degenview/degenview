//! Settings ▸ Market Data ▸ Tiingo, below the key: the history kept on this computer. This view only draws and
//! returns what was asked for; the host reads and saves.

use crate::i18n::tr;
use crate::ui::icons::Icon;
use crate::ui::settings::storage::format_bytes;
use crate::ui::settings::window::status_message;
use crate::ui::{kit, settings::card, theme};
use eframe::egui;

/// The space between the page's cards, as on the other Settings pages.
const CARD_GAP: f32 = 10.0;

#[derive(Default)]
pub struct TiingoState {
    /// What the host read of the history; `None` until it answers.
    pub history: Option<History>,
    /// The history was asked for on this visit to the page.
    requested: bool,
    /// "Delete the history?" is waiting for an answer.
    confirming: bool,
    pub deleting: bool,
    /// Why the last deletion failed.
    pub error: Option<String>,
}

/// What the page shows of the history.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    /// Whether it is downloaded in the background.
    pub background: bool,
    /// The file it is kept in.
    pub location: String,
    /// What it takes on disk.
    pub bytes: u64,
}

impl TiingoState {
    /// The page is no longer showing: the next visit reads the history again.
    pub fn leave(&mut self) {
        self.requested = false;
        self.confirming = false;
        self.error = None;
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TiingoAction {
    /// Read the history's state and hand it back.
    Refresh,
    /// Switch the background download on or off.
    SetBackground(bool),
    /// Delete the history kept on this computer.
    Delete,
}

pub fn history_body(ui: &mut egui::Ui, state: &mut TiingoState, actions: &mut Vec<TiingoAction>) {
    if !state.requested {
        state.requested = true;
        actions.push(TiingoAction::Refresh);
    }
    let Some(history) = &state.history else {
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
    ui.add_space(CARD_GAP);
    let title = tr!("Download history in the background");
    card::card(
        ui,
        Icon::Download,
        title,
        Some(tr!(
            "The 30 main pairs back to January 2020, a part at a time while the app runs: about 170 MB on disk, and more to download. Charts download what they show either way."
        )),
        |ui| {
            // From a copy of what was read: the page can see one click twice in a frame, and a
            // switch that flipped its own state would flip it back.
            let mut on = history.background;
            if card::switch(ui, &mut on) {
                actions.push(TiingoAction::SetBackground(on));
            }
        },
    );
    ui.add_space(CARD_GAP);
    let size = tr!(
        "{size} on this computer",
        size = format_bytes(history.bytes)
    );
    let button = tr!("Delete History…");
    let enabled = !state.deleting && history.bytes > 0;
    let reserve = kit::push_button_width(ui, None, button);
    card::card_reserving(
        ui,
        Icon::Trash,
        tr!("Price history"),
        Some(&size),
        reserve,
        |ui| {
            if kit::push_button(ui, None, button, enabled).clicked() {
                state.confirming = true;
            }
        },
    );
    if let Some(error) = &state.error {
        status_message(ui, error, true);
    }
    confirm_delete(ui.ctx(), state, actions);
}

fn confirm_delete(ctx: &egui::Context, state: &mut TiingoState, actions: &mut Vec<TiingoAction>) {
    if !state.confirming {
        return;
    }
    match kit::confirm(
        ctx,
        egui::Id::unique("settings-delete-tiingo-history"),
        &kit::Confirm {
            icon: Icon::Trash,
            title: tr!("Delete the price history?"),
            message: tr!(
                "The candles Tiingo sent are deleted from this computer. Charts download what they show again, and so does the background download if it is on, which spends requests of your plan."
            ),
            destructive: tr!("Delete History"),
        },
    ) {
        Some(kit::ConfirmOutcome::Confirmed) => {
            state.confirming = false;
            state.deleting = true;
            state.error = None;
            actions.push(TiingoAction::Delete);
        }
        Some(kit::ConfirmOutcome::Cancelled) => state.confirming = false,
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, vec2};

    /// Draws the history cards once with `events`, and returns what was asked for.
    fn frame(
        ctx: &egui::Context,
        state: &mut TiingoState,
        events: Vec<Event>,
    ) -> Vec<TiingoAction> {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 600.0))),
            events,
            ..RawInput::default()
        };
        let mut actions = Vec::new();
        let mut output = ctx.run_ui(input, |ui| history_body(ui, state, &mut actions));
        output.textures_delta.clear();
        actions
    }

    #[test]
    fn the_switch_asks_for_the_other_position_and_leaves_what_was_read() {
        let ctx = egui::Context::default();
        let mut state = TiingoState {
            history: Some(History::default()),
            requested: true,
            ..TiingoState::default()
        };
        // Every spot down the right edge, where the switch sits, until one answers.
        let asked = (20..300)
            .step_by(6)
            .find_map(|y| {
                let at = Pos2::new(570.0, y as f32);
                let button = |pressed| Event::PointerButton {
                    pos: at,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                };
                frame(&ctx, &mut state, vec![Event::PointerMoved(at)]);
                let actions = frame(&ctx, &mut state, vec![button(true), button(false)]);
                (!actions.is_empty()).then_some(actions)
            })
            .expect("a switch to click");
        assert!(
            asked
                .iter()
                .all(|action| *action == TiingoAction::SetBackground(true)),
            "{asked:?}"
        );
        assert_eq!(state.history, Some(History::default()), "the host saves it");
    }
}
