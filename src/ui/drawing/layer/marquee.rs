//! Ctrl/⌘-drag on empty chart: a box that selects the drawings it touches, as TradingView's does
//! (measured on its charting library demo, 2026-12-31).

use super::pick::{hit_legacy, ruler_rect};
use super::{DrawingFrame, DrawingLayer, Projection};
use crate::model::Drawing;
use crate::ui::drawing::geometry as geo;
use crate::ui::drawing::render;
use crate::ui::theme;
use eframe::egui::{Painter, Pos2, Rect, Stroke, StrokeKind};

/// The selection box while its button is held.
pub(super) struct Marquee {
    from: Pos2,
    to: Pos2,
    /// The pane it is drawn on: it takes the drawings of that pane only.
    pane: Option<u64>,
    /// What was selected at the press: the box adds to it, and Escape goes back to it.
    pub(super) before: Vec<u64>,
}

impl Marquee {
    pub(super) fn new(from: Pos2, pane: Option<u64>, before: Vec<u64>) -> Self {
        Self {
            from,
            to: from,
            pane,
            before,
        }
    }

    fn area(&self) -> Rect {
        Rect::from_two_pos(self.from, self.to)
    }

    pub(super) fn paint(&self, painter: &Painter, proj: &Projection, frame: &DrawingFrame) {
        if self.pane != proj.pane {
            return;
        }
        let area = self.area();
        let color = render::mark_color(frame.backdrop.at(area.center().y));
        painter.rect(
            area,
            0.0,
            theme::with_alpha(color, 0.12),
            Stroke::new(1.0, color),
            StrokeKind::Inside,
        );
    }
}

impl DrawingLayer {
    /// The box's far corner moved to `to`: the selection is what it was, plus what the box
    /// touches now.
    pub(super) fn drag_marquee(
        &mut self,
        marquee: &mut Marquee,
        to: Pos2,
        frame: &mut DrawingFrame,
        proj: &Projection,
    ) {
        marquee.to = to;
        let area = marquee.area();
        let mut selection = marquee.before.clone();
        for drawing in frame.drawings_after_commands() {
            if frame.shows(&drawing)
                && !frame.is_seen_across(&drawing)
                && !selection.contains(&drawing.id())
                && self.touches(&drawing, area, proj)
            {
                selection.push(drawing.id());
            }
        }
        if selection != frame.selected {
            frame.select = Some(selection);
        }
    }

    /// Whether `area` touches what a click would pick `drawing` by.
    fn touches(&mut self, drawing: &Drawing, area: Rect, proj: &Projection) -> bool {
        match drawing {
            Drawing::Brush { .. } | Drawing::Shape { .. } => {
                let Some(screen) = self.screen(drawing, proj) else {
                    return false;
                };
                let id = drawing.id();
                screen.touches(area, self.open_notes.contains(&id))
                    || self
                        .plates
                        .get(&id)
                        .is_some_and(|plates| plates.iter().any(|plate| plate.intersects(area)))
                    || self
                        .text_boxes
                        .get(&id)
                        .is_some_and(|text| text.meets(area))
            }
            // A ruler is its outline: a box wholly inside it misses it.
            Drawing::Ruler { a, b, .. } => {
                let ruler = ruler_rect(*a, *b, proj);
                let corners = [
                    ruler.left_top(),
                    ruler.right_top(),
                    ruler.right_bottom(),
                    ruler.left_bottom(),
                ];
                geo::polyline_meets_rect(&corners, true, area)
                    || hit_legacy(drawing, area.center(), proj).is_some()
            }
            Drawing::Unreadable(_) => false,
        }
    }
}
