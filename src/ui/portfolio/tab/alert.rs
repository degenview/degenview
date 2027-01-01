//! The small sheet that tells of a problem and is dismissed with OK.

use crate::i18n::tr;
use crate::ui::icons::Icon;
use crate::ui::kit::sheet;
use crate::ui::theme;
use eframe::egui::{Align, Context, Id, Layout};

/// Draws the sheet. Returns whether OK was clicked.
pub(super) fn show(ctx: &Context, id: Id, width: f32, title: &str, message: &str) -> bool {
    let mut dismissed = false;
    sheet::show(ctx, id, width, |ui| {
        ui.add_space(20.0);
        sheet::inset(ui, |ui| {
            sheet::header(ui, Icon::Triangle, title, message, theme::ORANGE);
            ui.add_space(20.0);
        });
        ui.separator();
        sheet::inset(ui, |ui| {
            ui.add_space(12.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                dismissed = ui.button(tr!("OK")).clicked();
            });
            ui.add_space(12.0);
        });
    });
    dismissed
}
