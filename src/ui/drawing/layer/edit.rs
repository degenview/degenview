//! Editing a placed drawing: which part the pointer grabbed, what dragging it does, and the
//! structural edits (inserting and removing a vertex, duplicating). All pure functions of a
//! drawing and a projection, so every tool is tested without a window.

use super::Projection;
use crate::model::fib;
use crate::model::fib::gann::GannKind;
use crate::model::forecast::position::Side;
use crate::model::{Anchor, Drawing, Geometry, MagnetMode, Tool};
use crate::ui::drawing::geometry::line as lines;
use crate::ui::drawing::render::{self, RulerCorner};
use eframe::egui::{Pos2, Vec2, vec2};

/// Keeps a position's levels on their own sides of the entry, at least a tick apart, as
/// TradingView does: the level whose handle is dragged stops there.
fn keep_position_sides(result: &mut Drawing, part: Part, proj: &Projection) {
    let Part::Anchor(index) = part else {
        return;
    };
    let Some(Geometry::Position {
        side,
        entry,
        target,
        stop,
    }) = result.geometry_mut()
    else {
        return;
    };
    // Counted so that profit is upwards for either side.
    let up = if *side == Side::Long { 1.0 } else { -1.0 };
    let tick = proj.format.tick_size(entry.price);
    let (at, win, loss) = (up * entry.price, up * target.price, up * stop.price);
    match index {
        0 => entry.price = up * at.max(loss + tick).min(win - tick),
        1 => target.price = up * win.max(at + tick),
        2 => stop.price = up * loss.min(at - tick),
        _ => {}
    }
}

/// How far a duplicate is offset from the original, in px (right and down).
pub(super) const DUPLICATE_OFFSET: Vec2 = Vec2::new(16.0, 16.0);

/// One of the eight handles of a box-shaped drawing (a rectangle or an ellipse).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum BoxHandle {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

impl BoxHandle {
    pub(super) const ALL: [Self; 8] = [
        Self::TopLeft,
        Self::Top,
        Self::TopRight,
        Self::Right,
        Self::BottomRight,
        Self::Bottom,
        Self::BottomLeft,
        Self::Left,
    ];

    /// `Some(true)` for a handle on the left edge, `Some(false)` on the right, `None` when it
    /// does not move the horizontal extent.
    fn horizontal(self) -> Option<bool> {
        match self {
            Self::TopLeft | Self::BottomLeft | Self::Left => Some(true),
            Self::TopRight | Self::BottomRight | Self::Right => Some(false),
            Self::Top | Self::Bottom => None,
        }
    }

    /// `Some(true)` for a handle on the top edge, `Some(false)` on the bottom.
    fn vertical(self) -> Option<bool> {
        match self {
            Self::TopLeft | Self::TopRight | Self::Top => Some(true),
            Self::BottomLeft | Self::BottomRight | Self::Bottom => Some(false),
            Self::Left | Self::Right => None,
        }
    }

    /// Where the handle sits on the box.
    pub(super) fn position(self, rect: eframe::egui::Rect) -> Pos2 {
        let x = match self.horizontal() {
            Some(true) => rect.left(),
            Some(false) => rect.right(),
            None => rect.center().x,
        };
        let y = match self.vertical() {
            Some(true) => rect.top(),
            Some(false) => rect.bottom(),
            None => rect.center().y,
        };
        Pos2::new(x, y)
    }
}

/// The part of a drawing the pointer is on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Part {
    /// The shape itself: dragging moves all of it.
    Body,
    /// The anchor at this index of `Drawing::anchors`.
    Anchor(usize),
    Box(BoxHandle),
    /// The right edge of a text box: dragging it sets the width the text wraps at.
    Width,
    /// The border to the right of this column of a table: dragging it resizes the column.
    Column(usize),
    /// The border under this row of a table: dragging it resizes the row.
    Row(usize),
    /// The label of a note or a signpost (the second anchor): dragging it moves the label by
    /// the pointer's travel, so a handle that is not on the anchor itself does not make it jump.
    Label,
    /// A ruler's corner.
    Corner(RulerCorner),
}

