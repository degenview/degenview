//! The shape of a drawing and the anchors that define it.

mod kind;
mod place;
mod rules;
#[cfg(test)]
mod tests;

pub use kind::{AnnotationKind, ArrowDirection, LeaderKind, PitchforkVariant};

use crate::model::annotation::image_content::ImageData;
use crate::model::annotation::link_card::LinkCard;
use crate::model::annotation::table::TableData;
use crate::model::drawings::tool::Tool;
use crate::model::fib::FibKind;
use crate::model::fib::gann::GannKind;
use crate::model::forecast::measure::MeasureKind;
use crate::model::forecast::position::Side;
use crate::model::pattern::PatternKind;
use crate::model::pattern::bars::BarsPattern;
use crate::model::pattern::cycle::CycleKind;
use crate::model::pattern::elliott::WaveKind;
use serde::{Deserialize, Serialize};

/// One end of a hand-drawn line, pinned to data rather than pixels: continuous
/// time plus price, so a drawing survives zoom, scroll, and timeframe switches.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct Anchor {
    pub time_ms: i64,
    pub price: f64,
}

impl Anchor {
    pub fn is_finite(&self) -> bool {
        self.price.is_finite()
    }
}

/// The shape of a drawing: only the anchors that define it, never derived corners, so a shape
/// cannot drift into something its tool could not have drawn.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Geometry {
    Highlighter {
        points: Vec<Anchor>,
        /// See [`Drawing::Brush`](super::Drawing::Brush)'s.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        smooth: bool,
    },
    /// A thick filled arrow from `a` to `b`.
    ArrowMarker {
        a: Anchor,
        b: Anchor,
    },
    /// A line from `a` to `b` with optional heads, labels and statistics.
    Arrow {
        a: Anchor,
        b: Anchor,
    },
    /// A fixed-size up or down arrow pinned at one anchor.
    ArrowMark {
        at: Anchor,
        direction: ArrowDirection,
    },
    /// Opposite corners of an axis-aligned rectangle.
    Rectangle {
        a: Anchor,
        b: Anchor,
    },
    /// `a`→`b` is one edge; `width` is a point that sets the perpendicular extent. The other
    /// two corners are derived from them.
    RotatedRectangle {
        a: Anchor,
        b: Anchor,
        width: Anchor,
    },
    Path {
        points: Vec<Anchor>,
    },
    Polyline {
        points: Vec<Anchor>,
        closed: bool,
    },
    /// The centre and a point on the circumference: the radius is the on-screen distance
    /// between them, so the circle stays round whatever the axis scales.
    Circle {
        center: Anchor,
        edge: Anchor,
    },
    /// Opposite corners of the ellipse's bounding box.
    Ellipse {
        a: Anchor,
        b: Anchor,
    },
    Triangle {
        points: [Anchor; 3],
    },
    /// The circular arc from `start` to `end` that passes through `through`.
    Arc {
        start: Anchor,
        end: Anchor,
        through: Anchor,
    },
    /// A quadratic Bézier from `a` to `b` pulled towards `control`.
    Curve {
        a: Anchor,
        b: Anchor,
        control: Anchor,
    },
    /// A cubic Bézier from `a` to `b` with two independent controls.
    DoubleCurve {
        a: Anchor,
        b: Anchor,
        c1: Anchor,
        c2: Anchor,
    },
    /// The segment from `a` to `b`, continued past either end by the style's extension.
    TrendLine {
        a: Anchor,
        b: Anchor,
    },
    /// From `a`, through `b` and on beyond it.
    Ray {
        a: Anchor,
        b: Anchor,
    },
    /// A trend line with a statistics box.
    InfoLine {
        a: Anchor,
        b: Anchor,
    },
    /// Through `a` and `b`, without end in either direction.
    ExtendedLine {
        a: Anchor,
        b: Anchor,
    },
    /// A trend line with its angle to the horizontal.
    TrendAngle {
        a: Anchor,
        b: Anchor,
    },
    /// A line across the whole plot at one price; its time is where the handle was left.
    HorizontalLine {
        at: Anchor,
    },
    /// From `at` to the right edge of the plot, at its price.
    HorizontalRay {
        at: Anchor,
    },
    /// A line from the top to the bottom of the plot at one time; its price is where the
    /// handle was left.
    VerticalLine {
        at: Anchor,
    },
    /// A horizontal and a vertical line through one point.
    Crossline {
        at: Anchor,
    },
    /// `a`→`b` is the first edge; the second runs through `c` parallel to it.
    ParallelChannel {
        a: Anchor,
        b: Anchor,
        c: Anchor,
    },
    /// Least squares through the bars from `a` to `b`. Only the times are read: the prices
    /// are where the handles were left, and the line is fitted to the bars.
    Regression {
        a: Anchor,
        b: Anchor,
    },
    /// `a`→`b` is a sloped edge; the other is level at `c`'s price and spans the same times.
    /// `c`'s time is kept at the middle of `a` and `b`.
    FlatChannel {
        a: Anchor,
        b: Anchor,
        c: Anchor,
    },
    /// Two parallel edges that need not share their times: `a`→`b`, and one through `c`
    /// ending at `d`'s time. `d`'s price is not read; the edge ends where it meets that time.
    DisjointChannel {
        a: Anchor,
        b: Anchor,
        c: Anchor,
        d: Anchor,
    },
    /// Three pivots; the variant says where the median starts and ends.
    Pitchfork {
        variant: PitchforkVariant,
        p1: Anchor,
        p2: Anchor,
        p3: Anchor,
    },
    /// A text or note tool on one anchor.
    Annotation {
        kind: AnnotationKind,
        at: Anchor,
    },
    /// A label pointing at `at`; `label` is where its box is centred.
    Leader {
        kind: LeaderKind,
        at: Anchor,
        label: Anchor,
    },
    /// An event marker at `anchor` with its plate straight above or below it: `label` is the
    /// plate's centre, always on the anchor's bar, so its time is not read.
    Signpost {
        anchor: Anchor,
        label: Anchor,
    },
    /// A grid of text cells, at a chart point or pinned to the screen.
    Table(TableData),
    /// A stored picture between two corners.
    Image(ImageData),
    /// A link to an X post, drawn as a card whose top-left corner is at `anchor`: the post's own
    /// time when that bar was on screen where it was placed, else where it was placed.
    Card {
        anchor: Anchor,
        card: LinkCard,
    },
    /// A Fibonacci drawing through its anchors: exactly `kind.points()` of them, in placement order.
    Fib {
        kind: FibKind,
        points: Vec<Anchor>,
    },
    /// A Gann drawing through its two anchors: the corners of its box, or a fan's origin and the
    /// point its 1x1 angle passes through.
    Gann {
        kind: GannKind,
        points: Vec<Anchor>,
    },
    /// A chart pattern through its pivots: exactly `kind.points()` of them, in placement order.
    Pattern {
        kind: PatternKind,
        points: Vec<Anchor>,
    },
    /// An Elliott wave through its pivots: the start of the first wave, then the end of each.
    Wave {
        kind: WaveKind,
        points: Vec<Anchor>,
    },
    /// A cycle set by two anchors, whose distance in bars is its period.
    Cycle {
        kind: CycleKind,
        a: Anchor,
        b: Anchor,
    },
    /// A hypothetical trade: its entry, its target and its stop. The target's and the stop's times
    /// are the drawing's right edge, so they are always the same.
    Position {
        side: Side,
        entry: Anchor,
        target: Anchor,
        stop: Anchor,
    },
    /// An entry (`source`) and an exit (`target`) for a trade, and the time between them.
    Forecast {
        source: Anchor,
        target: Anchor,
    },
    /// A run of the chart's own bars, copied and set down.
    Bars(BarsPattern),
    /// Hypothetical candles from `start` to `end`, made from `seed` alone.
    Ghost {
        start: Anchor,
        end: Anchor,
        seed: u64,
    },
    /// The wedge of a circle: `radius` sets its centre-to-edge distance and where it starts, `tip`
    /// where it ends.
    Sector {
        center: Anchor,
        radius: Anchor,
        tip: Anchor,
    },
    /// The VWAP from `at`'s bar to the latest. Only the time is read.
    Vwap {
        at: Anchor,
    },
    /// The volume profile of the bars between `a` and `b`. Only the times are read.
    FixedProfile {
        a: Anchor,
        b: Anchor,
    },
    /// The volume profile from `at`'s bar to the latest. Only the time is read.
    AnchoredProfile {
        at: Anchor,
    },
    /// A measurer between two anchors.
    Measure {
        kind: MeasureKind,
        a: Anchor,
        b: Anchor,
    },
}

