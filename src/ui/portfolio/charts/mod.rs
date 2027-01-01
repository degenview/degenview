//! The charts of the portfolio pages and cards, drawn by hand like the candle charts. The geometry
//! and data preparation are pure functions with tests; the `show_*` functions only paint them.

pub mod allocation;
pub mod history;

use crate::ui::icons::{self, Icon};
use crate::ui::kit;
use crate::ui::theme;
use eframe::egui::{self, Color32, Pos2, Rect, Vec2};

/// A centred glyph, title and one-line explanation: the empty state of a chart.
pub(crate) fn empty_message(ui: &egui::Ui, area: Rect, icon: Icon, title: &str, detail: &str) {
    let heading = kit::galley(
        ui,
        title,
        kit::size::HEADLINE,
        kit::SEMIBOLD,
        theme::text_primary(),
        area.width(),
    );
    let body = kit::galley(
        ui,
        detail,
        kit::size::SUBHEADLINE,
        kit::REGULAR,
        theme::text_secondary(),
        area.width() - 32.0,
    );
    let total = 30.0 + 10.0 + heading.size().y + 4.0 + body.size().y;
    let top = area.center().y - total / 2.0;
    icons::paint(
        ui.painter(),
        Rect::from_center_size(Pos2::new(area.center().x, top + 15.0), Vec2::splat(30.0)),
        icon,
        theme::text_tertiary(),
    );
    let mut y = top + 40.0;
    for galley in [heading, body] {
        ui.painter().galley(
            Pos2::new(area.center().x - galley.size().x / 2.0, y),
            galley.clone(),
            Color32::PLACEHOLDER,
        );
        y += galley.size().y + 4.0;
    }
}

/// Points along an arc, for a thick stroke. Angles in radians.
pub(crate) fn arc(centre: Pos2, radius: f32, start: f32, end: f32) -> Vec<Pos2> {
    let steps = (((end - start).abs() * radius / 3.0).ceil() as usize).max(2);
    (0..=steps)
        .map(|step| {
            let angle = start + (end - start) * step as f32 / steps as f32;
            centre + Vec2::new(angle.cos(), angle.sin()) * radius
        })
        .collect()
}
