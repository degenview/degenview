//! Moving the selection with the arrow keys.
//!
//! Left and Right move by a candle and Up and Down by one tick of the price, as TradingView's.
//! A held key is one move, as a drag is: the drawings follow it live, and letting go stores
//! them once, as one undo step.

use super::*;
use degenview_pine::runtime::session::Session;

/// How far one press of Up or Down moves a table pinned to the screen, which has no price.
const PINNED_STEP: f32 = 10.0;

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
    /// Candles to the right and presses upwards so far. Counted, so that going there and back
    /// ends exactly where it began.
    bars: f32,
    ups: f32,
}

/// Whether an arrow is still down, or one was pressed in this frame and is yet to be applied.
fn arrows_at_work(input: &egui::InputState) -> bool {
    ARROWS.iter().any(|key| input.key_down(*key))
        || input.events.iter().any(|event| {
            matches!(event, egui::Event::Key { key, pressed: true, .. } if ARROWS.contains(key))
        })
}

fn pointer_busy(input: &egui::InputState) -> bool {
    input.pointer.any_down() || input.pointer.any_pressed()
}

/// The step between two prices of this market: the one it declares, else the last place it is
/// quoted in, else the one its candles are written in, which scripts read as `syminfo.mintick`.
fn tick(price: f64, declared: Option<f64>, proj: &Projection) -> f64 {
    declared
        .filter(|tick| tick.is_finite() && *tick > 0.0)
        .unwrap_or_else(|| {
            if proj.format.decimals.is_some() {
                proj.format.tick_size(price)
            } else {
                Session::inferred_mintick(proj.market)
            }
        })
}

/// Raises `drawing` by `ticks`, counted at its first point. Every point rises by the same price,
/// or on a logarithmic scale by the same ratio, so the drawing keeps its shape on screen.
fn raise(drawing: &mut Drawing, ticks: f32, declared: Option<f64>, proj: &Projection) {
    let Some(first) = drawing.anchors().first().map(|anchor| anchor.price) else {
        return;
    };
    if ticks == 0.0 {
        return;
    }
    let by = f64::from(ticks) * tick(first, declared, proj);
    let ratio =
        (proj.scale.logarithmic && first > 0.0 && first + by > 0.0).then(|| (first + by) / first);
    for anchor in drawing.anchors_mut() {
        anchor.price = match ratio {
            Some(ratio) => anchor.price * ratio,
            None => anchor.price + by,
        };
    }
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
                || !arrows_at_work(input)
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

    /// Moves the selection by the arrows pressed this frame: a candle across, a tick up or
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
            self.commit_released(ui, frame);
            return;
        }
        let (mut bars, mut ups, mut fresh) = (0.0, 0.0, false);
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
                    egui::Key::ArrowUp => ups += 1.0,
                    _ => ups -= 1.0,
                }
                fresh |= !repeat;
                false
            });
        });

        if !started {
            if !fresh {
                return;
            }
            // A move stored earlier this frame is not in `frame.drawings` yet.
            let mut drawings = frame.drawings.to_vec();
            crate::model::drawings::apply_commands(&mut drawings, frame.commands.clone());
            let originals: Vec<Drawing> = drawings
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
                ups: 0.0,
            }));
        }
        if let Some(Gesture::Nudge(nudge)) = &mut self.gesture {
            nudge.bars += bars;
            nudge.ups += ups;
            nudge.currents.clone_from(&nudge.originals);
            let across = nudge.bars * proj.slot_width;
            for drawing in &mut nudge.currents {
                if edit::pinned(drawing) {
                    let delta = egui::vec2(across, -nudge.ups * PINNED_STEP);
                    edit::translate(drawing, delta, proj);
                } else {
                    edit::translate(drawing, egui::vec2(across, 0.0), proj);
                    raise(drawing, nudge.ups, frame.min_tick, proj);
                }
            }
        }
        self.commit_released(ui, frame);
    }

    /// Stores the move once no arrow is down, after this frame's presses have gone into it: a
    /// tap, or a last repeat, can be read in the same frame as its release.
    fn commit_released(&mut self, ui: &egui::Ui, frame: &mut DrawingFrame) {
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