impl Geometry {
    /// The tool that draws this geometry.
    pub fn tool(&self) -> Tool {
        match self {
            Self::TrendLine { .. } => Tool::TrendLine,
            Self::Ray { .. } => Tool::Ray,
            Self::InfoLine { .. } => Tool::InfoLine,
            Self::ExtendedLine { .. } => Tool::ExtendedLine,
            Self::TrendAngle { .. } => Tool::TrendAngle,
            Self::HorizontalLine { .. } => Tool::HorizontalLine,
            Self::HorizontalRay { .. } => Tool::HorizontalRay,
            Self::VerticalLine { .. } => Tool::VerticalLine,
            Self::Crossline { .. } => Tool::Crossline,
            Self::ParallelChannel { .. } => Tool::ParallelChannel,
            Self::Regression { .. } => Tool::RegressionTrend,
            Self::FlatChannel { .. } => Tool::FlatChannel,
            Self::DisjointChannel { .. } => Tool::DisjointChannel,
            Self::Pitchfork { variant, .. } => variant.tool(),
            Self::Annotation { kind, .. } => kind.tool(),
            Self::Leader { kind, .. } => kind.tool(),
            Self::Signpost { .. } => Tool::Signpost,
            Self::Table(_) => Tool::Table,
            Self::Image(_) => Tool::Image,
            Self::Card { .. } => Tool::Post,
            Self::Fib { kind, .. } => kind.tool(),
            Self::Gann { kind, .. } => kind.tool(),
            Self::Pattern { kind, .. } => kind.tool(),
            Self::Wave { kind, .. } => kind.tool(),
            Self::Cycle { kind, .. } => kind.tool(),
            Self::Position {
                side: Side::Long, ..
            } => Tool::LongPosition,
            Self::Position {
                side: Side::Short, ..
            } => Tool::ShortPosition,
            Self::Forecast { .. } => Tool::PositionForecast,
            Self::Bars(_) => Tool::BarsPattern,
            Self::Ghost { .. } => Tool::GhostFeed,
            Self::Sector { .. } => Tool::Sector,
            Self::Vwap { .. } => Tool::AnchoredVwap,
            Self::FixedProfile { .. } => Tool::FixedRangeVolumeProfile,
            Self::AnchoredProfile { .. } => Tool::AnchoredVolumeProfile,
            Self::Measure { kind, .. } => kind.tool(),
            Self::Highlighter { .. } => Tool::Highlighter,
            Self::ArrowMarker { .. } => Tool::ArrowMarker,
            Self::Arrow { .. } => Tool::Arrow,
            Self::ArrowMark {
                direction: ArrowDirection::Up,
                ..
            } => Tool::ArrowMarkUp,
            Self::ArrowMark {
                direction: ArrowDirection::Down,
                ..
            } => Tool::ArrowMarkDown,
            Self::Rectangle { .. } => Tool::Rectangle,
            Self::RotatedRectangle { .. } => Tool::RotatedRectangle,
            Self::Path { .. } => Tool::Path,
            Self::Polyline { .. } => Tool::Polyline,
            Self::Circle { .. } => Tool::Circle,
            Self::Ellipse { .. } => Tool::Ellipse,
            Self::Triangle { .. } => Tool::Triangle,
            Self::Arc { .. } => Tool::Arc,
            Self::Curve { .. } => Tool::Curve,
            Self::DoubleCurve { .. } => Tool::DoubleCurve,
        }
    }

