//! The brushes, arrows and shapes.

use super::ToolGroup::{Arrows, Brushes, Shapes};
use super::look::{FILL_ALPHA, GREEN, ORANGE, PURPLE, RED, TURQUOISE, filled, tinted};
use super::spec::Placement::{Freehand, Open, Points, Single};
use super::spec::{Caps, Needs, ToolSpec, outline};
use crate::i18n::tr;
use crate::model::chart::kind::LineDash;
use crate::model::drawings::style::{BLUE, DrawingStyle, LineEnd};
use crate::model::drawings::{Anchor, ArrowDirection, Geometry};

const SHAPE: Caps = Caps::LINE.with(Caps::FILL);

/// A line with a head at its end.
fn headed() -> DrawingStyle {
    let mut style = tinted(BLUE);
    style.head_end = LineEnd::Arrow;
    style
}

/// It keeps the orange it has always had.
pub(super) const BRUSH: ToolSpec = ToolSpec::new(
    || tr!("Brush"),
    Brushes,
    Freehand,
    Caps::STROKE,
    || tinted([255, 159, 10, 255]),
    None,
);

pub(super) const HIGHLIGHTER: ToolSpec = ToolSpec::new(
    || tr!("Highlighter"),
    Brushes,
    Freehand,
    Caps::STROKE,
    || {
        let mut style = tinted([RED[0], RED[1], RED[2], FILL_ALPHA]);
        style.stroke.width = 20.0;
        style
    },
    outline(Needs::Anchors, |placed| Geometry::Highlighter {
        points: placed.all(),
        smooth: false,
    }),
);

pub(super) const ARROW_MARKER: ToolSpec = ToolSpec::new(
    || tr!("Arrow marker"),
    Arrows,
    Points(2),
    Caps::STROKE.with(Caps::TEXT),
    || {
        let mut style = tinted([30, 83, 229, 255]);
        style.text.size = 16.0;
        style.text.bold = true;
        style
    },
    outline(Needs::Extent, |placed| Geometry::ArrowMarker {
        a: placed.first(),
        b: placed.last,
    }),
);

pub(super) const ARROW: ToolSpec = ToolSpec::new(
    || tr!("Arrow"),
    Arrows,
    Points(2),
    Caps::LINE
        .with(Caps::ENDS)
        .with(Caps::MIDDLE_POINT)
        .with(Caps::PRICE_LABELS)
        .with(Caps::STATS)
        .with(Caps::TEXT),
    headed,
    outline(Needs::Extent, |placed| Geometry::Arrow {
        a: placed.first(),
        b: placed.last,
    }),
);

pub(super) const ARROW_MARK_UP: ToolSpec = ToolSpec::new(
    || tr!("Arrow mark up"),
    Arrows,
    Single,
    Caps::COLOR.with(Caps::TEXT),
    || tinted(GREEN),
    outline(Needs::Anchors, |placed| Geometry::ArrowMark {
        at: placed.last,
        direction: ArrowDirection::Up,
    }),
);

pub(super) const ARROW_MARK_DOWN: ToolSpec = ToolSpec::new(
    || tr!("Arrow mark down"),
    Arrows,
    Single,
    Caps::COLOR.with(Caps::TEXT),
    || tinted([204, 47, 60, 255]),
    outline(Needs::Anchors, |placed| Geometry::ArrowMark {
        at: placed.last,
        direction: ArrowDirection::Down,
    }),
);

pub(super) const RECTANGLE: ToolSpec = ToolSpec::new(
    || tr!("Rectangle"),
    Shapes,
    Points(2),
    SHAPE
        .with(Caps::TEXT)
        .with(Caps::EXTEND)
        .with(Caps::MIDDLE_LINE),
    || {
        let mut style = filled([156, 39, 176, 255]);
        style.middle_line.dash = LineDash::Dashed;
        style
    },
    outline(Needs::Extent, |placed| Geometry::Rectangle {
        a: placed.first(),
        b: placed.last,
    }),
);

