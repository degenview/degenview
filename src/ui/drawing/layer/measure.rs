//! Measuring without picking the Ruler. With the cursor in hand, Shift and a drag on empty
//! plot, or Shift+click, a move and a click, shows the Ruler's box and readout.
//!
//! It is the pointer's own view state, not a drawing: there is no command, no undo step and
//! nothing saved, listed or synced. The next click, a drag of the chart, Escape, a right-click,
//! another tool or another market takes it away. Behaviour measured on TradingView
//! (docs/drawing-tools.md).

use super::*;

/// A measurement made from the cursor.
#[derive(Clone, Copy, Debug)]
pub(super) struct Measure {
    from: Anchor,
    to: Anchor,
    phase: Phase,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    /// The button is held. `began` is where it went down if that press started the measurement:
    /// it is a drag to the second point only if it goes somewhere. Any other press sets the
    /// second point.
    Pressed { began: Option<Pos2> },
    /// One point is set: the other follows the pointer until the next click.
    Following,
    /// Both points are set, and it stays to be read.
    Held,
}

impl DrawingLayer {
    /// The button is down on a measurement: that drag is its own, so the chart does not pan.
    /// Between its two clicks nothing is held, and a drag elsewhere (an axis, a pane) is not its.
    pub(super) fn measure_holds_press(&self) -> bool {
        self.measure
            .is_some_and(|measure| matches!(measure.phase, Phase::Pressed { .. }))
    }

    /// A measurement is being made: it follows the pointer and is painted dashed like a Ruler
    /// draft.
    pub(in crate::ui) fn is_measuring(&self) -> bool {
        self.measure
            .is_some_and(|measure| measure.phase != Phase::Held)
    }

    /// Takes the measurement off the chart.
    pub(in crate::ui) fn end_measure(&mut self) {
        self.measure = None;
    }

    /// Lets go of one still being placed, whose pointer something else has taken. A finished one
    /// stays to be read.
    pub(in crate::ui) fn end_unfinished_measure(&mut self) {
        if self.is_measuring() {
            self.measure = None;
        }
    }

    /// The measurement on screen as the Ruler drawing it looks like, for painting and for a
    /// snapshot of the chart. It is never among the chart's drawings.
    pub(in crate::ui) fn measure_drawing(&self) -> Option<Drawing> {
        self.measure.map(|measure| Drawing::Ruler {
            id: 0,
            a: measure.from,
            b: measure.to,
        })
    }

    /// Escape takes the measurement off. It runs on every frame, also on those whose pointer
    /// belongs to something else, so the key never falls through to the tool or the selection
    /// while a measurement is up. Returns whether the key was spent.
    pub(in crate::ui) fn cancel_measure_on_escape(
        &mut self,
        ui: &egui::Ui,
        response: &Response,
    ) -> bool {
        if self.measure.is_none() || !crate::ui::kit::focus::escape_below_popups(ui.ctx()) {
            return false;
        }
        self.measure = None;
        // As for a draft: whatever is left of a drag that was measuring does not pan.
        self.cancelled_drag = response.dragged();
        true
    }

    /// Shift on empty plot with the cursor in hand starts a measurement. Over a drawing or a
    /// handle Shift keeps what it does there.
    fn starts_measure(
        &mut self,
        point: Pos2,
        modifiers: egui::Modifiers,
        frame: &DrawingFrame,
        proj: &Projection,
    ) -> bool {
        modifiers.shift
            && frame.tool == Tool::Cursor
            && self.hit_test(frame, point, proj, true).is_none()
    }

    /// A Shift press that goes on to drag starts a measurement over a drawing that is not
    /// selected too, as on TradingView; over a selected one it drags the drawing instead.
    fn starts_measure_drag(
        &mut self,
        point: Pos2,
        modifiers: egui::Modifiers,
        frame: &DrawingFrame,
        proj: &Projection,
    ) -> bool {
        modifiers.shift
            && frame.tool == Tool::Cursor
            && self
                .hit_test(frame, point, proj, true)
                .is_none_or(|hit| !frame.is_selected(hit.id))
    }

