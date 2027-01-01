//! The charts of the portfolio pages and cards, drawn by hand like the candle charts. The geometry
//! and data preparation are pure functions with tests; the `show_*` functions only paint them.

pub mod allocation;
pub mod history;

use crate::ui::icons::{self, Icon};
use crate::ui::kit;
use crate::ui::theme;
use eframe::egui::{self, Color32, Pos2, Rect, Shape, Vec2};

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

/// `values` as a line across `rect`, which reaches from `low` at its bottom to `high` at its top.
/// A single value sits in the middle.
pub(super) fn line_in(
    rect: Rect,
    values: impl ExactSizeIterator<Item = f64>,
    (low, high): (f64, f64),
) -> Vec<Pos2> {
    let count = values.len();
    let spread = (high - low).max(f64::EPSILON);
    values
        .enumerate()
        .map(|(index, value)| {
            let x = if count == 1 {
                rect.center().x
            } else {
                rect.left() + rect.width() * index as f32 / (count - 1) as f32
            };
            let normalized = ((value - low) / spread) as f32;
            Pos2::new(x, rect.bottom() - rect.height() * normalized)
        })
        .collect()
}

/// The area between `line` and `bottom`, fading from `at_line` to `at_bottom`.
pub(super) fn fill_under(
    painter: &egui::Painter,
    line: &[Pos2],
    bottom: f32,
    at_line: Color32,
    at_bottom: Color32,
) {
    if line.len() < 2 {
        return;
    }
    let mut mesh = egui::Mesh::default();
    for point in line {
        mesh.colored_vertex(*point, at_line);
        mesh.colored_vertex(Pos2::new(point.x, bottom), at_bottom);
    }
    for step in 0..(line.len() - 1) {
        let base = (step * 2) as u32;
        mesh.add_triangle(base, base + 1, base + 2);
        mesh.add_triangle(base + 1, base + 3, base + 2);
    }
    painter.add(Shape::mesh(mesh));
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
