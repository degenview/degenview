//! What the keyboard does to a gesture and to the selection.

use super::{DrawingFrame, DrawingLayer, Gesture, Projection, is_open};
use crate::model::Placement;
use eframe::egui::{self, Response};

impl DrawingLayer {
    pub(super) fn handle_keys(
        &mut self,
        ui: &egui::Ui,
        response: &Response,
        frame: &mut DrawingFrame,
        proj: &Projection,
    ) {
        // A press already spent (on a measurement, a script's point) is not spent twice.
        let escape = !frame.escape_consumed && crate::ui::kit::focus::escape_uncovered(ui.ctx());
        let (enter, delete, backspace) = ui.input(|input| {
            (
                input.key_pressed(egui::Key::Enter),
                input.key_pressed(egui::Key::Delete),
                input.key_pressed(egui::Key::Backspace),
            )
        });
        let typing = ui.ctx().egui_wants_keyboard_input() || frame.keys_blocked;
        if escape
            && self.gesture.is_none()
            && !self.is_editing_text()
            && (!self.open_notes.is_empty() || self.table_cell.is_some())
        {
            // Escape lets go of what was opened or selected inside a drawing first.
            self.open_notes.clear();
            self.table_cell = None;
            frame.escape_consumed = true;
            return;
        }
        if escape {
            match self.gesture.take() {
                Some(Gesture::Draft(draft)) => {
                    // A path or polyline with something to show is finished; anything else is
                    // abandoned. Either way the key is spent.
                    if is_open(draft.tool) && draft.placed.len() >= 2 {
                        self.commit_draft(draft, false, frame, proj);
                    }
                    frame.escape_consumed = true;
                    self.cancelled_drag = response.dragged();
                }
                Some(Gesture::Marquee(marquee)) => {
                    frame.select = Some(marquee.before);
                    frame.escape_consumed = true;
                    self.cancelled_drag = response.dragged();
                }
                Some(Gesture::Edit(_)) => {
                    frame.escape_consumed = true;
                    self.cancelled_drag = response.dragged();
                }
                Some(Gesture::Nudge(_)) => frame.escape_consumed = true,
                None => {}
            }
        }
        if enter
            && !typing
            && let Some(Gesture::Draft(draft)) = &self.gesture
            && is_open(draft.tool)
            && let Some(Gesture::Draft(draft)) = self.gesture.take()
        {
            self.finish_open(draft, false, frame, proj);
            return;
        }
        if backspace
            && !typing
            && let Some(Gesture::Draft(draft)) = &mut self.gesture
            && (is_open(draft.tool)
                || (matches!(draft.tool.spec().placement, Placement::Points(_)) && !draft.dragging))
        {
            draft.placed.pop();
            if draft.placed.is_empty() {
                self.gesture = None;
            }
            return;
        }
        if self.gesture.is_none()
            && !typing
            && !frame.selected.is_empty()
            && ui.input_mut(|input| crate::ui::shortcut::DUPLICATE_DRAWING.consume(input))
        {
            self.duplicate_selection(frame, proj);
            return;
        }
        if self.gesture.is_none() && !typing {
            if (delete || backspace) && !frame.selected.is_empty() {
                let ids = frame.selected.clone();
                frame.remove(&ids);
            } else if enter
                && let [id] = frame.selected[..]
                && frame.drawings.iter().any(|d| d.id() == id && !d.locked())
            {
                frame.open_properties = Some(id);
            }
        }
    }
}