/// A box's two corner anchors with `handle` dragged to `to`, the opposite edges left in place.
/// Each axis is written to whichever stored anchor owns that edge, so the stored order survives
/// and dragging past the opposite edge flips the box without a special case.
pub(super) fn resize_box(a: Anchor, b: Anchor, handle: BoxHandle, to: Anchor) -> (Anchor, Anchor) {
    let (mut a, mut b) = (a, b);
    if let Some(left) = handle.horizontal() {
        if left == (a.time_ms <= b.time_ms) {
            a.time_ms = to.time_ms;
        } else {
            b.time_ms = to.time_ms;
        }
    }
    if let Some(top) = handle.vertical() {
        if top == (a.price >= b.price) {
            a.price = to.price;
        } else {
            b.price = to.price;
        }
    }
    (a, b)
}

/// `original` after dragging `part` from `press` to `now`. `target` is where an anchor handle
/// lands (the pointer's bar, with the magnet's price); a body drag moves every anchor by the
/// bars the pointer crossed and by its pixels up or down, which keeps it right on a log scale too.
/// `edited`, with a Gann square's ratio of price to time held at what `original` had while one of
/// its corners moves: the corner takes the price its bars-wide box would have at that ratio.
/// Anything else, or a box with no ratio to hold, is `edited` as it was.
pub(super) fn keep_ratio(
    original: &Drawing,
    mut edited: Drawing,
    part: Part,
    proj: &Projection,
) -> Drawing {
    let (Part::Anchor(index), Some(Geometry::Gann { kind, points })) = (part, original.geometry())
    else {
        return edited;
    };
    if *kind != GannKind::Square || points.len() != 2 || index > 1 {
        return edited;
    }
    let bars =
        |a: &Anchor, b: &Anchor| proj.times.index_of(b.time_ms) - proj.times.index_of(a.time_ms);
    let Some(rate) = fib::gann::price_per_bar(
        points[0].price,
        points[1].price,
        bars(&points[0], &points[1]),
    ) else {
        return edited;
    };
    let anchors = edited.anchors();
    let (fixed, moved) = (anchors[1 - index], anchors[index]);
    let width = bars(&fixed, &moved).abs();
    let direction = (moved.price - fixed.price).signum();
    if let Some(anchor) = edited.anchors_mut().into_iter().nth(index) {
        let price = fixed.price + direction * width * rate;
        if price.is_finite() {
            anchor.price = price;
        }
    }
    edited
}

