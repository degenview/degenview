//! The geometry a tool makes of the anchors placed with it.

use super::{Anchor, AnnotationKind, ArrowDirection, Geometry, LeaderKind, PitchforkVariant};
use crate::model::annotation::table::TableData;
use crate::model::drawings::MAX_POINTS;
use crate::model::drawings::tool::Tool;
use crate::model::fib::FibKind;
use crate::model::fib::gann::GannKind;
use crate::model::forecast::measure::MeasureKind;
use crate::model::forecast::position::Side;
use crate::model::pattern::PatternKind;
use crate::model::pattern::cycle::CycleKind;
use crate::model::pattern::elliott::WaveKind;

/// The anchor `d` of a disjoint channel built from three clicks: its second edge as long as its
/// first, ending at the matching time. The price is not read.
fn disjoint_end(a: Anchor, b: Anchor, c: Anchor) -> Anchor {
    Anchor {
        time_ms: c
            .time_ms
            .saturating_add(b.time_ms.saturating_sub(a.time_ms)),
        price: c.price + (b.price - a.price),
    }
}

/// How far a position's target and stop are from its entry, as a fraction of the price, when only the
/// entry is known (the layer sizes a new one from what is on screen instead).
const DEFAULT_TARGET: f64 = 0.04;
const DEFAULT_STOP: f64 = 0.02;
/// How wide a position is, in milliseconds, when only the entry is known.
const DEFAULT_WIDTH_MS: i64 = 24 * 60 * 60 * 1000;

impl Geometry {
    /// A position of `side` at `entry` with a target and a stop at the default distances and the
    /// default width: for a preview and for a position made from its entry alone.
    pub fn default_position(side: Side, entry: Anchor) -> Self {
        let unit = (entry.price.abs() * DEFAULT_TARGET).max(f64::MIN_POSITIVE);
        let (target, stop) = (
            entry.price + side.sign() * unit,
            entry.price - side.sign() * unit * (DEFAULT_STOP / DEFAULT_TARGET),
        );
        let time_ms = entry.time_ms.saturating_add(DEFAULT_WIDTH_MS);
        Self::Position {
            side,
            entry,
            target: Anchor {
                time_ms,
                price: target,
            },
            stop: Anchor {
                time_ms,
                price: stop,
            },
        }
    }

    /// The seed of a ghost feed that starts at `start`: the same start always draws the same
    /// candles. (The dialog can change the seed to draw another run.)
    pub fn ghost_seed(start: Anchor) -> u64 {
        (start.time_ms as u64)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .rotate_left(17)
            ^ start.price.to_bits()
    }

