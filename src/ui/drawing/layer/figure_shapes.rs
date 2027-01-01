//! The plain figures projected onto the plot: rectangles, circles, triangles, paths, arcs and
//! curves.

use super::Projection;
use super::arrow_shapes::with_heads;
use super::edit::Part;
use super::shape::{HandleSpot, Screen, Styled, TextPlace, box_handles, vertex_handles};
use crate::model::Geometry;
use crate::model::drawings::style::DrawingStyle;
use crate::ui::drawing::geometry as geo;
use eframe::egui::{Pos2, Rect, Vec2, pos2, vec2};

/// Builds the screen shape of a figure. `anchors` are the geometry's anchors on screen, already
/// checked to be finite.
pub(super) fn project(
    geometry: &Geometry,
    style: &DrawingStyle,
    proj: &Projection,
    anchors: &[Pos2],
) -> Option<Screen> {
    let screen = match geometry {
        Geometry::Rectangle { .. } => rectangle(style, proj, anchors),
        Geometry::RotatedRectangle { .. } => rotated_rectangle(anchors),
        Geometry::Circle { .. } => circle(anchors)?,
        Geometry::Ellipse { .. } => ellipse(anchors)?,
        Geometry::Triangle { .. } => closed(anchors),
        Geometry::Polyline { closed: true, .. } if anchors.len() >= 3 => closed(anchors),
        Geometry::Polyline { .. } => {
            let mut screen = Screen::empty();
            screen.lines.push(anchors.to_vec());
            screen.handles = vertex_handles(anchors);
            screen
        }
        Geometry::Path { .. } => path(style, anchors),
        Geometry::Arc { .. } => arc(anchors),
        Geometry::Curve { .. } => {
            let (a, b, control) = (anchors[0], anchors[1], anchors[2]);
            let line = geo::flatten_quad(a, control, b);
            curve(line, [[a, control], [b, control]], style, proj, anchors)
        }
        Geometry::DoubleCurve { .. } => {
            let (a, b, c1, c2) = (anchors[0], anchors[1], anchors[2], anchors[3]);
            let line = geo::flatten_cubic(a, c1, c2, b);
            curve(line, [[a, c1], [b, c2]], style, proj, anchors)
        }
        _ => return None,
    };
    screen.finish(style.stroke.width / 2.0 + 8.0)
}

/// An outline and its inside.
fn outlined(polygon: Vec<Pos2>, handles: Vec<HandleSpot>) -> Screen {
    let mut screen = Screen::empty();
    screen.outlines.push(polygon.clone());
    screen.fill = polygon;
    screen.handles = handles;
    screen
}

/// The polygon through the anchors: a triangle, a closed polyline.
fn closed(anchors: &[Pos2]) -> Screen {
    outlined(anchors.to_vec(), vertex_handles(anchors))
}

/// A rectangle, whose top and bottom run on to the plot's edge on a side it is extended to, with
/// no edge there.
fn rectangle(style: &DrawingStyle, proj: &Projection, anchors: &[Pos2]) -> Screen {
    let rect = Rect::from_two_pos(anchors[0], anchors[1]);
    let left = if style.extend_left {
        proj.plot.left().min(rect.left())
    } else {
        rect.left()
    };
    let right = if style.extend_right {
        proj.plot.right().max(rect.right())
    } else {
        rect.right()
    };
    let (top, bottom) = (rect.top(), rect.bottom());
    let mut screen = outlined(
        vec![
            pos2(left, top),
            pos2(right, top),
            pos2(right, bottom),
            pos2(left, bottom),
        ],
        box_handles(rect),
    );
    if style.extend_left || style.extend_right {
        screen.outlines.clear();
        screen.lines.push(vec![pos2(left, top), pos2(right, top)]);
        screen
            .lines
            .push(vec![pos2(left, bottom), pos2(right, bottom)]);
        if !style.extend_left {
            screen.lines.push(vec![pos2(left, top), pos2(left, bottom)]);
        }
        if !style.extend_right {
            screen
                .lines
                .push(vec![pos2(right, top), pos2(right, bottom)]);
        }
    }
    if style.middle_line.enabled {
        let y = rect.center().y;
        let line = vec![pos2(left, y), pos2(right, y)];
        screen.styled.push(Styled::new(line, &style.middle_line));
    }
    screen.text = Some(TextPlace::Label(rect));
    screen
}