pub(super) fn edited(
    original: &Drawing,
    part: Part,
    press: Pos2,
    now: Pos2,
    target: Anchor,
    proj: &Projection,
    shift: bool,
) -> Drawing {
    let delta = now - press;
    // A drawing moves by whole bars, stepping when the crosshair does.
    let stepped = Vec2::new(
        proj.slots_between(press.x, now.x) as f32 * proj.slot_width,
        delta.y,
    );
    let mut result = original.clone();
    match part {
        Part::Body if pinned(&result) => {
            translate(&mut result, held_to_axis(delta, delta, shift), proj);
        }
        Part::Body => translate(&mut result, held_to_axis(stepped, delta, shift), proj),
        // A pinned table has no anchor to set: its corner moves with the pointer instead.
        Part::Anchor(_) if pinned(&result) => translate(&mut result, delta, proj),
        // A position's target and stop are only prices.
        Part::Anchor(index @ (1 | 2))
            if matches!(original.geometry(), Some(Geometry::Position { .. })) =>
        {
            if let Some(anchor) = result.anchors_mut().into_iter().nth(index) {
                anchor.price = target.price;
            }
        }
        Part::Anchor(index) => {
            // A fixed Gann square keeps its corner on the screen's diagonal from the other one.
            let held = match (
                original.geometry(),
                original.anchors().get(1 - index.min(1)),
            ) {
                (
                    Some(Geometry::Gann {
                        kind: GannKind::SquareFixed,
                        ..
                    }),
                    Some(other),
                ) if index < 2 => {
                    // As when it is placed: the pointer says which way, the target how high.
                    let toward = Pos2::new(now.x, proj.point(target).y);
                    let from = Some(proj.point(*other));
                    let corner =
                        super::constrained(Tool::GannSquareFixed, from, toward, false, proj);
                    proj.bar_anchor(corner, MagnetMode::Off).0
                }
                _ if shift => shift_held(original, index, now, proj).unwrap_or(target),
                _ => target,
            };
            if let Some(anchor) = result.anchors_mut().into_iter().nth(index) {
                *anchor = held;
            }
        }
        Part::Column(column) => {
            if let Some(grid) = grid_of(original, proj)
                && let Some(Geometry::Table(table)) = result.geometry_mut()
                && let (Some(left), Some(right)) = (grid.xs.get(column), grid.xs.get(column + 1))
            {
                table.resize_column(column, (right - left) + delta.x);
            }
        }
        Part::Row(row) => {
            if let Some(grid) = grid_of(original, proj)
                && let Some(Geometry::Table(table)) = result.geometry_mut()
                && let (Some(top), Some(bottom)) = (grid.ys.get(row), grid.ys.get(row + 1))
            {
                table.resize_row(row, (bottom - top) + delta.y);
            }
        }
        Part::Box(handle) if matches!(original.geometry(), Some(Geometry::Table(_))) => {
            if handle == BoxHandle::BottomRight
                && let Some(grid) = grid_of(original, proj)
                && let (Some(width), Some(height)) = (
                    grid.xs.last().zip(grid.xs.first()).map(|(r, l)| r - l),
                    grid.ys.last().zip(grid.ys.first()).map(|(b, t)| b - t),
                )
                && let Some(Geometry::Table(table)) = result.geometry_mut()
            {
                table.scale_to(width + delta.x, height + delta.y);
            }
        }
        Part::Box(handle) => match &mut result {
            Drawing::Shape {
                geometry: Geometry::Rectangle { a, b } | Geometry::Ellipse { a, b },
                ..
            } => (*a, *b) = resize_box(*a, *b, handle, target),
            Drawing::Shape {
                geometry: Geometry::Image(image),
                ..
            } => {
                let resized = resize_image(image, handle, now, proj);
                image.at = proj.anchor(resized.min);
                image.size = [resized.width(), resized.height()];
            }
            Drawing::Shape {
                geometry: Geometry::Card { card, .. },
                ..
            } if handle == BoxHandle::BottomRight => card.resize_by(delta.x, delta.y),
            _ => {}
        },
        Part::Label => {
            if let Some(label) = result.anchors_mut().into_iter().nth(1) {
                *label = shifted(*label, true, stepped, proj);
            }
        }
        // A position's width is the time of its right edge.
        Part::Width if matches!(original.geometry(), Some(Geometry::Position { .. })) => {
            if let Some(Geometry::Position { target: end, .. }) = result.geometry_mut() {
                end.time_ms = target.time_ms;
            }
        }
        Part::Width => {
            if let Some(width) = dragged_width(original, proj, press, now)
                && let Drawing::Shape { style, .. } = &mut result
            {
                style.wrap = true;
                style.box_width = width;
            }
        }
        Part::Corner(corner) => {
            if let Drawing::Ruler { a, b, .. } = &mut result {
                (*a, *b) = render::resize_ruler(*a, *b, corner, target);
            }
        }
    }
    keep_times(original, &mut result, proj);
    keep_channel_width(original, &mut result, part, press, now, proj);
    keep_position_sides(&mut result, part, proj);
    if let (Some(edited), Some(before)) = (result.geometry_mut(), original.geometry()) {
        edited.constrain(before);
    }
    result
}