pub(super) const ROTATED_RECTANGLE: ToolSpec = ToolSpec::new(
    || tr!("Rotated rectangle"),
    Shapes,
    Points(3),
    SHAPE,
    || filled([76, 175, 80, 255]),
    outline(Needs::Extent, |placed| Geometry::RotatedRectangle {
        a: placed.first(),
        b: placed.at(1),
        width: placed.last,
    }),
);

pub(super) const PATH: ToolSpec = ToolSpec::new(
    || tr!("Path"),
    Shapes,
    Open { closable: false },
    Caps::LINE.with(Caps::ENDS),
    headed,
    outline(Needs::Anchors, |placed| Geometry::Path {
        points: placed.all(),
    }),
);

pub(super) const CIRCLE: ToolSpec = ToolSpec::new(
    || tr!("Circle"),
    Shapes,
    Points(2),
    SHAPE.with(Caps::TEXT),
    || filled(ORANGE),
    outline(Needs::Extent, |placed| Geometry::Circle {
        center: placed.first(),
        edge: placed.last,
    }),
);

pub(super) const ELLIPSE: ToolSpec = ToolSpec::new(
    || tr!("Ellipse"),
    Shapes,
    Points(2),
    SHAPE.with(Caps::TEXT),
    || filled(RED),
    outline(Needs::Extent, |placed| Geometry::Ellipse {
        a: placed.first(),
        b: placed.last,
    }),
);

pub(super) const POLYLINE: ToolSpec = ToolSpec::new(
    || tr!("Polyline"),
    Shapes,
    Open { closable: true },
    SHAPE,
    || filled(TURQUOISE),
    outline(Needs::Anchors, |placed| Geometry::Polyline {
        points: placed.all(),
        closed: false,
    }),
);

pub(super) const TRIANGLE: ToolSpec = ToolSpec::new(
    || tr!("Triangle"),
    Shapes,
    Points(3),
    SHAPE,
    || filled(GREEN),
    outline(Needs::Anchors, |placed| Geometry::Triangle {
        points: [placed.first(), placed.at(1), placed.at(2)],
    }),
);

pub(super) const ARC: ToolSpec = ToolSpec::new(
    || tr!("Arc"),
    Shapes,
    Points(3),
    SHAPE,
    || filled([233, 30, 99, 255]),
    outline(Needs::Extent, |placed| Geometry::Arc {
        start: placed.first(),
        end: placed.at(1),
        through: placed.last,
    }),
);

/// Straight until its control is placed.
pub(super) const CURVE: ToolSpec = ToolSpec::new(
    || tr!("Curve"),
    Shapes,
    Points(3),
    SHAPE.with(Caps::ENDS).with(Caps::EXTEND),
    || tinted(BLUE),
    outline(Needs::Extent, |placed| {
        let (a, b) = (placed.first(), placed.at(1));
        let control = if placed.count() >= 3 {
            placed.last
        } else {
            Anchor {
                time_ms: a.time_ms + (b.time_ms - a.time_ms) / 2,
                price: (a.price + b.price) / 2.0,
            }
        };
        Geometry::Curve { a, b, control }
    }),
);

/// Straight until its controls are placed, one after the other.
pub(super) const DOUBLE_CURVE: ToolSpec = ToolSpec::new(
    || tr!("Double curve"),
    Shapes,
    Points(4),
    SHAPE.with(Caps::ENDS).with(Caps::EXTEND),
    || tinted(PURPLE),
    outline(Needs::Extent, |placed| {
        let (a, b) = (placed.first(), placed.at(1));
        let along = |t: f64| Anchor {
            time_ms: a.time_ms + ((b.time_ms - a.time_ms) as f64 * t) as i64,
            price: a.price + (b.price - a.price) * t,
        };
        let (c1, c2) = if placed.count() >= 3 {
            (placed.at(2), placed.last)
        } else {
            (along(1.0 / 3.0), along(2.0 / 3.0))
        };
        Geometry::DoubleCurve { a, b, c1, c2 }
    }),
);
