//! Moving the selection with the arrow keys.
//!
//! A held key is one move, as a drag is: the drawings follow it live, and letting go stores
//! them once, as one undo step.

use super::*;

/// How far one press of Up or Down moves a drawing, in px.
const NUDGE_STEP: f32 = 10.0;

const ARROWS: [egui::Key; 4] = [
    egui::Key::ArrowLeft,
    egui::Key::ArrowRight,
    egui::Key::ArrowUp,
    egui::Key::ArrowDown,
];

/// The selection on its way, while an arrow key is down.
pub(super) struct Nudge {
    originals: Vec<Drawing>,
    pub(super) currents: Vec<Drawing>,
    /// Candles to the right and steps down so far. Counted, so that going there and back ends
    /// exactly where it began.
    bars: f32,
    rows: f32,
}

fn pointer_busy(input: &egui::InputState) -> bool {
    input.pointer.any_down() || input.pointer.any_pressed()
}

impl DrawingLayer {
    /// Stores the move as soon as something other than holding arrows happens. Escape is not
    /// that: it puts the drawings back.
    pub(super) fn settle_nudge(&mut self, ui: &egui::Ui, frame: &mut DrawingFrame) {
        if !matches!(self.gesture, Some(Gesture::Nudge(_))) {
            return;
        }
        let interrupted = ui.input(|input| {
            !input.focused
                || !ARROWS.iter().any(|key| input.key_down(*key))
                || !input.modifiers.is_none()
                || pointer_busy(input)
                || input.events.iter().any(|event| {
                    matches!(event, egui::Event::Key { key, pressed: true, .. }
                        if !ARROWS.contains(key) && *key != egui::Key::Escape)
                })
        });
        if interrupted || frame.keys_blocked || frame.tool != Tool::Cursor {
            self.commit_nudge(frame);
        }
    }

    /// Moves the selection by the arrows pressed this frame: a candle across, a step up or
    /// down. Only plain arrows, and only a fresh press starts a move, so a key still held after
    /// the move ended (Escape, a click) does not start another.
    pub(super) fn handle_nudge_keys(
        &mut self,
        ui: &egui::Ui,
        frame: &mut DrawingFrame,
        proj: &Projection,
    ) {
        let started = matches!(self.gesture, Some(Gesture::Nudge(_)));
        if (self.gesture.is_some() && !started)
            || frame.selected.is_empty()
            || frame.keys_blocked
            || self.menu.is_some()
            || self.is_editing_text()
            || ui.ctx().egui_wants_keyboard_input()
            || egui::Popup::is_any_open(ui.ctx())
            // A button held is the pointer's gesture, whatever it is on.
            || ui.input(pointer_busy)
        {
            return;
        }
        let (mut bars, mut rows, mut fresh) = (0.0, 0.0, false);
        ui.input_mut(|input| {
            input.events.retain(|event| {
                let egui::Event::Key {
                    key,
                    pressed: true,
                    repeat,
                    modifiers,
                    ..
                } = event
                else {
                    return true;
                };
                if !modifiers.is_none() || !ARROWS.contains(key) {
                    return true;
                }
                match key {
                    egui::Key::ArrowLeft => bars -= 1.0,
                    egui::Key::ArrowRight => bars += 1.0,
                    egui::Key::ArrowUp => rows -= 1.0,
                    _ => rows += 1.0,
                }
                fresh |= !repeat;
                false
            });
        });

        if !started {
            if !fresh {
                return;
            }
            let originals: Vec<Drawing> = frame
                .drawings
                .iter()
                .filter(|drawing| {
                    frame.is_selected(drawing.id()) && !drawing.locked() && frame.shows(drawing)
                })
                .cloned()
                .collect();
            if originals.is_empty() {
                return;
            }
            self.gesture = Some(Gesture::Nudge(Nudge {
                currents: originals.clone(),
                originals,
                bars: 0.0,
                rows: 0.0,
            }));
        }
        if let Some(Gesture::Nudge(nudge)) = &mut self.gesture {
            nudge.bars += bars;
            nudge.rows += rows;
            let delta = egui::vec2(nudge.bars * proj.slot_width, nudge.rows * NUDGE_STEP);
            nudge.currents.clone_from(&nudge.originals);
            for drawing in &mut nudge.currents {
                edit::translate(drawing, delta, proj);
            }
        }
        // A tap over within one frame holds nothing down any more.
        if !ui.input(|input| ARROWS.iter().any(|key| input.key_down(*key))) {
            self.commit_nudge(frame);
        }
    }

    fn commit_nudge(&mut self, frame: &mut DrawingFrame) {
        if let Some(Gesture::Nudge(nudge)) =
            self.gesture.take_if(|g| matches!(g, Gesture::Nudge(_)))
        {
            for (original, current) in nudge.originals.into_iter().zip(nudge.currents) {
                if current != original {
                    frame.commands.push(DrawingCommand::Replace {
                        id: original.id(),
                        drawing: current,
                    });
                }
            }
        }
    }
}