/// Gives each point that is still on the bar it was on the time it had (`TimeIndex::kept`): one set
/// on a Thursday and drawn on its week's bar stays a Thursday's while only its price changes.
fn keep_times(original: &Drawing, result: &mut Drawing, proj: &Projection) {
    if !original.stands_on_bars() {
        return;
    }
    let before = original.anchors();
    for (anchor, was) in result.anchors_mut().into_iter().zip(before.iter()) {
        anchor.time_ms = proj.times.kept(was.time_ms, anchor.time_ms);
    }
}

/// The outer width a text box has after its right edge is dragged from `press` to `now`: its
/// width now, moved by the pointer's travel. `None` for a drawing with no text box.
fn dragged_width(original: &Drawing, proj: &Projection, press: Pos2, now: Pos2) -> Option<f32> {
    let screen = super::shape::build(original, proj)?;
    let Some(super::shape::TextPlace::Inside(rect)) = screen.text else {
        return None;
    };
    Some((rect.width() + (now.x - press.x)).clamp(
        crate::model::drawings::style::MIN_BOX_WIDTH,
        crate::model::drawings::style::MAX_BOX_WIDTH,
    ))
}

/// Moves a drawing by `delta` px on screen, to the nearest whole bar across. A drawing at chart
/// points moves every anchor, which keeps it right on a log scale too; a table pinned to the screen moves its pinned place by the
/// same fraction of the plot.
pub(super) fn translate(drawing: &mut Drawing, delta: Vec2, proj: &Projection) {
    if let Some(Geometry::Table(table)) = drawing.geometry_mut()
        && let Some(place) = &mut table.screen
    {
        place.x += delta.x / proj.plot.width().max(1.0);
        place.y += delta.y / proj.plot.height().max(1.0);
        *place = place.clamped();
        return;
    }
    let on_bars = drawing.stands_on_bars();
    for anchor in drawing.anchors_mut() {
        *anchor = shifted(*anchor, on_bars, delta, proj);
    }
}

/// `anchor` moved by `delta` px, across by the nearest count of bars. It is counted in bars, not
/// read back off the screen, so a point on a bar stays exactly on one, and one that is not
/// (`on_bars` false) keeps its place between two.
fn shifted(anchor: Anchor, on_bars: bool, delta: Vec2, proj: &Projection) -> Anchor {
    let bars = f64::from(delta.x / proj.slot_width).round();
    let time_ms = if bars == 0.0 || !bars.is_finite() {
        anchor.time_ms
    } else if on_bars {
        // Its new bar's open: what the point was inside its old one does not go with it.
        proj.times
            .time_at(proj.times.index_of(anchor.time_ms) + bars)
    } else {
        proj.times
            .time_at(proj.times.place_of(anchor.time_ms) + bars)
    };
    let price = if delta.y == 0.0 {
        anchor.price
    } else {
        proj.scale.price(proj.scale.y(anchor.price) + delta.y)
    };
    Anchor { time_ms, price }
}

/// Whether the drawing is a table pinned to the screen.
pub(super) fn pinned(drawing: &Drawing) -> bool {
    matches!(drawing.geometry(), Some(Geometry::Table(table)) if table.screen.is_some())
}

/// Where the cells of a table drawing are on screen now.
fn grid_of(drawing: &Drawing, proj: &Projection) -> Option<super::shape::Grid> {
    Some(super::shape::build(drawing, proj)?.table()?.grid.clone())
}

/// The smallest a picture is resized to, on each side, in px.
const MIN_PICTURE: f32 = 16.0;

/// Where a picture is on screen: its top-left corner at its chart point, and its own size.
pub(super) fn picture_rect(
    image: &crate::model::annotation::image_content::ImageData,
    proj: &Projection,
) -> eframe::egui::Rect {
    eframe::egui::Rect::from_min_size(
        proj.exact_point(image.at),
        eframe::egui::vec2(image.size[0], image.size[1]),
    )
}

