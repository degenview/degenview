//! Where a point placed or dragged with the pointer lands: on its bar, its price snapped by the
//! magnet, the shape held by Shift.

use super::edit::Part;
use super::{DrawingFrame, DrawingLayer, Gesture, Projection};
use crate::model::{Anchor, MagnetMode, Placement, Tool};
use crate::ui::drawing::geometry as geo;
use eframe::egui::{self, Pos2};

/// A drag shorter than this (px) starts a click-move-click draft instead.
const MIN_DRAG: f32 = 4.0;

/// The tools whose second anchor Shift holds on a multiple of 45 degrees around the first: the
/// lines and the baseline of a channel. TradingView holds neither a pitchfork nor a regression
/// trend (fitted to the bars between its ends), so neither is held here.
pub(super) fn snaps_angle(tool: Tool) -> bool {
    matches!(
        tool,
        Tool::TrendLine
            | Tool::Ray
            | Tool::InfoLine
            | Tool::ExtendedLine
            | Tool::TrendAngle
            | Tool::Arrow
            | Tool::ArrowMarker
            | Tool::ParallelChannel
            | Tool::FlatChannel
            | Tool::DisjointChannel
    )
}

/// The point [`held`] measures from: the first anchor, while the second is being placed. Later
/// anchors (a channel's width, a pitchfork's third point) are free.
pub(super) fn baseline(placed: &[Anchor], proj: &Projection) -> Option<Pos2> {
    match placed {
        [first] => Some(proj.point(*first)),
        _ => None,
    }
}

/// Where a second anchor is held to keep a shape: a box under Shift square, a line under Shift on
/// a multiple of 45 degrees. `None` where the pointer is free.
pub(super) fn held(tool: Tool, first: Option<Pos2>, pointer: Pos2, shift: bool) -> Option<Pos2> {
    let first = first?;
    // A signpost's plate is straight above or below its anchor, whatever the modifiers.
    if tool == Tool::Signpost {
        return Some(Pos2::new(first.x, pointer.y));
    }
    // A fixed Gann square is always square on the screen, and is placed so.
    if tool == Tool::GannSquareFixed {
        return Some(geo::constrained_corner(first, pointer, true));
    }
    if !shift {
        return None;
    }
    match tool {
        // The trend line of circles at 45 degrees is the one that makes them round.
        Tool::Rectangle | Tool::Ellipse | Tool::FibCircles => {
            Some(geo::constrained_corner(first, pointer, true))
        }
        tool if snaps_angle(tool) => Some(geo::snap_angle(first, pointer)),
        _ => None,
    }
}

/// `pointer`, or where [`held`] keeps it, on the bar that takes it: the shape holds there too.
pub(super) fn constrained(
    tool: Tool,
    first: Option<Pos2>,
    pointer: Pos2,
    shift: bool,
    proj: &Projection,
) -> Pos2 {
    match (first, held(tool, first, pointer, shift)) {
        (Some(from), Some(shaped)) => proj.on_column(from, shaped),
        _ => pointer,
    }
}

/// Whether a press at `press` that is let go at `release` drew from `from` to `to`: the pointer
/// travelled, and the two ends are apart. Ends stand on bars, so their distance alone would take
/// a wobble over the edge between two bars for a drag.
pub(super) fn dragged_apart(
    press: Pos2,
    release: Pos2,
    from: Anchor,
    to: Anchor,
    proj: &Projection,
) -> bool {
    press.distance(release) >= MIN_DRAG && proj.point(from).distance(proj.point(to)) >= MIN_DRAG
}

/// The magnet a drawing's point takes: inverted while the invert key is held; Shift holds it
/// off, and a freehand stroke never takes it.
fn point_magnet(tool: Tool, modifiers: egui::Modifiers, frame: &DrawingFrame) -> MagnetMode {
    if tool.spec().placement == Placement::Freehand || modifiers.shift {
        MagnetMode::Off
    } else {
        frame.magnet.inverted(modifiers.command)
    }
}

/// The anchor a placed or dragged point lands on: on the bar under the pointer, its price
/// snapped by [`point_magnet`].
pub(super) fn anchor_for(
    tool: Tool,
    point: Pos2,
    modifiers: egui::Modifiers,
    frame: &DrawingFrame,
    proj: &Projection,
) -> Anchor {
    proj.bar_anchor(point, point_magnet(tool, modifiers, frame))
        .0
}

impl DrawingLayer {
    /// The magnet the next point placed or dragged at `point` takes, for the crosshair to show
    /// where it lands. Off where a click or drag there would snap nothing, so that ⌘/Ctrl never
    /// jerks a resting crosshair.
    pub(in crate::ui) fn hover_magnet(
        &mut self,
        frame: &DrawingFrame,
        point: Pos2,
        modifiers: egui::Modifiers,
        proj: &Projection,
    ) -> MagnetMode {
        if frame.erases() || frame.is_inert() {
            return MagnetMode::Off;
        }
        if self.is_measuring()
            || (self.gesture.is_none() && self.shift_measures(point, modifiers, frame, proj))
        {
            return Self::measure_magnet(modifiers, frame);
        }
        match &self.gesture {
            Some(Gesture::Edit(edit)) if edit.part != Part::Body => {
                point_magnet(Tool::Cursor, modifiers, frame)
            }
            _ if frame.tool == Tool::Cursor => MagnetMode::Off,
            _ => point_magnet(frame.tool, modifiers, frame),
        }
    }
}
