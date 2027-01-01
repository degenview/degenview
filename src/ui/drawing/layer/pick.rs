//! What the pointer is on: the hit tests over the drawings, in the order TradingView has them,
//! and the cursor each part shows.

use super::edit::{BoxHandle, Part};
use super::shape::Screen;
use super::{CacheEntry, DrawingFrame, DrawingLayer, Gesture, Projection, draw, shape};
use crate::model::{Anchor, Drawing, Tool};
use crate::ui::drawing::render::{self, HANDLE_REACH, HIT_TOLERANCE, RulerCorner, RulerPart};
use eframe::egui::{self, CursorIcon, Pos2, Rect};
use std::sync::Arc;

/// The reach (px) of a table's row or column border.
const DIVIDER_REACH: f32 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Hit {
    pub(super) id: u64,
    pub(super) part: Part,
    pub(super) locked: bool,
}

pub(super) fn ruler_rect(a: Anchor, b: Anchor, proj: &Projection) -> Rect {
    Rect::from_two_pos(proj.point(a), proj.point(b))
}

/// The hit on the ruler, which paints itself.
pub(super) fn hit_legacy(drawing: &Drawing, pointer: Pos2, proj: &Projection) -> Option<Part> {
    match drawing {
        Drawing::Ruler { a, b, .. } => {
            render::hit_ruler(ruler_rect(*a, *b, proj), pointer).map(|part| match part {
                RulerPart::Corner(corner) => Part::Corner(corner),
                RulerPart::Edge => Part::Body,
            })
        }
        _ => None,
    }
}

/// The pointer over a drawing's part, as TradingView shows it: the hand on a body, the plain
/// arrow on a point, a resize arrow on a box's edges and corners.
fn part_cursor(part: Part) -> CursorIcon {
    match part {
        Part::Body => CursorIcon::PointingHand,
        Part::Anchor(_) | Part::Label => CursorIcon::Default,
        Part::Width | Part::Column(_) => CursorIcon::ResizeHorizontal,
        Part::Row(_) => CursorIcon::ResizeVertical,
        Part::Box(handle) => match handle {
            BoxHandle::TopLeft | BoxHandle::BottomRight => CursorIcon::ResizeNwSe,
            BoxHandle::TopRight | BoxHandle::BottomLeft => CursorIcon::ResizeNeSw,
            BoxHandle::Top | BoxHandle::Bottom => CursorIcon::ResizeVertical,
            BoxHandle::Left | BoxHandle::Right => CursorIcon::ResizeHorizontal,
        },
        Part::Corner(RulerCorner::TopLeft | RulerCorner::BottomRight) => CursorIcon::ResizeNwSe,
        Part::Corner(_) => CursorIcon::ResizeNeSw,
    }
}

/// The resize arrow nearest to `way`, a direction on screen.
fn resize_toward(way: egui::Vec2) -> CursorIcon {
    // Eighths of a half turn: across, down to the right, up and down, down to the left.
    let eighth =
        (way.angle().rem_euclid(std::f32::consts::PI) / std::f32::consts::FRAC_PI_4).round() as u8;
    match eighth {
        1 => CursorIcon::ResizeNwSe,
        2 => CursorIcon::ResizeVertical,
        3 => CursorIcon::ResizeNeSw,
        _ => CursorIcon::ResizeHorizontal,
    }
}

impl DrawingLayer {
    /// The cached screen shape of `drawing` under `proj`, built if it is new or changed.
    pub(super) fn screen(&mut self, drawing: &Drawing, proj: &Projection) -> Option<Arc<Screen>> {
        let key = proj.key();
        let id = (drawing.id(), proj.pane);
        if let Some(entry) = self.cache.get(&id)
            && entry.key == key
            && entry.drawing == *drawing
        {
            return entry.screen.clone();
        }
        let screen = shape::build(drawing, proj).map(Arc::new);
        self.cache.insert(
            id,
            CacheEntry {
                drawing: drawing.clone(),
                key,
                screen: screen.clone(),
            },
        );
        screen
    }

    /// The drawing under `pointer`, found as TradingView finds it: a handle of any drawing wins
    /// over every body, and among equals the selected ones come before the rest, each from the
    /// top down.
    pub(super) fn hit_test(
        &mut self,
        frame: &DrawingFrame,
        pointer: Pos2,
        proj: &Projection,
        handles: bool,
    ) -> Option<Hit> {
        let drawings = &frame.drawings;
        let order: Vec<&Drawing> = [true, false]
            .into_iter()
            .flat_map(|selected| {
                drawings.iter().rev().filter(move |drawing| {
                    frame.shows(drawing)
                        && !frame.is_seen_across(drawing)
                        && frame.is_selected(drawing.id()) == selected
                })
            })
            .collect();
        let hit = |drawing: &Drawing, part| Hit {
            id: drawing.id(),
            part,
            locked: drawing.locked(),
        };
        if handles {
            for drawing in order.iter().filter(|drawing| !drawing.locked()) {
                if let Some(part) = self.handle_of(frame, drawing, pointer, proj) {
                    return Some(hit(drawing, part));
                }
            }
        }
        order.iter().find_map(|drawing| {
            self.body_of(frame, drawing, pointer, proj)
                .map(|part| hit(drawing, part))
        })
    }

