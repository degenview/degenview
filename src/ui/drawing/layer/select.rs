//! Pressing and clicking with the cursor in hand: what gets selected, opened and removed.

use super::pick::Hit;
use super::{DrawingFrame, DrawingLayer, Gesture, Projection};
use crate::model::{Caps, Drawing, Tool};
use eframe::egui::{self, Pos2};

/// How things stood when the button went down. A click or a drag is read from this and not from
/// the frame that tells them apart: by then the pointer has wandered, a key may be up again, and
/// the press has already changed the selection.
pub(super) struct Press {
    pub(super) point: Pos2,
    pub(super) modifiers: egui::Modifiers,
    pub(super) selected: Vec<u64>,
    /// What the cursor pressed on.
    pub(super) hit: Option<Hit>,
}

/// The selection a press on the unselected drawing `id` makes: it alone, or with Command (Ctrl)
/// it too.
pub(super) fn selection_with(id: u64, add: bool, frame: &DrawingFrame) -> Vec<u64> {
    let mut selection = if add {
        frame.selected.clone()
    } else {
        Vec::new()
    };
    selection.push(id);
    selection
}

/// Whether the drawing has a note that a click opens (a pin).
fn is_collapsible(drawing: &Drawing) -> bool {
    drawing
        .tool()
        .is_some_and(|tool| tool.caps().has(Caps::COLLAPSIBLE))
}

impl DrawingLayer {
    /// The button went down on the plot with the cursor in hand: selection answers the press,
    /// not the release, so a drag of empty chart lets go of what was selected.
    pub(super) fn press(
        &mut self,
        point: Pos2,
        modifiers: egui::Modifiers,
        frame: &mut DrawingFrame,
        proj: &Projection,
    ) {
        let hit = (frame.tool == Tool::Cursor)
            .then(|| self.hit_test(frame, point, proj, true))
            .flatten();
        self.pressed = Some(Press {
            point,
            modifiers,
            selected: frame.selected.clone(),
            hit,
        });
        if frame.tool != Tool::Cursor
            || self.gesture.is_some()
            || (self.measure.is_some() && !modifiers.shift)
            // The text place and the cells of the one selected drawing are part of it,
            // wherever they reach.
            || self.text_at(frame, point).is_some()
            || self.table_cell_at(frame, point, proj).is_some()
        {
            return;
        }
        let measures = self.shift_measures(point, modifiers, frame, proj);
        match hit.filter(|_| !measures) {
            Some(hit) if !frame.is_selected(hit.id) => {
                frame.select = Some(selection_with(hit.id, modifiers.command, frame));
            }
            // Even with none of this chart's selected: another chart's may be.
            None if !modifiers.command => {
                frame.select = Some(Vec::new());
            }
            _ => {}
        }
    }

    /// A click with the cursor in hand, read from the press it began with.
    pub(super) fn click_cursor(
        &mut self,
        double: bool,
        frame: &mut DrawingFrame,
        proj: &Projection,
    ) {
        let Some(press) = self.pressed.take() else {
            return;
        };
        let adds = press.modifiers.command;
        if !adds
            && (self.click_cell(&press, double, frame, proj)
                || self.click_text(&press, frame, proj))
        {
            return;
        }
        if !adds {
            self.toggle_notes(press.hit, press.point, frame, proj);
        }
        // Command (Ctrl) adds and takes away; a plain click, with Shift or not, selects the one
        // drawing.
        match press.hit {
            Some(hit) if adds => {
                let mut selection = press.selected;
                if let Some(index) = selection.iter().position(|id| *id == hit.id) {
                    selection.remove(index);
                } else {
                    selection.push(hit.id);
                }
                frame.select = Some(selection);
            }
            Some(hit) => frame.select = Some(vec![hit.id]),
            // Command on empty chart keeps the selection, whichever chart it is on.
            None if adds => {}
            None => frame.select = Some(Vec::new()),
        }
        if double
            && let Some(hit) = press.hit
            && !hit.locked
        {
            self.open(hit.id, frame, proj);
        }
    }

    /// A click on a cell of the table that was already the one selected selects it; a second
    /// edits it. Returns whether the click was one.
    fn click_cell(
        &mut self,
        press: &Press,
        double: bool,
        frame: &mut DrawingFrame,
        proj: &Projection,
    ) -> bool {
        let Some((id, row, column)) = self
            .table_cell_at(frame, press.point, proj)
            .filter(|(id, ..)| press.selected == [*id])
        else {
            return false;
        };
        self.table_cell = Some((id, row, column));
        if double {
            self.begin_cell_edit(id, row, column, None, frame, proj);
        }
        true
    }

    /// A click on the text place of the drawing that was already the one selected edits its text,
    /// ahead of whatever line the text sits on. Returns whether the editor opened.
    fn click_text(&mut self, press: &Press, frame: &mut DrawingFrame, proj: &Projection) -> bool {
        self.text_at(frame, press.point)
            .is_some_and(|id| press.selected == [id] && self.begin_text_edit(id, frame, proj))
    }

    /// A double click on a drawing: a pin's note is written where it opens; the rest open their
    /// properties.
    fn open(&mut self, id: u64, frame: &mut DrawingFrame, proj: &Projection) {
        let in_place = frame.drawings.iter().any(|drawing| {
            drawing.id() == id && drawing.edits_text_in_place() && is_collapsible(drawing)
        });
        if !(in_place && self.begin_text_edit(id, frame, proj)) {
            frame.open_properties = Some(id);
        }
    }

    /// A click on a pin opens its note, or shuts it when it is open; a click anywhere else shuts
    /// every note, except on the open note itself.
    fn toggle_notes(
        &mut self,
        hit: Option<Hit>,
        point: Pos2,
        frame: &DrawingFrame,
        proj: &Projection,
    ) {
        let pin = hit.and_then(|hit| {
            frame
                .drawings
                .iter()
                .find(|drawing| drawing.id() == hit.id)
                .filter(|drawing| is_collapsible(drawing))
        });
        let Some(pin) = pin else {
            self.open_notes.clear();
            return;
        };
        let id = pin.id();
        let was_open = self.open_notes.contains(&id);
        let on_note = was_open
            && self
                .screen(pin, proj)
                .and_then(|screen| screen.popup().map(|popup| popup.rect))
                .is_some_and(|rect| rect.contains(point));
        self.open_notes.clear();
        if was_open == on_note {
            // Opened, or the note itself was clicked and stays as it is.
            self.open_notes.insert(id);
        }
    }

    /// Removes the drawing under the pointer, or the whole selection when it is part of it, as
    /// TradingView does, whatever tool is held. A locked drawing is not a target. Not while a
    /// drag or an Eraser sweep holds the drawings.
    pub(super) fn middle_click(
        &mut self,
        point: Pos2,
        frame: &mut DrawingFrame,
        proj: &Projection,
    ) {
        if self.sweep.is_some() || matches!(self.gesture, Some(Gesture::Edit(_))) {
            frame.middle_claimed = true;
            return;
        }
        let hit = self.hit_test(frame, point, proj, true);
        frame.middle_claimed = hit.is_some();
        let Some(hit) = hit.filter(|hit| !hit.locked) else {
            return;
        };
        let ids = if frame.is_selected(hit.id) {
            frame.selected.clone()
        } else {
            vec![hit.id]
        };
        frame.remove(&ids);
    }
}