    /// What `tool` would draw if the pointer sat on the last of `anchors` now: the anchors
    /// placed so far plus the one following the pointer, with any still missing filled in so
    /// the preview is already a recognisable shape (a curve starts out straight, a triangle as a
    /// line). Never rejected for being degenerate, because a preview may be; `None` only for a
    /// tool that draws no geometry or for no anchors.
    pub fn preview(tool: Tool, anchors: &[Anchor]) -> Option<Self> {
        let last = *anchors.last()?;
        if !anchors.iter().all(Anchor::is_finite) {
            return None;
        }
        let first = anchors[0];
        let at = |index: usize| anchors.get(index).copied().unwrap_or(last);
        let mid = |a: Anchor, b: Anchor| Anchor {
            time_ms: a.time_ms + (b.time_ms - a.time_ms) / 2,
            price: (a.price + b.price) / 2.0,
        };
        let along = |a: Anchor, b: Anchor, t: f64| Anchor {
            time_ms: a.time_ms + ((b.time_ms - a.time_ms) as f64 * t) as i64,
            price: a.price + (b.price - a.price) * t,
        };
        Some(match tool {
            Tool::Highlighter => Self::Highlighter {
                points: anchors.to_vec(),
                smooth: false,
            },
            Tool::ArrowMarker => Self::ArrowMarker { a: first, b: last },
            Tool::Arrow => Self::Arrow { a: first, b: last },
            Tool::ArrowMarkUp => Self::ArrowMark {
                at: last,
                direction: ArrowDirection::Up,
            },
            Tool::ArrowMarkDown => Self::ArrowMark {
                at: last,
                direction: ArrowDirection::Down,
            },
            Tool::Rectangle => Self::Rectangle { a: first, b: last },
            Tool::RotatedRectangle => Self::RotatedRectangle {
                a: first,
                b: at(1),
                width: last,
            },
            Tool::Path => Self::Path {
                points: anchors.to_vec(),
            },
            Tool::Polyline => Self::Polyline {
                points: anchors.to_vec(),
                closed: false,
            },
            Tool::Circle => Self::Circle {
                center: first,
                edge: last,
            },
            Tool::Ellipse => Self::Ellipse { a: first, b: last },
            Tool::Triangle => Self::Triangle {
                points: [first, at(1), at(2)],
            },
            Tool::Arc => Self::Arc {
                start: first,
                end: at(1),
                through: last,
            },
            Tool::Curve => {
                if anchors.len() >= 3 {
                    Self::Curve {
                        a: first,
                        b: anchors[1],
                        control: last,
                    }
                } else {
                    // Straight until the control is placed.
                    Self::Curve {
                        a: first,
                        b: last,
                        control: mid(first, last),
                    }
                }
            }
            Tool::DoubleCurve => match anchors.len() {
                0..=2 => Self::DoubleCurve {
                    a: first,
                    b: last,
                    c1: along(first, last, 1.0 / 3.0),
                    c2: along(first, last, 2.0 / 3.0),
                },
                3 => Self::DoubleCurve {
                    a: first,
                    b: anchors[1],
                    c1: last,
                    c2: last,
                },
                _ => Self::DoubleCurve {
                    a: first,
                    b: anchors[1],
                    c1: anchors[2],
                    c2: last,
                },
            },
            Tool::TrendLine => Self::TrendLine { a: first, b: last },
            Tool::Ray => Self::Ray { a: first, b: last },
            Tool::InfoLine => Self::InfoLine { a: first, b: last },
            Tool::ExtendedLine => Self::ExtendedLine { a: first, b: last },
            Tool::TrendAngle => Self::TrendAngle { a: first, b: last },
            Tool::HorizontalLine => Self::HorizontalLine { at: last },
            Tool::HorizontalRay => Self::HorizontalRay { at: last },
            Tool::VerticalLine => Self::VerticalLine { at: last },
            Tool::Crossline => Self::Crossline { at: last },
            // The first edge follows the pointer until it is placed; then the pointer pulls the
            // second edge out beside it.
            Tool::ParallelChannel => Self::ParallelChannel {
                a: first,
                b: at(1),
                c: last,
            },
            Tool::FlatChannel => {
                let (a, b) = (first, at(1));
                Self::FlatChannel {
                    a,
                    b,
                    c: Anchor {
                        time_ms: mid(a, b).time_ms,
                        price: last.price,
                    },
                }
            }
            Tool::DisjointChannel => {
                let (a, b) = (first, at(1));
                let c = if anchors.len() >= 3 { last } else { a };
                Self::DisjointChannel {
                    a,
                    b,
                    c,
                    d: disjoint_end(a, b, c),
                }
            }
            Tool::RegressionTrend => Self::Regression { a: first, b: last },
            Tool::Pitchfork
            | Tool::SchiffPitchfork
            | Tool::ModifiedSchiffPitchfork
            | Tool::InsidePitchfork => Self::Pitchfork {
                variant: PitchforkVariant::of_tool(tool)?,
                p1: first,
                p2: at(1),
                p3: last,
            },
            Tool::Table => Self::Table(TableData::new(last)),
            Tool::Note | Tool::PriceNote | Tool::Callout => Self::Leader {
                kind: LeaderKind::of_tool(tool)?,
                at: first,
                label: last,
            },
            Tool::Signpost => Self::Signpost {
                anchor: first,
                label: Anchor {
                    time_ms: first.time_ms,
                    price: last.price,
                },
            },
            Tool::Text | Tool::Comment | Tool::PriceLabel | Tool::FlagMark | Tool::Pin => {
                Self::Annotation {
                    kind: AnnotationKind::of_tool(tool)?,
                    at: last,
                }
            }
            // The pivots placed so far, then the pointer for every one still to come, so the
            // preview is already the whole shape: it moves with the pointer and settles as each
            // pivot is placed.
            Tool::FibRetracement
            | Tool::FibExtension
            | Tool::FibChannel
            | Tool::FibTimeZone
            | Tool::FibSpeedFan
            | Tool::FibTrendTime
            | Tool::FibCircles
            | Tool::FibSpiral
            | Tool::FibSpeedArcs
            | Tool::FibWedge
            | Tool::Pitchfan => {
                let kind = FibKind::of_tool(tool)?;
                Self::Fib {
                    kind,
                    points: (0..kind.points()).map(at).collect(),
                }
            }
            Tool::GannBox | Tool::GannSquareFixed | Tool::GannSquare | Tool::GannFan => {
                let kind = GannKind::of_tool(tool)?;
                Self::Gann {
                    kind,
                    points: (0..kind.points()).map(at).collect(),
                }
            }
            Tool::XabcdPattern
            | Tool::CypherPattern
            | Tool::HeadAndShoulders
            | Tool::AbcdPattern
            | Tool::TrianglePattern
            | Tool::ThreeDrivesPattern => {
                let kind = PatternKind::of_tool(tool)?;
                Self::Pattern {
                    kind,
                    points: (0..kind.points()).map(at).collect(),
                }
            }
            Tool::ElliottImpulse
            | Tool::ElliottCorrection
            | Tool::ElliottTriangle
            | Tool::ElliottDoubleCombo
            | Tool::ElliottTripleCombo => {
                let kind = WaveKind::of_tool(tool)?;
                Self::Wave {
                    kind,
                    points: (0..kind.points()).map(at).collect(),
                }
            }
            Tool::CyclicLines | Tool::TimeCycles | Tool::SineLine => {
                let mut cycle = Self::Cycle {
                    kind: CycleKind::of_tool(tool)?,
                    a: first,
                    b: last,
                };
                cycle.align_followers();
                cycle
            }
            // The layer sizes a position from the view; this is its entry alone.
            Tool::LongPosition => Self::default_position(Side::Long, last),
            Tool::ShortPosition => Self::default_position(Side::Short, last),
            Tool::PositionForecast => Self::Forecast {
                source: first,
                target: last,
            },
            Tool::GhostFeed => Self::Ghost {
                start: first,
                end: last,
                seed: Self::ghost_seed(first),
            },
            Tool::Sector => Self::Sector {
                center: first,
                radius: at(1),
                tip: last,
            },
            Tool::AnchoredVwap => Self::Vwap { at: last },
            Tool::FixedRangeVolumeProfile => Self::FixedProfile { a: first, b: last },
            Tool::AnchoredVolumeProfile => Self::AnchoredProfile { at: last },
            Tool::PriceRange | Tool::DateRange | Tool::DateAndPriceRange => Self::Measure {
                kind: MeasureKind::of_tool(tool)?,
                a: first,
                b: last,
            },
            // A picture has to be chosen before it can be shown, and a bars pattern copies the bars
            // the chart has, which a geometry alone does not hold: the layer previews them.
            Tool::Cursor
            | Tool::Brush
            | Tool::Ruler
            | Tool::Image
            | Tool::Post
            | Tool::BarsPattern => {
                return None;
            }
        })
    }

