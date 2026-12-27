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
    pub(super) originals: Vec<Drawing>,
    pub(super) currents: Vec<Drawing>,
    /// Candles to the right and presses upwards so far. Counted, so that going there and back
    /// ends exactly where it began.
    bars: f32,
    ups: f32,
}

/// Whether Escape was pressed while the move was still held: before any arrow was let go.
fn escape_came_first(input: &egui::InputState) -> bool {
    input
        .events
        .iter()
        .take_while(|event| {
            !matches!(event, egui::Event::Key { key, pressed: false, .. } if ARROWS.contains(key))
        })
        .any(|event| {
            matches!(
                event,
                egui::Event::Key {
                    key: egui::Key::Escape,
                    pressed: true,
                    ..
                }
            )
        })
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

/// The step between two prices of this market: the one known of it (`DataSource::price_step`),
/// else the one its candles are written in, which scripts read as `syminfo.mintick`.
fn step(known: Option<PriceStep>, proj: &Projection) -> PriceStep {
    known.unwrap_or_else(|| PriceStep::Even(Session::inferred_mintick(proj.market)))
}

/// Raises `drawing` by the price `by`, counted at its first point. Every point rises by the same
/// price, or on a logarithmic scale by the same ratio, so the drawing keeps its shape on screen.
fn raise(drawing: &mut Drawing, by: f64, proj: &Projection) {
    let Some(first) = drawing.anchors().first().map(|anchor| anchor.price) else {
        return;
    };
    if by == 0.0 {
        return;
    }
    let ratio =
        (proj.scale.logarithmic && first > 0.0 && first + by > 0.0).then(|| (first + by) / first);
    for anchor in drawing.anchors_mut() {
        anchor.price = match ratio {
            Some(ratio) => anchor.price * ratio,
            None => anchor.price + by,
        };
    }
}

impl Nudge {
    /// The price the presses so far raise the selection by: the steps at its first drawing, for
    /// all of it, so that drawings on two sides of a band's edge stay as far apart.
    fn rise(&self, known: Option<PriceStep>, proj: &Projection) -> f64 {
        self.originals
            .iter()
            .filter(|drawing| !edit::pinned(drawing))
            .find_map(|drawing| drawing.anchors().first().map(|anchor| anchor.price))
            .map_or(0.0, |first| {
                step(known, proj).distance(first, f64::from(self.ups))
            })
    }

    pub(super) fn into_moved(self) -> Vec<(Drawing, Drawing)> {
        moved(self.originals, self.currents)
    }
}

impl DrawingLayer {
    /// Stores the move as soon as something other than holding arrows happens. Escape is not
    /// that: it puts the drawings back, also when the arrow is let go in the same frame.
    pub(super) fn settle_nudge(&mut self, ui: &egui::Ui, frame: &mut DrawingFrame) {
        if !matches!(self.gesture, Some(Gesture::Nudge(_))) {
            return;
        }
        if !frame.escape_consumed
            && crate::ui::kit::focus::escape_uncovered(ui.ctx())
            && ui.input(escape_came_first)
        {
            self.gesture = None;
            frame.escape_consumed = true;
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
            let originals: Vec<Drawing> = frame
                .drawings_after_commands()
                .into_iter()
                .filter(|drawing| {
                    frame.is_selected(drawing.id()) && !drawing.locked() && frame.shows(drawing)
                })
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
            let rise = nudge.rise(frame.price_step, proj);
            for drawing in &mut nudge.currents {
                if edit::pinned(drawing) {
                    let delta = egui::vec2(across, -nudge.ups * PINNED_STEP);
                    edit::translate(drawing, delta, proj);
                } else {
                    edit::translate(drawing, egui::vec2(across, 0.0), proj);
                    raise(drawing, rise, proj);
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
            frame.store_move(nudge.into_moved());
        }
    }
}
