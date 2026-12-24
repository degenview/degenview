//! Columns of one series against its periods, above and below a zero line, each labelled under.

use crate::ui::kit::{self, size};
use crate::ui::theme;
use eframe::egui::{self, Align2, Color32, Rect, Stroke, Ui, pos2, vec2};

const LABEL_HEIGHT: f32 = 16.0;
const VALUE_HEIGHT: f32 = 14.0;
/// The share of a column's slot its bar takes.
const BAR: f32 = 0.56;
const MAX_BAR: f32 = 38.0;

pub struct Column {
    pub label: String,
    /// `None` leaves the slot empty: nothing was reported.
    pub value: Option<f64>,
    /// What the bar says, written over it when there is room and shown on hover.
    pub text: String,
}

/// Where zero lies, from the top of a plot `height` tall showing `values`.
pub fn zero_line(values: impl Iterator<Item = f64>, height: f32) -> (f32, f64) {
    let (low, high) = values.fold((0.0_f64, 0.0_f64), |(low, high), value| {
        (low.min(value), high.max(value))
    });
    let span = high - low;
    if span <= 0.0 {
        return (height, 0.0);
    }
    let scale = f64::from(height) / span;
    ((high * scale) as f32, scale)
}

/// Draws the chart `height` tall across the width on offer. `colour` is of the positive bars;
/// negative ones are drawn as losses.
pub fn show(ui: &mut Ui, columns: &[Column], height: f32, colour: Color32) {
    let (area, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), egui::Sense::hover());
    if columns.is_empty() {
        return;
    }
    let plot = Rect::from_min_max(
        area.min + vec2(0.0, VALUE_HEIGHT),
        area.max - vec2(0.0, LABEL_HEIGHT + VALUE_HEIGHT),
    );
    let (zero, scale) = zero_line(columns.iter().filter_map(|c| c.value), plot.height());
    let zero = plot.top() + zero;
    ui.painter()
        .hline(plot.x_range(), zero, Stroke::new(1.0, theme::separator()));
    let slot = plot.width() / columns.len() as f32;
    let width = (slot * BAR).min(MAX_BAR);
    for (index, column) in columns.iter().enumerate() {
        let centre = plot.left() + slot * (index as f32 + 0.5);
        let cell = Rect::from_x_y_ranges(centre - slot / 2.0..=centre + slot / 2.0, area.y_range());
        ui.painter().text(
            pos2(centre, area.bottom()),
            Align2::CENTER_BOTTOM,
            &column.label,
            egui::FontId::proportional(size::CAPTION),
            theme::text_tertiary(),
        );
        let Some(value) = column.value else {
            continue;
        };
        let end = zero - (value * scale) as f32;
        let bar = Rect::from_x_y_ranges(
            centre - width / 2.0..=centre + width / 2.0,
            zero.min(end)..=zero.max(end).max(zero.min(end) + 1.0),
        );
        let hovered = ui.rect_contains_pointer(cell);
        let fill = if value < 0.0 { theme::down() } else { colour };
        ui.painter().rect_filled(
            bar,
            2.0,
            fill.gamma_multiply(if hovered { 1.0 } else { 0.82 }),
        );
        let text = kit::galley(
            ui,
            &column.text,
            size::CAPTION,
            kit::REGULAR,
            theme::text_secondary(),
            f32::INFINITY,
        );
        if hovered || text.size().x <= slot - 2.0 {
            let y = if value < 0.0 {
                bar.bottom()
            } else {
                bar.top() - text.size().y
            };
            ui.painter()
                .galley(pos2(centre - text.size().x / 2.0, y), text, fill);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_zero_line_leaves_room_for_both_signs() {
        assert_eq!(zero_line([10.0, 5.0].into_iter(), 100.0).0, 100.0);
        assert_eq!(zero_line([-10.0].into_iter(), 100.0).0, 0.0);
        assert_eq!(zero_line([30.0, -10.0].into_iter(), 100.0).0, 75.0);
        assert_eq!(zero_line(std::iter::empty(), 100.0), (100.0, 0.0));
    }
}