    /// The geometry `tool` draws through `anchors`, or `None` when they do not fit it (wrong
    /// count, not finite, or a shape with no extent such as a rectangle of one point).
    pub fn from_anchors(tool: Tool, anchors: &[Anchor]) -> Option<Self> {
        if anchors.len() > MAX_POINTS || !anchors.iter().all(Anchor::is_finite) {
            return None;
        }
        let geometry = match (tool, anchors) {
            (Tool::Highlighter, points) if !points.is_empty() => Self::Highlighter {
                points: points.to_vec(),
                smooth: false,
            },
            (Tool::ArrowMarker, [a, b]) if a != b => Self::ArrowMarker { a: *a, b: *b },
            (Tool::Arrow, [a, b]) if a != b => Self::Arrow { a: *a, b: *b },
            (Tool::ArrowMarkUp, [at]) => Self::ArrowMark {
                at: *at,
                direction: ArrowDirection::Up,
            },
            (Tool::ArrowMarkDown, [at]) => Self::ArrowMark {
                at: *at,
                direction: ArrowDirection::Down,
            },
            (Tool::Rectangle, [a, b]) if a != b => Self::Rectangle { a: *a, b: *b },
            (Tool::RotatedRectangle, [a, b, width]) if a != b => Self::RotatedRectangle {
                a: *a,
                b: *b,
                width: *width,
            },
            (Tool::Path, points) if points.len() >= 2 => Self::Path {
                points: points.to_vec(),
            },
            (Tool::Polyline, points) if points.len() >= 2 => Self::Polyline {
                points: points.to_vec(),
                closed: false,
            },
            (Tool::Circle, [center, edge]) if center != edge => Self::Circle {
                center: *center,
                edge: *edge,
            },
            (Tool::Ellipse, [a, b]) if a != b => Self::Ellipse { a: *a, b: *b },
            (Tool::Triangle, [a, b, c]) => Self::Triangle {
                points: [*a, *b, *c],
            },
            (Tool::Arc, [start, end, through]) if start != end => Self::Arc {
                start: *start,
                end: *end,
                through: *through,
            },
            (Tool::Curve, [a, b, control]) if a != b => Self::Curve {
                a: *a,
                b: *b,
                control: *control,
            },
            (Tool::DoubleCurve, [a, b, c1, c2]) if a != b => Self::DoubleCurve {
                a: *a,
                b: *b,
                c1: *c1,
                c2: *c2,
            },
            (Tool::TrendLine, [a, b]) if a != b => Self::TrendLine { a: *a, b: *b },
            (Tool::Ray, [a, b]) if a != b => Self::Ray { a: *a, b: *b },
            (Tool::InfoLine, [a, b]) if a != b => Self::InfoLine { a: *a, b: *b },
            (Tool::ExtendedLine, [a, b]) if a != b => Self::ExtendedLine { a: *a, b: *b },
            (Tool::TrendAngle, [a, b]) if a != b => Self::TrendAngle { a: *a, b: *b },
            (Tool::HorizontalLine, [at]) => Self::HorizontalLine { at: *at },
            (Tool::HorizontalRay, [at]) => Self::HorizontalRay { at: *at },
            (Tool::VerticalLine, [at]) => Self::VerticalLine { at: *at },
            (Tool::Crossline, [at]) => Self::Crossline { at: *at },
            (tool, [at, label]) if at != label && LeaderKind::of_tool(tool).is_some() => {
                Self::Leader {
                    kind: LeaderKind::of_tool(tool)?,
                    at: *at,
                    label: *label,
                }
            }
            // The plate is straight above or below the anchor, never on it.
            (Tool::Signpost, [anchor, label]) if anchor.price != label.price => Self::Signpost {
                anchor: *anchor,
                label: Anchor {
                    time_ms: anchor.time_ms,
                    price: label.price,
                },
            },
            (Tool::Table, [at]) => Self::Table(TableData::new(*at)),
            (tool, [at]) if AnnotationKind::of_tool(tool).is_some() => Self::Annotation {
                kind: AnnotationKind::of_tool(tool)?,
                at: *at,
            },
            (Tool::ParallelChannel, [a, b, c]) if a != b => Self::ParallelChannel {
                a: *a,
                b: *b,
                c: *c,
            },
            // A regression needs two different bars to fit a line through.
            (Tool::RegressionTrend, [a, b]) if a.time_ms != b.time_ms => {
                Self::Regression { a: *a, b: *b }
            }
            (Tool::FlatChannel, [a, b, c]) if a != b => Self::FlatChannel {
                a: *a,
                b: *b,
                c: Anchor {
                    time_ms: a.time_ms / 2 + b.time_ms / 2 + (a.time_ms % 2 + b.time_ms % 2) / 2,
                    price: c.price,
                },
            },
            (Tool::DisjointChannel, [a, b, c]) if a != b => Self::DisjointChannel {
                a: *a,
                b: *b,
                c: *c,
                d: disjoint_end(*a, *b, *c),
            },
            // A Fibonacci drawing needs all its anchors, and not every one on the same point.
            (tool, points)
                if FibKind::of_tool(tool).is_some_and(|kind| kind.points() == points.len())
                    && points.windows(2).any(|pair| pair[0] != pair[1]) =>
            {
                Self::Fib {
                    kind: FibKind::of_tool(tool)?,
                    points: points.to_vec(),
                }
            }
            // A Gann drawing needs both its anchors, and not on one point.
            (tool, [a, b]) if GannKind::of_tool(tool).is_some() && a != b => Self::Gann {
                kind: GannKind::of_tool(tool)?,
                points: vec![*a, *b],
            },
            // A pattern needs all its pivots, and not every one on the same point.
            (tool, points)
                if PatternKind::of_tool(tool).is_some_and(|kind| kind.points() == points.len())
                    && points.windows(2).any(|pair| pair[0] != pair[1]) =>
            {
                Self::Pattern {
                    kind: PatternKind::of_tool(tool)?,
                    points: points.to_vec(),
                }
            }
            (tool, points)
                if WaveKind::of_tool(tool).is_some_and(|kind| kind.points() == points.len())
                    && points.windows(2).any(|pair| pair[0] != pair[1]) =>
            {
                Self::Wave {
                    kind: WaveKind::of_tool(tool)?,
                    points: points.to_vec(),
                }
            }
            (Tool::LongPosition, [entry]) => Self::default_position(Side::Long, *entry),
            (Tool::ShortPosition, [entry]) => Self::default_position(Side::Short, *entry),
            (Tool::LongPosition | Tool::ShortPosition, [entry, target, stop]) => {
                let side = if tool == Tool::LongPosition {
                    Side::Long
                } else {
                    Side::Short
                };
                Self::Position {
                    side,
                    entry: *entry,
                    target: *target,
                    // The stop is under the target.
                    stop: Anchor {
                        time_ms: target.time_ms,
                        price: stop.price,
                    },
                }
            }
            (Tool::PositionForecast, [source, target]) if source != target => Self::Forecast {
                source: *source,
                target: *target,
            },
            (Tool::GhostFeed, [start, end]) if start != end => Self::Ghost {
                start: *start,
                end: *end,
                seed: Self::ghost_seed(*start),
            },
            (Tool::Sector, [center, radius, tip]) if center != radius => Self::Sector {
                center: *center,
                radius: *radius,
                tip: *tip,
            },
            (Tool::AnchoredVwap, [at]) => Self::Vwap { at: *at },
            (Tool::AnchoredVolumeProfile, [at]) => Self::AnchoredProfile { at: *at },
            // A profile of a range needs a range: two different times.
            (Tool::FixedRangeVolumeProfile, [a, b]) if a.time_ms != b.time_ms => {
                Self::FixedProfile { a: *a, b: *b }
            }
            (Tool::PriceRange | Tool::DateRange | Tool::DateAndPriceRange, [a, b]) if a != b => {
                Self::Measure {
                    kind: MeasureKind::of_tool(tool)?,
                    a: *a,
                    b: *b,
                }
            }
            // A cycle's period is the distance in time between its anchors.
            (tool, [a, b]) if CycleKind::of_tool(tool).is_some() && a.time_ms != b.time_ms => {
                let mut cycle = Self::Cycle {
                    kind: CycleKind::of_tool(tool)?,
                    a: *a,
                    b: *b,
                };
                cycle.align_followers();
                cycle
            }
            (tool, [p1, p2, p3]) if p1 != p2 && PitchforkVariant::of_tool(tool).is_some() => {
                Self::Pitchfork {
                    variant: PitchforkVariant::of_tool(tool)?,
                    p1: *p1,
                    p2: *p2,
                    p3: *p3,
                }
            }
            _ => return None,
        };
        Some(geometry)
    }
}
