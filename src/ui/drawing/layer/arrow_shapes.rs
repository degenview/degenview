//! The arrows projected onto the plot, and the heads any line can carry.

use super::shape::{HandleSpot, LineParts, Own, Screen, TextPlace, vertex_handles};
use crate::model::drawings::style::{DrawingStyle, LineEnd};
use crate::model::{ArrowDirection, Geometry};
use crate::ui::drawing::geometry as geo;
use eframe::egui::{Pos2, pos2};

/// Builds the screen shape of an arrow, an arrow marker or an arrow mark. `anchors` are the
/// geometry's anchors on screen, already checked to be finite.
pub(super) fn project(
    geometry: &Geometry,
    style: &DrawingStyle,
    anchors: &[Pos2],
) -> Option<Screen> {
    let screen = match geometry {
        Geometry::Arrow { .. } => arrow(style, anchors),
        Geometry::ArrowMarker { .. } => marker(style, anchors),
        Geometry::ArrowMark { direction, .. } => mark(*direction, anchors[0]),
        _ => return None,
    };
    screen.finish(style.stroke.width / 2.0 + 8.0)
}

fn arrow(style: &DrawingStyle, anchors: &[Pos2]) -> Screen {
    let (a, b) = (anchors[0], anchors[1]);
    let (line, heads) = with_heads(
        vec![a, b],
        style.head_start,
        style.head_end,
        style.stroke.width,
    );
    let mut screen = Screen::empty();
    screen.lines.push(line);
    screen.solids = heads;
    screen.own = Own::Line(LineParts {
        ends: Some((a, b)),
        middle_dot: style.middle_point.then(|| a.lerp(b, 0.5)),
        ..LineParts::default()
    });
    screen.handles = vertex_handles(anchors);
    screen.text = Some(TextPlace::At {
        point: a.lerp(b, 0.5),
        above: true,
    });
    screen
}

/// The fat arrow: one solid polygon, or a line while it is too short for one.
fn marker(style: &DrawingStyle, anchors: &[Pos2]) -> Screen {
    let (a, b) = (anchors[0], anchors[1]);
    let mut screen = Screen::empty();
    if let Some(polygon) = geo::arrow_marker(a, b, style.stroke.width) {
        screen.solids.push(polygon);
    } else {
        screen.lines.push(vec![a, b]);
    }
    screen.handles = vertex_handles(anchors);
    screen.text = Some(TextPlace::At {
        point: a.lerp(b, 0.5),
        above: true,
    });
    screen
}

/// The arrow mark up or down, its text past the end away from its tip.
fn mark(direction: ArrowDirection, at: Pos2) -> Screen {
    let up = direction == ArrowDirection::Up;
    let glyph = geo::arrow_mark(at, up);
    let heights = glyph.iter().map(|point| point.y);
    let far = if up {
        heights.fold(f32::MIN, f32::max)
    } else {
        heights.fold(f32::MAX, f32::min)
    };
    let mut screen = Screen::empty();
    screen.text = Some(TextPlace::At {
        point: pos2(at.x, far),
        above: !up,
    });
    screen.solids.push(glyph);
    screen.handles = vec![HandleSpot::anchor(0, at)];
    screen
}

/// The arrowhead size for a line of `width`.
fn head_size(width: f32) -> (f32, f32) {
    let length = 8.0 + width * 2.5;
    (length, length * 0.5)
}

/// `points` with arrowheads at the chosen ends: the line is pulled back so it does not poke
/// through a head, and each head is a solid triangle.
pub(super) fn with_heads(
    mut points: Vec<Pos2>,
    left: LineEnd,
    right: LineEnd,
    width: f32,
) -> (Vec<Pos2>, Vec<Vec<Pos2>>) {
    let mut heads = Vec::new();
    let (length, half) = head_size(width);
    if points.len() >= 2 && right == LineEnd::Arrow {
        let (from, tip) = (points[points.len() - 2], points[points.len() - 1]);
        let reach = length.min(from.distance(tip) * 0.9);
        if let Some(head) = geo::arrowhead(from, tip, reach, half * reach / length) {
            heads.push(head.to_vec());
            let direction = (tip - from) / from.distance(tip).max(1e-3);
            let last = points.len() - 1;
            points[last] = tip - direction * (reach * 0.8);
        }
    }
    if points.len() >= 2 && left == LineEnd::Arrow {
        let (from, tip) = (points[1], points[0]);
        let reach = length.min(from.distance(tip) * 0.9);
        if let Some(head) = geo::arrowhead(from, tip, reach, half * reach / length) {
            heads.push(head.to_vec());
            let direction = (tip - from) / from.distance(tip).max(1e-3);
            points[0] = tip - direction * (reach * 0.8);
        }
    }
    (points, heads)
}
