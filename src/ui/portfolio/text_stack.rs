//! A few lines of text one under the other, centred as a block on a height: a ticker over its
//! name, an amount over its percentage, the figures inside a donut.

use crate::ui::kit::{self, REGULAR, SEMIBOLD};
use crate::ui::theme;
use eframe::egui::{Align, Color32, Galley, Painter, Pos2, Ui};
use std::sync::Arc;

pub(super) struct TextStack {
    lines: Vec<Arc<Galley>>,
    gap: f32,
}

impl TextStack {
    /// `lines` from the top, `gap` points apart.
    pub fn new(gap: f32, lines: impl IntoIterator<Item = Arc<Galley>>) -> Self {
        Self {
            lines: lines.into_iter().collect(),
            gap,
        }
    }

    pub fn height(&self) -> f32 {
        let gaps = self.gap * self.lines.len().saturating_sub(1) as f32;
        self.lines.iter().map(|line| line.size().y).sum::<f32>() + gaps
    }

    /// The width of the widest line.
    pub fn width(&self) -> f32 {
        self.lines
            .iter()
            .map(|line| line.size().x)
            .fold(0.0, f32::max)
    }

    /// Paints the block centred on `at.y`. Each line starts at `at.x`, is centred on it or ends
    /// there, as `align` says.
    pub fn paint(&self, painter: &Painter, at: Pos2, align: Align) {
        let mut top = at.y - self.height() / 2.0;
        for line in &self.lines {
            let size = line.size();
            let left = match align {
                Align::Min => at.x,
                Align::Center => at.x - size.x / 2.0,
                Align::Max => at.x - size.x,
            };
            painter.galley(Pos2::new(left, top), line.clone(), Color32::PLACEHOLDER);
            top += size.y + self.gap;
        }
    }
}

/// An asset's `ticker` in `size` over its `name`, starting at `at.x` and centred on `at.y`, each cut
/// to `width`.
pub(super) fn paint_asset_names(
    ui: &Ui,
    at: Pos2,
    width: f32,
    size: f32,
    ticker: &str,
    name: &str,
) {
    let ticker = kit::galley(ui, ticker, size, SEMIBOLD, theme::text_primary(), width);
    let name = kit::galley(
        ui,
        name,
        kit::size::CAPTION,
        REGULAR,
        theme::text_secondary(),
        width,
    );
    TextStack::new(1.0, [ticker, name]).paint(ui.painter(), at, Align::Min);
}
