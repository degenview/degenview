//! A few lines of text one under the other, centred as a block on a height: a ticker over its
//! name, an amount over its percentage, the figures inside a donut.

use eframe::egui::{Align, Color32, Galley, Painter, Pos2};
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