/// The rectangle of a picture with `handle` dragged to `pointer`. The opposite edges stay where
/// they are. When the picture keeps its shape, a corner takes the larger of the two moves and the
/// other side follows from the shape, and an edge takes its own move and the other side follows
/// about its middle. Worked in screen space; the caller stores its corner as a chart point and its
/// size in pixels.
pub(super) fn resize_image(
    image: &crate::model::annotation::image_content::ImageData,
    handle: BoxHandle,
    pointer: Pos2,
    proj: &Projection,
) -> eframe::egui::Rect {
    let rect = picture_rect(image, proj);
    let aspect = image.aspect();
    let (left, right) = (
        handle.horizontal() == Some(true),
        handle.horizontal() == Some(false),
    );
    let (top, bottom) = (
        handle.vertical() == Some(true),
        handle.vertical() == Some(false),
    );
    // The edges that stay put.
    let fixed_x = if left { rect.right() } else { rect.left() };
    let fixed_y = if top { rect.bottom() } else { rect.top() };
    let mut min = rect.min;
    let mut max = rect.max;
    if image.keep_aspect {
        if (left || right) && (top || bottom) {
            let across = (pointer.x - fixed_x).abs().max(MIN_PICTURE);
            let down = (pointer.y - fixed_y).abs().max(MIN_PICTURE);
            let width = across.max(down * aspect);
            let height = width / aspect;
            let x = if left {
                fixed_x - width
            } else {
                fixed_x + width
            };
            let y = if top {
                fixed_y - height
            } else {
                fixed_y + height
            };
            min = Pos2::new(x.min(fixed_x), y.min(fixed_y));
            max = Pos2::new(x.max(fixed_x), y.max(fixed_y));
        } else if left || right {
            let width = (pointer.x - fixed_x).abs().max(MIN_PICTURE);
            let height = width / aspect;
            let x = if left {
                fixed_x - width
            } else {
                fixed_x + width
            };
            min = Pos2::new(x.min(fixed_x), rect.center().y - height / 2.0);
            max = Pos2::new(x.max(fixed_x), rect.center().y + height / 2.0);
        } else {
            let height = (pointer.y - fixed_y).abs().max(MIN_PICTURE);
            let width = height * aspect;
            let y = if top {
                fixed_y - height
            } else {
                fixed_y + height
            };
            min = Pos2::new(rect.center().x - width / 2.0, y.min(fixed_y));
            max = Pos2::new(rect.center().x + width / 2.0, y.max(fixed_y));
        }
    } else {
        if left || right {
            let x = pointer.x;
            min.x = x.min(fixed_x);
            max.x = x.max(fixed_x);
        }
        if top || bottom {
            let y = pointer.y;
            min.y = y.min(fixed_y);
            max.y = y.max(fixed_y);
        }
    }
    eframe::egui::Rect::from_min_max(min, max)
}

/// A parallel channel keeps the price distance between its edges when an end of the first edge
/// is dragged, and the handle on the second edge moves that distance by the pointer's vertical
/// travel alone. Both are worked in screen space, where the distance is a vertical offset, so
/// they are right on a log scale too, and where the points are drawn: what is kept is the width
/// on screen. An edge whose ends are on one bar is drawn upright and has none, so there it is
/// worked at the points' exact times.
fn keep_channel_width(
    original: &Drawing,
    result: &mut Drawing,
    part: Part,
    press: Pos2,
    now: Pos2,
    proj: &Projection,
) {
    let (
        Some(Geometry::ParallelChannel { a, b, c }),
        Some(Geometry::ParallelChannel {
            a: new_a,
            b: new_b,
            c: new_c,
        }),
    ) = (original.geometry(), result.geometry_mut())
    else {
        return;
    };
    let upright =
        |from: Anchor, to: Anchor| (proj.x(to.time_ms) - proj.x(from.time_ms)).abs() < 1e-3;
    let on_bars = !upright(*a, *b) && !upright(*new_a, *new_b);
    let at = |anchor: Anchor| proj.place(anchor, on_bars);
    let (pa, pb, pc) = (at(*a), at(*b), at(*c));
    if (pb.x - pa.x).abs() < 1e-3 {
        // A vertical first edge has no price distance; the generic edit stands.
        return;
    }
    let offset = lines::channel_offset(pa, pb, pc).y;
    let (edge_a, edge_b) = (at(*new_a), at(*new_b));
    let offset = match part {
        Part::Anchor(2) => offset + (now.y - press.y),
        Part::Anchor(0 | 1) => offset,
        _ => return,
    };
    if let Some(y) = lines::y_at(edge_a, edge_b, pc.x) {
        *new_c = Anchor {
            time_ms: c.time_ms,
            price: proj.scale.price(y + offset),
        };
    }
}