/// Two corners of one side and the width square to it; a line while it has no width.
fn rotated_rectangle(anchors: &[Pos2]) -> Screen {
    let (a, b, c) = (anchors[0], anchors[1], anchors[2]);
    if let Some(corners) = geo::rotated_rect(a, b, c) {
        let handles = vec![
            HandleSpot::anchor(0, a),
            HandleSpot::anchor(1, b),
            HandleSpot::side_anchor(2, corners[2].lerp(corners[3], 0.5)),
        ];
        return outlined(corners.to_vec(), handles);
    }
    let mut screen = Screen::empty();
    screen.lines.push(vec![a, b]);
    screen.handles = vertex_handles(&[a, b, c]);
    screen
}

/// A centre, which moves it, and a point on the rim.
fn circle(anchors: &[Pos2]) -> Option<Screen> {
    let (center, edge) = (anchors[0], anchors[1]);
    let radius = center.distance(edge);
    let polygon = geo::ellipse_polygon(center, radius, radius);
    if polygon.is_empty() {
        return None;
    }
    let handles = vec![
        HandleSpot::anchor(1, edge),
        HandleSpot::control(Part::Body, center),
    ];
    let mut screen = outlined(polygon, handles);
    screen.text = Some(TextPlace::Label(Rect::from_center_size(
        center,
        vec2(radius * 2.0, radius * 2.0),
    )));
    Some(screen)
}

fn ellipse(anchors: &[Pos2]) -> Option<Screen> {
    let rect = Rect::from_two_pos(anchors[0], anchors[1]);
    let polygon = geo::ellipse_polygon(rect.center(), rect.width() / 2.0, rect.height() / 2.0);
    if polygon.is_empty() {
        return None;
    }
    let mut screen = outlined(polygon, box_handles(rect));
    screen.text = Some(TextPlace::Label(rect));
    Some(screen)
}

fn path(style: &DrawingStyle, anchors: &[Pos2]) -> Screen {
    let (line, heads) = with_heads(
        anchors.to_vec(),
        style.head_start,
        style.head_end,
        style.stroke.width,
    );
    let mut screen = Screen::empty();
    screen.lines.push(line);
    screen.solids = heads;
    screen.handles = vertex_handles(anchors);
    screen
}

/// Two ends and a point the arc goes through; a straight line while the three are on one.
fn arc(anchors: &[Pos2]) -> Screen {
    let (start, end, through) = (anchors[0], anchors[1], anchors[2]);
    let mut screen = Screen::empty();
    match geo::arc_through(start, end, through) {
        Some(arc) => {
            let curve = arc.flatten();
            screen.fill = curve.clone();
            screen.lines.push(curve);
        }
        None => screen.lines.push(vec![start, end]),
    }
    screen.handles = vertex_handles(anchors);
    screen
}

/// A flattened curve with its heads, extensions, fill and handles: the two ends solid, the
/// controls after them hollow. Each of `arms` runs from an end of the curve to its control, and
/// the curve leaves that end the other way.
fn curve(
    line: Vec<Pos2>,
    arms: [[Pos2; 2]; 2],
    style: &DrawingStyle,
    proj: &Projection,
    anchors: &[Pos2],
) -> Screen {
    let mut screen = Screen::empty();
    screen.fill = line.clone();
    let (line, heads) = with_heads(line, style.head_start, style.head_end, style.stroke.width);
    screen.lines.push(line);
    screen.solids = heads;
    // "Left" and "right" are the ends as they sit on screen, whichever was placed first.
    let left = usize::from(arms[0][0].x > arms[1][0].x);
    for (wanted, end) in [(style.extend_left, left), (style.extend_right, 1 - left)] {
        let [from, control] = arms[end];
        let away: Vec2 = from - control;
        if wanted && away.length() > 1e-3 {
            let (_, reach) = geo::extend_to_rect(from, from + away, proj.plot, false, true);
            screen.lines.push(vec![from, reach]);
        }
    }
    screen.guides = arms.to_vec();
    screen.handles = anchors
        .iter()
        .enumerate()
        .map(|(index, pos)| {
            if index < 2 {
                HandleSpot::anchor(index, *pos)
            } else {
                HandleSpot::control(Part::Anchor(index), *pos)
            }
        })
        .collect();
    screen
}