    /// Whether its anchors are points on bars. The corner of a picture or a post's card is wherever
    /// its size puts it, and strokes from before `smooth` were thinned between bars.
    pub fn stands_on_bars(&self) -> bool {
        !matches!(
            self,
            Self::Highlighter { smooth: false, .. } | Self::Image(_) | Self::Card { .. }
        )
    }

    /// Every anchor, in the order they were placed.
    pub fn anchors(&self) -> Vec<Anchor> {
        match self {
            Self::Highlighter { points, .. }
            | Self::Path { points }
            | Self::Polyline { points, .. }
            | Self::Fib { points, .. }
            | Self::Gann { points, .. }
            | Self::Pattern { points, .. }
            | Self::Wave { points, .. } => points.clone(),
            Self::ArrowMarker { a, b }
            | Self::Arrow { a, b }
            | Self::Rectangle { a, b }
            | Self::Cycle { a, b, .. }
            | Self::FixedProfile { a, b }
            | Self::Measure { a, b, .. }
            | Self::Forecast {
                source: a,
                target: b,
            }
            | Self::Ghost {
                start: a, end: b, ..
            }
            | Self::Ellipse { a, b } => vec![*a, *b],
            Self::Position {
                entry,
                target,
                stop,
                ..
            } => vec![*entry, *target, *stop],
            Self::Sector {
                center,
                radius,
                tip,
            } => vec![*center, *radius, *tip],
            Self::Bars(pattern) => vec![pattern.at],
            Self::Vwap { at } | Self::AnchoredProfile { at } => vec![*at],
            Self::Leader { at, label, .. }
            | Self::Signpost {
                anchor: at, label, ..
            } => vec![*at, *label],
            Self::ArrowMark { at, .. } | Self::Annotation { at, .. } => vec![*at],
            // A pinned table is not at a chart point: it has no anchor to move or to show.
            Self::Table(table) if table.screen.is_none() => vec![table.at],
            Self::Table(_) => Vec::new(),
            Self::Image(image) => vec![image.at],
            Self::Card { anchor, .. } => vec![*anchor],
            Self::RotatedRectangle { a, b, width } => vec![*a, *b, *width],
            Self::Circle { center, edge } => vec![*center, *edge],
            Self::Triangle { points } => points.to_vec(),
            Self::Arc {
                start,
                end,
                through,
            } => vec![*start, *end, *through],
            Self::Curve { a, b, control } => vec![*a, *b, *control],
            Self::DoubleCurve { a, b, c1, c2 } => vec![*a, *b, *c1, *c2],
            Self::TrendLine { a, b }
            | Self::Ray { a, b }
            | Self::InfoLine { a, b }
            | Self::ExtendedLine { a, b }
            | Self::TrendAngle { a, b }
            | Self::Regression { a, b } => vec![*a, *b],
            Self::HorizontalLine { at }
            | Self::HorizontalRay { at }
            | Self::VerticalLine { at }
            | Self::Crossline { at } => vec![*at],
            Self::ParallelChannel { a, b, c } | Self::FlatChannel { a, b, c } => {
                vec![*a, *b, *c]
            }
            Self::DisjointChannel { a, b, c, d } => vec![*a, *b, *c, *d],
            Self::Pitchfork { p1, p2, p3, .. } => vec![*p1, *p2, *p3],
        }
    }

