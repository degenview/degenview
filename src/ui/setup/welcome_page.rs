//! The first page: what the assistant is, every step in one list, and what it promises. The moving
//! picture above it is the page's header (`mod.rs`).

use super::{SetupAction, SetupView, rows, step_page::centered, words};
use crate::i18n::{tr, tr_c};
use crate::model::setup::StepKey;
use crate::platform;
use crate::ui::icons::Icon;
use crate::ui::kit::{self, REGULAR, SEMIBOLD, Tone, loading, size};
use crate::ui::theme;
use eframe::egui::{Id, Rect, Sense, Ui, Vec2, vec2};

/// The size of the busy indicator that stands in for the list while the machine is looked at.
const LOOKING: f32 = 40.0;
/// How tall the room for it is: about as much as a short list.
const LOOKING_ROOM: f32 = 176.0;

pub fn show(ui: &mut Ui, id: Id, view: &SetupView, ring: bool, actions: &mut Vec<SetupAction>) {
    ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
    let occasion = view.plan.occasion();
    centered(
        ui,
        words::welcome_title(occasion),
        size::TITLE2 + 4.0,
        SEMIBOLD,
        theme::text_primary(),
    );
    ui.add_space(6.0);
    centered(
        ui,
        words::welcome_subtitle(occasion),
        size::BODY,
        REGULAR,
        theme::text_secondary(),
    );
    ui.add_space(18.0);
    if view.looking {
        let (room, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), LOOKING_ROOM), Sense::hover());
        loading::LoadingIndicator::new().size(LOOKING).paint_at(
            ui,
            Rect::from_center_size(room.center(), Vec2::splat(LOOKING)),
        );
    } else {
        let list: Vec<rows::Row> = view.plan.steps().map(|step| row(step, view)).collect();
        if let Some(step) = rows::list(ui, id.with("steps"), &list, ring) {
            actions.push(SetupAction::Show(step));
        }
    }
    ui.add_space(18.0);
    kit::promises(
        ui,
        &[
            (Icon::Clock, tr!("About two minutes")),
            (Icon::LockFill, platform::keys_stay_hint()),
            (Icon::Sliders, tr!("Change anything later in Settings")),
        ],
    );
}

/// A step's row: what it costs, or that it is set up.
fn row(step: StepKey, view: &SetupView) -> rows::Row {
    let set_up = view.done.contains(&step);
    rows::Row {
        step,
        label: if set_up {
            tr_c!("setup status", "Set up")
        } else {
            words::chips(step).first().copied().unwrap_or_default()
        },
        tone: if set_up { Tone::Good } else { Tone::Neutral },
        opens: true,
    }
}