    /// The handle of `drawing` under `pointer`, or a border of the one selected table.
    fn handle_of(
        &mut self,
        frame: &DrawingFrame,
        drawing: &Drawing,
        pointer: Pos2,
        proj: &Projection,
    ) -> Option<Part> {
        match drawing {
            Drawing::Brush { .. } | Drawing::Shape { .. } => {
                let screen = self.screen(drawing, proj)?;
                screen.handle_at(pointer, HANDLE_REACH).or_else(|| {
                    (frame.selected == [drawing.id()])
                        .then(|| screen.divider_at(pointer, DIVIDER_REACH))
                        .flatten()
                })
            }
            _ => hit_legacy(drawing, pointer, proj).filter(|part| *part != Part::Body),
        }
    }

    /// Whether `pointer` is on the body of `drawing`. The inside of a rectangle, circle or
    /// ellipse counts only while it is selected, as on TradingView.
    fn body_of(
        &mut self,
        frame: &DrawingFrame,
        drawing: &Drawing,
        pointer: Pos2,
        proj: &Projection,
    ) -> Option<Part> {
        match drawing {
            Drawing::Brush { .. } | Drawing::Shape { .. } => {
                let screen = self.screen(drawing, proj)?;
                let width = drawing.style().copied().unwrap_or_default().stroke.width;
                let interior = frame.is_selected(drawing.id())
                    && matches!(
                        drawing.tool(),
                        Some(Tool::Rectangle | Tool::Circle | Tool::Ellipse)
                    );
                let open = self.open_notes.contains(&drawing.id());
                screen
                    .hits_body(pointer, HIT_TOLERANCE + width / 2.0, interior, open)
                    .then_some(Part::Body)
                    .or_else(|| self.words_at(drawing.id(), pointer).then_some(Part::Body))
            }
            _ => hit_legacy(drawing, pointer, proj),
        }
    }

    /// Where the text of the drawing `id` was last painted.
    pub(super) fn text_box(&self, id: u64) -> Option<draw::TextBox> {
        self.painted.get(&id)?.text
    }

    /// Whether `pointer` is on a label or the text painted for the drawing `id`.
    fn words_at(&self, id: u64, pointer: Pos2) -> bool {
        self.painted
            .get(&id)
            .is_some_and(|words| words.contains(pointer))
    }

    /// The pointer over `part` of `drawing`: a handle that goes one way only shows that way.
    fn handle_cursor(&self, drawing: Option<&Drawing>, part: Part) -> CursorIcon {
        match (drawing.and_then(Drawing::tool), part) {
            (Some(Tool::ParallelChannel), Part::Anchor(2))
            | (Some(Tool::LongPosition | Tool::ShortPosition), Part::Anchor(1 | 2)) => {
                CursorIcon::ResizeVertical
            }
            // A rotated rectangle's width is dragged square to its axis, whatever its tilt.
            (Some(Tool::RotatedRectangle), Part::Anchor(2)) => drawing
                .and_then(|drawing| self.cache.get(&(drawing.id(), self.engaged.flatten())))
                .and_then(|entry| entry.screen.as_ref())
                .and_then(|screen| match screen.handles.as_slice() {
                    [a, b, ..] => Some(resize_toward((b.pos - a.pos).rot90())),
                    _ => None,
                })
                .unwrap_or(CursorIcon::Default),
            _ => part_cursor(part),
        }
    }

    /// `pointer` is where the pointer is over the plot itself: `None` while something floating
    /// over the chart (a menu) covers it, so the chart does not claim the cursor over it.
    pub(super) fn set_cursor(
        &self,
        ui: &egui::Ui,
        pointer: Option<Pos2>,
        frame: &DrawingFrame,
        plot: Rect,
    ) {
        let over_plot = pointer.is_some_and(|point| plot.contains(point));
        let icon = match &self.gesture {
            Some(Gesture::Edit(edit)) if edit.part == Part::Body => Some(CursorIcon::Grabbing),
            Some(Gesture::Edit(edit)) => Some(self.handle_cursor(edit.currents.first(), edit.part)),
            Some(Gesture::Draft(_)) => Some(CursorIcon::Crosshair),
            Some(Gesture::Marquee(_)) => Some(CursorIcon::Default),
            Some(Gesture::Nudge(_)) => None,
            None if !over_plot => None,
            None if self.is_measuring() => Some(CursorIcon::Crosshair),
            None if frame.erases() && self.erase_blocked => Some(CursorIcon::NotAllowed),
            None if frame.erases() => Some(CursorIcon::Crosshair),
            None if frame.tool != Tool::Cursor => Some(CursorIcon::Crosshair),
            None if pointer.is_some_and(|point| self.text_at(frame, point).is_some()) => {
                Some(CursorIcon::Text)
            }
            // A locked drawing can only be picked, wherever on it the pointer is.
            None => self.hover.map(|hit| {
                let drawing = frame.drawings.iter().find(|drawing| drawing.id() == hit.id);
                self.handle_cursor(drawing, if hit.locked { Part::Body } else { hit.part })
            }),
        };
        if let Some(icon) = icon {
            ui.ctx().set_cursor_icon(icon);
        }
    }
}