    /// Mutable access to every anchor, in placement order.
    pub fn anchors_mut(&mut self) -> Vec<&mut Anchor> {
        match self {
            Self::Highlighter { points, .. }
            | Self::Path { points }
            | Self::Polyline { points, .. }
            | Self::Fib { points, .. }
            | Self::Gann { points, .. }
            | Self::Pattern { points, .. }
            | Self::Wave { points, .. } => points.iter_mut().collect(),
            Self::ArrowMarker { a, b }
            | Self::Arrow { a, b }
            | Self::Rectangle { a, b }
            | Self::Cycle { a, b, .. }
            | Self::FixedProfile { a, b }
            | Self::Measure { a, b, .. }
            | Self::Forecast {
                source: a,
                target: b,
            }
            | Self::Ghost {
                start: a, end: b, ..
            }
            | Self::Ellipse { a, b } => vec![a, b],
            Self::Position {
                entry,
                target,
                stop,
                ..
            } => vec![entry, target, stop],
            Self::Sector {
                center,
                radius,
                tip,
            } => vec![center, radius, tip],
            Self::Bars(pattern) => vec![&mut pattern.at],
            Self::Vwap { at } | Self::AnchoredProfile { at } => vec![at],
            Self::Leader { at, label, .. }
            | Self::Signpost {
                anchor: at, label, ..
            } => vec![at, label],
            Self::ArrowMark { at, .. } | Self::Annotation { at, .. } => vec![at],
            Self::Table(table) if table.screen.is_none() => vec![&mut table.at],
            Self::Table(_) => Vec::new(),
            Self::Image(image) => vec![&mut image.at],
            Self::Card { anchor, .. } => vec![anchor],
            Self::RotatedRectangle { a, b, width } => vec![a, b, width],
            Self::Circle { center, edge } => vec![center, edge],
            Self::Triangle { points } => points.iter_mut().collect(),
            Self::Arc {
                start,
                end,
                through,
            } => vec![start, end, through],
            Self::Curve { a, b, control } => vec![a, b, control],
            Self::DoubleCurve { a, b, c1, c2 } => vec![a, b, c1, c2],
            Self::TrendLine { a, b }
            | Self::Ray { a, b }
            | Self::InfoLine { a, b }
            | Self::ExtendedLine { a, b }
            | Self::TrendAngle { a, b }
            | Self::Regression { a, b } => vec![a, b],
            Self::HorizontalLine { at }
            | Self::HorizontalRay { at }
            | Self::VerticalLine { at }
            | Self::Crossline { at } => vec![at],
            Self::ParallelChannel { a, b, c } | Self::FlatChannel { a, b, c } => vec![a, b, c],
            Self::DisjointChannel { a, b, c, d } => vec![a, b, c, d],
            Self::Pitchfork { p1, p2, p3, .. } => vec![p1, p2, p3],
        }
    }
}