/// The vertices of an editable polyline-like shape.
fn vertices_mut(drawing: &mut Drawing) -> Option<(&mut Vec<Anchor>, usize)> {
    match drawing {
        Drawing::Shape {
            geometry: Geometry::Path { points },
            ..
        } => Some((points, 2)),
        Drawing::Shape {
            geometry: Geometry::Polyline { points, closed },
            ..
        } => {
            let minimum = if *closed { 3 } else { 2 };
            Some((points, minimum))
        }
        _ => None,
    }
}

/// `drawing` with a vertex added after vertex `segment` (the segment's start), at `at`.
/// `None` when the drawing has no vertices to add to, or is at its size limit.
pub(super) fn with_inserted_vertex(
    drawing: &Drawing,
    segment: usize,
    at: Anchor,
) -> Option<Drawing> {
    let mut result = drawing.clone();
    let (points, _) = vertices_mut(&mut result)?;
    if points.len() >= crate::model::MAX_POINTS || segment >= points.len() {
        return None;
    }
    points.insert(segment + 1, at);
    Some(result)
}

/// `drawing` without vertex `index`; `None` when that would leave too few for the shape.
pub(super) fn without_vertex(drawing: &Drawing, index: usize) -> Option<Drawing> {
    let mut result = drawing.clone();
    let (points, minimum) = vertices_mut(&mut result)?;
    if points.len() <= minimum || index >= points.len() {
        return None;
    }
    points.remove(index);
    Some(result)
}

/// A copy of `drawing` under `id`, moved by [`DUPLICATE_OFFSET`] on screen, and at least a bar
/// across (a vertical line has nowhere else to go), so it does not sit
/// exactly on the original, and unlocked.
pub(super) fn duplicate(drawing: &Drawing, id: u64, proj: &Projection) -> Drawing {
    let mut copy = drawing.clone().with_id(id);
    let mut offset = DUPLICATE_OFFSET;
    if !pinned(&copy) {
        offset.x = (offset.x / proj.slot_width).round().max(1.0) * proj.slot_width;
    }
    translate(&mut copy, offset, proj);
    copy.set_locked(false);
    copy
}

/// `moved`, under Shift kept to the axis the pointer has travelled further along (`drag`, its
/// whole travel in px) and, as on TradingView, taken afresh every frame: a drag that swings past
/// the diagonal changes axis.
fn held_to_axis(moved: Vec2, drag: Vec2, shift: bool) -> Vec2 {
    match (shift, drag.x.abs() > drag.y.abs()) {
        (false, _) => moved,
        (true, true) => vec2(moved.x, 0.0),
        (true, false) => vec2(0.0, moved.y),
    }
}

/// Under Shift, where an end of a line-like drawing's baseline goes when it is dragged to `now`:
/// held on a multiple of 45 degrees around its other end, as when it was placed. `None` for the
/// anchors past the baseline (a channel's width), and for the tools Shift does not hold at an
/// angle.
fn shift_held(original: &Drawing, index: usize, now: Pos2, proj: &Projection) -> Option<Anchor> {
    let tool = original.tool().filter(|tool| super::snaps_angle(*tool))?;
    if index > 1 {
        return None;
    }
    let from = proj.point(*original.anchors().get(1 - index)?);
    let point = super::constrained(tool, Some(from), now, true, proj);
    Some(proj.bar_anchor(point, MagnetMode::Off).0)
}
