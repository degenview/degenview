//! The star and the cross in the top right corner of a card in the grid, the same on a market chart
//! and on a portfolio card.

use crate::i18n::tr;
use crate::ui::icons::{self, Icon};
use crate::ui::theme;
use eframe::egui::{self, Color32, Vec2};

/// The centre of a header's first row, from the header's top. A market chart's drag handle, its
/// name and these buttons all stand on it.
pub(in crate::ui) const TITLE_LINE: f32 = 13.0;
/// The side of each button.
const SIZE: f32 = 22.0;
/// Between the two.
const GAP: f32 = 2.0;
/// Between them and what stands left of them.
const AFTER: f32 = 4.0;
/// Right of the cross, and above both: the same, so the corner reads even.
const INSET: f32 = TITLE_LINE - SIZE / 2.0;

/// How far the buttons reach into a header from its right edge, the gap after them included.
pub(in crate::ui) fn reach(closable: bool) -> f32 {
    row_width(closable) + AFTER
}

fn row_width(closable: bool) -> f32 {
    INSET + SIZE + if closable { GAP + SIZE } else { 0.0 }
}

/// Draws the star, and beyond it the cross of a card that can be removed, into a header's
/// right-to-left end. They share one row, so neither moves the other. Returns the star's response
/// and whether the cross was clicked.
pub(in crate::ui) fn show(
    ui: &mut egui::Ui,
    closable: bool,
    star: (Icon, Color32, &str),
) -> (egui::Response, bool) {
    ui.spacing_mut().item_spacing.x = AFTER;
    let width = row_width(closable);
    ui.allocate_ui_with_layout(
        Vec2::new(width, ui.available_height()),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            ui.add_space(INSET);
            ui.allocate_ui_with_layout(
                Vec2::new(width, SIZE),
                egui::Layout::right_to_left(egui::Align::Min),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(INSET);
                    let remove = closable && {
                        let remove = icons::button(
                            ui,
                            Icon::Xmark,
                            SIZE,
                            theme::text_secondary(),
                            tr!("Remove Chart"),
                        )
                        // A header is drawn over the plot, whose crosshair cursor would show here.
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked();
                        ui.add_space(GAP);
                        remove
                    };
                    let (icon, color, tip) = star;
                    let star = icons::button(ui, icon, SIZE, color, tip)
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    (star, remove)
                },
            )
            .inner
        },
    )
    .inner
}
