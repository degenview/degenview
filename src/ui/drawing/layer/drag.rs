//! The primary button's drags on the plot: what one picks up, how it follows the pointer and what
//! letting go of it stores.

use super::aim::anchor_for;
use super::draft::ends_measurement;
use super::edit::{self, Part};
use super::marquee::Marquee;
use super::pick::Hit;
use super::select::selection_with;
use super::{DrawingFrame, DrawingLayer, Gesture, Projection};
use crate::model::{Drawing, DrawingCommand, Tool};
use eframe::egui::{self, Pos2};

/// A placed drawing being moved or reshaped. Every drawing it touches commits together, so a
/// move of several is one undo step.
pub(super) struct Edit {
    pub(super) originals: Vec<Drawing>,
    pub(super) currents: Vec<Drawing>,
    pub(super) part: Part,
    pub(super) press: Pos2,
    /// Dragged with Command (Ctrl) held: `originals` are copies, added where they are let go.
    pub(super) copies: bool,
}

impl Edit {
    /// The pointer is at `pointer`: every drawing is its original, moved or reshaped by the whole
    /// way from the press.
    fn follow(
        &mut self,
        pointer: Pos2,
        modifiers: egui::Modifiers,
        frame: &DrawingFrame,
        proj: &Projection,
    ) {
        let target = match self.part {
            Part::Body => proj.anchor(pointer),
            _ => anchor_for(Tool::Cursor, pointer, modifiers, frame, proj),
        };
        let (part, press, shift) = (self.part, self.press, modifiers.shift);
        self.currents = self
            .originals
            .iter()
            .map(|original| {
                let edited = edit::edited(original, part, press, pointer, target, proj, shift);
                // Shift holds a Gann square's ratio of price to time while a corner moves.
                if shift {
                    edit::keep_ratio(original, edited, part, proj)
                } else {
                    edited
                }
            })
            .collect();
    }

    /// Stores what the drag did.
    fn store(self, frame: &mut DrawingFrame) {
        if !self.copies {
            frame.store_move(moved(self.originals, self.currents));
            return;
        }
        frame.select = Some(self.currents.iter().map(Drawing::id).collect());
        for mut copy in self.currents {
            copy.set_locked(false);
            frame.commands.push(DrawingCommand::Add(copy));
        }
    }
}

/// What a move changed, each drawing as it started and as it ends.
pub(super) fn moved(originals: Vec<Drawing>, currents: Vec<Drawing>) -> Vec<(Drawing, Drawing)> {
    originals
        .into_iter()
        .zip(currents)
        .filter(|(from, to)| from != to)
        .collect()
}

impl DrawingLayer {
    pub(super) fn begin_drag(
        &mut self,
        press: Pos2,
        modifiers: egui::Modifiers,
        frame: &mut DrawingFrame,
        proj: &Projection,
    ) {
        // A drag is never followed by a click: the press ends here.
        let pressed = self.pressed.take();
        let modifiers = pressed.as_ref().map_or(modifiers, |press| press.modifiers);
        if ends_measurement(frame) {
            return;
        }
        if let Some(Gesture::Draft(draft)) = &mut self.gesture {
            draft.press_next();
            return;
        }
        if self.measure_drag_started(press, modifiers, frame, proj) {
            return;
        }
        if frame.tool != Tool::Cursor {
            self.press_first_anchor(press, modifiers, frame, proj);
        } else if let Some(hit) = pressed.and_then(|press| press.hit) {
            self.pick_up(hit, press, modifiers, frame);
        } else if modifiers.command {
            // Command (Ctrl) and a drag of empty chart selects with a box; else it pans.
            let before = frame.selected.clone();
            self.gesture = Some(Gesture::Marquee(Marquee::new(press, proj.pane, before)));
        }
    }

    /// Begins moving or reshaping the drawing that was pressed.
    fn pick_up(
        &mut self,
        hit: Hit,
        press: Pos2,
        modifiers: egui::Modifiers,
        frame: &mut DrawingFrame,
    ) {
        // Pressing a drawing outside the selection selects it alone, or with Command adds it;
        // inside, the selection moves together.
        let selection = if frame.is_selected(hit.id) {
            frame.selected.clone()
        } else {
            let selection = selection_with(hit.id, modifiers.command, frame);
            frame.select = Some(selection.clone());
            selection
        };
        let moving = hit.part == Part::Body;
        // Reshaping is of one drawing, which is left as the only one selected.
        if !moving && selection != [hit.id] {
            frame.select = Some(vec![hit.id]);
        }
        if hit.locked {
            return;
        }
        let copies = moving && modifiers.command;
        let mut originals: Vec<Drawing> = frame
            .drawings_after_commands()
            .into_iter()
            .filter(|drawing| {
                if moving {
                    selection.contains(&drawing.id())
                        && !drawing.locked()
                        && !(copies && drawing.is_ruler())
                } else {
                    drawing.id() == hit.id
                }
            })
            .collect();
        if copies {
            originals = originals
                .into_iter()
                .map(|drawing| {
                    let id = frame.copy_id(drawing.id());
                    drawing.with_id(id)
                })
                .collect();
        }
        if !originals.is_empty() {
            self.gesture = Some(Gesture::Edit(Edit {
                currents: originals.clone(),
                originals,
                part: hit.part,
                press,
                copies,
            }));
        }
    }

    pub(super) fn continue_drag(
        &mut self,
        pointer: Pos2,
        modifiers: egui::Modifiers,
        frame: &mut DrawingFrame,
        proj: &Projection,
    ) {
        // Lifted out: what the box touches is read from the layer.
        let mut gesture = self.gesture.take();
        match &mut gesture {
            Some(Gesture::Marquee(marquee)) => self.drag_marquee(marquee, pointer, frame, proj),
            Some(Gesture::Edit(edit)) => edit.follow(pointer, modifiers, frame, proj),
            Some(Gesture::Draft(draft)) if draft.dragging => {
                draft.follow(pointer, modifiers, frame, proj);
                if draft.is_freehand() {
                    draft.sample(proj);
                }
            }
            _ => {}
        }
        self.gesture = gesture;
    }

    pub(super) fn finish_drag(
        &mut self,
        at: Option<Pos2>,
        modifiers: egui::Modifiers,
        frame: &mut DrawingFrame,
        proj: &Projection,
    ) {
        match self.gesture.take() {
            // The selection followed the box; letting go only takes the box away.
            Some(Gesture::Marquee(_)) => {}
            Some(Gesture::Edit(edit)) => edit.store(frame),
            Some(Gesture::Draft(draft)) if draft.dragging => {
                self.drop_anchor(draft, at, modifiers, frame, proj);
            }
            other => self.gesture = other,
        }
    }
}
