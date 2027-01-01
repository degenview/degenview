//! The text as it is laid out on screen: the one place that turns characters and lines into places
//! in the window, and back.

use eframe::egui::{Galley, Pos2, Rangef, Rect, pos2, text::CCursor};
use std::ops::Range;
use std::sync::Arc;

pub(super) struct Page {
    pub(super) galley: Arc<Galley>,
    /// Where the galley's corner is in the window.
    pub(super) origin: Pos2,
    /// The width of a space in the editor's font.
    pub(super) char_width: f32,
}

impl Page {
    /// The character nearest to `pos`.
    pub(super) fn index_at(&self, pos: Pos2) -> usize {
        self.galley
            .cursor_from_pos(pos.to_vec2() - self.origin.to_vec2())
            .index
            .0
    }

    /// Where a caret at `cursor` stands.
    pub(super) fn caret_rect(&self, cursor: CCursor) -> Rect {
        self.galley
            .pos_from_cursor(cursor)
            .translate(self.origin.to_vec2())
    }

    /// The box around the characters in `span`, if they are on one line.
    pub(super) fn span_rect(&self, span: &Range<usize>) -> Option<Rect> {
        let a = self.galley.pos_from_cursor(CCursor::new(span.start));
        let b = self.galley.pos_from_cursor(CCursor::new(span.end));
        ((a.min.y - b.min.y).abs() < 1.0).then(|| {
            Rect::from_min_max(a.min, pos2(b.min.x, a.max.y)).translate(self.origin.to_vec2())
        })
    }

    /// The top and bottom of the zero-based `line`.
    pub(super) fn line(&self, line: usize) -> Option<Rangef> {
        let row = self.galley.rows.get(line)?;
        let top = self.origin.y + row.pos.y;
        Some(Rangef::new(top, top + row.row.size.y))
    }

    pub(super) fn last_line(&self) -> usize {
        self.galley.rows.len().saturating_sub(1)
    }

    /// The line `cursor` is on.
    pub(super) fn line_of(&self, cursor: CCursor) -> usize {
        self.galley.layout_from_cursor(cursor).row
    }

    /// Each line's top and height.
    pub(super) fn rows(&self) -> Vec<(f32, f32)> {
        self.galley
            .rows
            .iter()
            .map(|placed| (self.origin.y + placed.pos.y, placed.row.size.y))
            .collect()
    }
}
