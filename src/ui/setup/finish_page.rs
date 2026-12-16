//! The last page: a check, and what became of every step. A step that is not set up can be opened
//! from here.

use super::{SetupAction, SetupView, rows, step_page::centered};
use crate::i18n::{tr, tr_c};
use crate::model::setup::StepKey;
use crate::platform;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{GREEN, REGULAR, SEMIBOLD, Tone, size};
use crate::ui::theme;
use eframe::egui::{Id, Rect, Sense, Ui, Vec2, vec2};

const CHECK: f32 = 36.0;

pub fn show(ui: &mut Ui, id: Id, view: &SetupView, ring: bool, actions: &mut Vec<SetupAction>) {
    ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
    ui.add_space(6.0);
    let (check, _) = ui.allocate_exact_size(vec2(ui.available_width(), CHECK), Sense::hover());
    icons::paint(
        ui.painter(),
        Rect::from_center_size(check.center(), Vec2::splat(CHECK)),
        Icon::CheckCircle,
        GREEN,
    );
    ui.add_space(14.0);
    centered(
        ui,
        tr!("You\u{2019}re All Set"),
        size::TITLE2 + 4.0,
        SEMIBOLD,
        theme::text_primary(),
    );
    ui.add_space(6.0);
    centered(
        ui,
        if all_set_up(view) {
            tr!("Everything is ready.")
        } else {
            platform::setup_again_hint()
        },
        size::BODY,
        REGULAR,
        theme::text_secondary(),
    );
    ui.add_space(18.0);
    let list: Vec<rows::Row> = view.plan.steps().map(|step| row(step, view)).collect();
    if let Some(step) = rows::list(ui, id.with("steps"), &list, ring) {
        actions.push(SetupAction::Show(step));
    }
}

/// Whether every step that is a setting is set up.
fn all_set_up(view: &SetupView) -> bool {
    view.plan
        .steps()
        .filter(|step| !step.is_action())
        .all(|step| view.done.contains(&step))
}

fn row(step: StepKey, view: &SetupView) -> rows::Row {
    if view.done.contains(&step) {
        return rows::Row {
            step,
            label: tr_c!("setup status", "Set up"),
            tone: Tone::Good,
            opens: false,
        };
    }
    rows::Row {
        step,
        label: if step.is_action() {
            tr!("Not now")
        } else {
            tr!("Skipped")
        },
        tone: Tone::Neutral,
        opens: true,
    }
}
