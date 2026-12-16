//! A row of short promises, each a small icon and a few words, centred under a page's picture.

use crate::ui::icons::{self, Icon};
use crate::ui::kit::{REGULAR, galley, size};
use crate::ui::theme;
use eframe::egui::{self, Pos2, Rect, Sense, Ui, Vec2, pos2, vec2};
use std::sync::Arc;

const ICON: f32 = 14.0;
const GAP: f32 = 20.0;
const ROW: f32 = 18.0;

/// What something will not do, or what it promises: in a row, or one under the other where the
/// words need it.
pub fn promises(ui: &mut Ui, items: &[(Icon, &str)]) {
    let color = theme::text_secondary();
    let available = ui.available_width();
    let texts: Vec<_> = items
        .iter()
        .map(|(_, text)| galley(ui, text, size::CAPTION, REGULAR, color, available))
        .collect();
    let widths: Vec<f32> = texts
        .iter()
        .map(|text| ICON + 6.0 + text.size().x)
        .collect();
    let across = widths.iter().sum::<f32>() + GAP * widths.len().saturating_sub(1) as f32;
    let widest = widths.iter().copied().fold(0.0, f32::max);
    let one_row = across <= available;
    let rows = if one_row { 1 } else { items.len() };
    let (area, _) = ui.allocate_exact_size(vec2(available, rows as f32 * ROW), Sense::hover());
    // Under one another they share a left edge, so the icons stand in a column.
    let wide = if one_row { across } else { widest };
    let mut at = pos2(area.center().x - wide / 2.0, area.top() + ROW / 2.0);
    for (index, (text, width)) in texts.into_iter().zip(widths).enumerate() {
        paint_promise(ui, at, items[index].0, text);
        if one_row {
            at.x += width + GAP;
        } else {
            at.y += ROW;
        }
    }
}

fn paint_promise(ui: &Ui, left: Pos2, icon: Icon, text: Arc<egui::Galley>) {
    let color = theme::text_secondary();
    icons::paint(
        ui.painter(),
        Rect::from_center_size(left + vec2(ICON / 2.0, 0.0), Vec2::splat(ICON)),
        icon,
        color,
    );
    let height = text.size().y;
    ui.painter()
        .galley(left + vec2(ICON + 6.0, -height / 2.0), text, color);
}