    /// A point of a measurement lands where the Ruler's would. Shift is the gesture itself, so
    /// it does not turn the magnet off.
    fn measure_anchor(
        point: Pos2,
        modifiers: egui::Modifiers,
        frame: &DrawingFrame,
        proj: &Projection,
    ) -> Anchor {
        let modifiers = egui::Modifiers {
            shift: false,
            ..modifiers
        };
        Self::anchor_for(Tool::Ruler, point, modifiers, frame, proj)
    }

    fn begin_measure(
        &mut self,
        point: Pos2,
        phase: Phase,
        modifiers: egui::Modifiers,
        frame: &DrawingFrame,
        proj: &Projection,
    ) {
        let anchor = Self::measure_anchor(point, modifiers, frame, proj);
        self.measure = Some(Measure {
            from: anchor,
            to: anchor,
            phase,
        });
    }

    /// Sets the second point. One that lands on the first measures nothing and is dropped.
    fn finish_measure(&mut self, proj: &Projection) {
        let Some(measure) = &mut self.measure else {
            return;
        };
        if proj.point(measure.from).distance(proj.point(measure.to)) < MIN_EXTENT {
            self.measure = None;
        } else {
            measure.phase = Phase::Held;
        }
    }

    /// A drag began on the plot at `press`. Returns whether the measurement has it.
    pub(super) fn measure_drag_started(
        &mut self,
        press: Pos2,
        modifiers: egui::Modifiers,
        frame: &DrawingFrame,
        proj: &Projection,
    ) -> bool {
        match self.measure.as_mut().map(|measure| &mut measure.phase) {
            Some(phase @ Phase::Following) => {
                *phase = Phase::Pressed { began: None };
                return true;
            }
            Some(Phase::Pressed { .. }) => return true,
            // A drag of the chart or of a drawing takes a finished measurement with it.
            Some(Phase::Held) => self.measure = None,
            None => {}
        }
        if !self.starts_measure_drag(press, modifiers, frame, proj) {
            return false;
        }
        let phase = Phase::Pressed { began: Some(press) };
        self.begin_measure(press, phase, modifiers, frame, proj);
        true
    }

    /// The pointer moved: a measurement being made follows it.
    pub(super) fn measure_to(
        &mut self,
        pointer: Pos2,
        modifiers: egui::Modifiers,
        frame: &DrawingFrame,
        proj: &Projection,
    ) {
        if !self.is_measuring() {
            return;
        }
        let anchor = Self::measure_anchor(pointer, modifiers, frame, proj);
        if let Some(measure) = &mut self.measure {
            measure.to = anchor;
        }
    }

    /// The button came up after a drag.
    pub(super) fn measure_drag_stopped(
        &mut self,
        at: Option<Pos2>,
        modifiers: egui::Modifiers,
        frame: &DrawingFrame,
        proj: &Projection,
    ) {
        let Some(Phase::Pressed { began }) = self.measure.map(|measure| measure.phase) else {
            return;
        };
        if let Some(point) = at {
            self.measure_to(point, modifiers, frame, proj);
        }
        let Some(measure) = &mut self.measure else {
            return;
        };
        let wobble = began.is_some_and(|press| {
            at.is_none_or(|at| !dragged_apart(press, at, measure.from, measure.to, proj))
        });
        if wobble {
            // On the click that started it: the second point is still to come.
            measure.phase = Phase::Following;
        } else {
            self.finish_measure(proj);
        }
    }

    /// A click on the plot. Returns whether it was spent on a measurement and means nothing else.
    pub(super) fn measure_click(
        &mut self,
        point: Pos2,
        modifiers: egui::Modifiers,
        frame: &DrawingFrame,
        proj: &Projection,
    ) -> bool {
        match self.measure.map(|measure| measure.phase) {
            Some(Phase::Following | Phase::Pressed { .. }) => {
                self.measure_to(point, modifiers, frame, proj);
                self.finish_measure(proj);
                true
            }
            Some(Phase::Held) => {
                self.measure = None;
                if self.starts_measure(point, modifiers, frame, proj) {
                    self.begin_measure(point, Phase::Following, modifiers, frame, proj);
                    return true;
                }
                // Shift on a drawing still adds it to the selection.
                !(modifiers.shift && frame.tool == Tool::Cursor)
            }
            None => {
                if self.starts_measure(point, modifiers, frame, proj) {
                    self.begin_measure(point, Phase::Following, modifiers, frame, proj);
                }
                // The click is still the cursor's: Shift on empty chart keeps the selection.
                false
            }
        }
    }
}
