//! The Fibonacci and Gann tools. Their kinds say how many anchors each takes.

use super::Tool;
use super::ToolGroup::{Fibonacci, Gann};
use super::look::{RED, TURQUOISE, filled};
use super::spec::{Caps, Needs, Placed, Placement, ToolSpec, outline};
use crate::i18n::tr;
use crate::model::chart::kind::{LineDash, Rgba};
use crate::model::drawings::Geometry;
use crate::model::drawings::style::DrawingStyle;
use crate::model::fib::FibKind;
use crate::model::fib::gann::GannKind;
use crate::model::fib::style::FibStyle;

/// The tool's background and its level lists.
const LEVELS: Caps = Caps::FILL.with(Caps::FIB);
/// The same with the stroke of a line of its own.
const LINE_AND_LEVELS: Caps = Caps::LINE.with(LEVELS);

const SLATE: Rgba = [120, 123, 134, 255];
const GREY: Rgba = [128, 128, 128, 255];

/// The Charting Library's grey 2 px trend line, a 20 % background in each level's own colour, and
/// 12 pt labels (which take each level's colour).
fn levelled(tool: Tool, trend: Rgba, dash: LineDash) -> DrawingStyle {
    let mut style = filled(trend);
    style.stroke.dash = dash;
    style.text.size = 12.0;
    style.fib = FibStyle::for_tool(tool);
    style
}

fn fib(kind: FibKind, placed: Placed) -> Geometry {
    Geometry::Fib {
        kind,
        points: placed.pivots(kind.points()),
    }
}

const fn fib_placement(kind: FibKind) -> Placement {
    Placement::points(kind.points())
}

pub(super) const FIB_RETRACEMENT: ToolSpec = ToolSpec::new(
    || tr!("Fib retracement"),
    Fibonacci,
    fib_placement(FibKind::Retracement),
    LINE_AND_LEVELS.with(Caps::EXTEND),
    || levelled(Tool::FibRetracement, SLATE, LineDash::Dashed),
    outline(Needs::Spread, |placed| fib(FibKind::Retracement, placed)),
)
.hotkey('F');

pub(super) const FIB_EXTENSION: ToolSpec = ToolSpec::new(
    || tr!("Trend-based fib extension"),
    Fibonacci,
    fib_placement(FibKind::Extension),
    LINE_AND_LEVELS.with(Caps::EXTEND),
    || levelled(Tool::FibExtension, SLATE, LineDash::Dashed),
    outline(Needs::Spread, |placed| fib(FibKind::Extension, placed)),
);

/// It has no line of its own: its base line is its first level.
pub(super) const FIB_CHANNEL: ToolSpec = ToolSpec::new(
    || tr!("Fib channel"),
    Fibonacci,
    fib_placement(FibKind::Channel),
    LINE_AND_LEVELS.with(Caps::EXTEND),
    || levelled(Tool::FibChannel, SLATE, LineDash::Solid),
    outline(Needs::Spread, |placed| fib(FibKind::Channel, placed)),
);

/// Grey, 1 px and with no background, as the library has it.
pub(super) const FIB_TIME_ZONE: ToolSpec = ToolSpec::new(
    || tr!("Fib time zone"),
    Fibonacci,
    fib_placement(FibKind::TimeZone),
    LINE_AND_LEVELS,
    || {
        let mut style = levelled(Tool::FibTimeZone, GREY, LineDash::Dashed);
        style.stroke.width = 1.0;
        style.fill.enabled = false;
        style
    },
    outline(Needs::Spread, |placed| fib(FibKind::TimeZone, placed)),
);

/// It draws no line of its own: each ray has the look of its level.
pub(super) const FIB_SPEED_FAN: ToolSpec = ToolSpec::new(
    || tr!("Fib speed resistance fan"),
    Fibonacci,
    fib_placement(FibKind::SpeedFan),
    LEVELS,
    || levelled(Tool::FibSpeedFan, SLATE, LineDash::Solid),
    outline(Needs::Spread, |placed| fib(FibKind::SpeedFan, placed)),
);

pub(super) const FIB_TREND_TIME: ToolSpec = ToolSpec::new(
    || tr!("Trend-based fib time"),
    Fibonacci,
    fib_placement(FibKind::TrendTime),
    LINE_AND_LEVELS,
    || levelled(Tool::FibTrendTime, SLATE, LineDash::Dashed),
    outline(Needs::Spread, |placed| fib(FibKind::TrendTime, placed)),
);

pub(super) const FIB_CIRCLES: ToolSpec = ToolSpec::new(
    || tr!("Fib circles"),
    Fibonacci,
    fib_placement(FibKind::Circles),
    LINE_AND_LEVELS,
    || levelled(Tool::FibCircles, SLATE, LineDash::Dashed),
    outline(Needs::Spread, |placed| fib(FibKind::Circles, placed)),
);

/// The library's spiral: a 1 px turquoise line and nothing else.
pub(super) const FIB_SPIRAL: ToolSpec = ToolSpec::new(
    || tr!("Fib spiral"),
    Fibonacci,
    fib_placement(FibKind::Spiral),
    Caps::LINE.with(Caps::FIB),
    || {
        let mut style = levelled(Tool::FibSpiral, TURQUOISE, LineDash::Solid);
        style.stroke.width = 1.0;
        style.fill.enabled = false;
        style
    },
    outline(Needs::Spread, |placed| fib(FibKind::Spiral, placed)),
);

pub(super) const FIB_SPEED_ARCS: ToolSpec = ToolSpec::new(
    || tr!("Fib speed resistance arcs"),
    Fibonacci,
    fib_placement(FibKind::SpeedArcs),
    LINE_AND_LEVELS,
    || levelled(Tool::FibSpeedArcs, SLATE, LineDash::Dashed),
    outline(Needs::Spread, |placed| fib(FibKind::SpeedArcs, placed)),
);

pub(super) const FIB_WEDGE: ToolSpec = ToolSpec::new(
    || tr!("Fib wedge"),
    Fibonacci,
    fib_placement(FibKind::Wedge),
    LINE_AND_LEVELS,
    || levelled(Tool::FibWedge, GREY, LineDash::Solid),
    outline(Needs::Spread, |placed| fib(FibKind::Wedge, placed)),
);

/// The median is the line itself.
pub(super) const PITCHFAN: ToolSpec = ToolSpec::new(
    || tr!("Pitchfan"),
    Fibonacci,
    fib_placement(FibKind::Pitchfan),
    LINE_AND_LEVELS,
    || levelled(Tool::Pitchfan, RED, LineDash::Solid),
    outline(Needs::Spread, |placed| fib(FibKind::Pitchfan, placed)),
);

/// A Gann drawing's lines each have the look of their level; it has no line of its own.
/// The library fills a fan and a box, and leaves the rest to ask.
fn gann_style(tool: Tool, fill: bool) -> DrawingStyle {
    let mut style = levelled(tool, SLATE, LineDash::Solid);
    style.fill.enabled = fill;
    style
}

fn gann(kind: GannKind, placed: Placed) -> Geometry {
    Geometry::Gann {
        kind,
        points: placed.pivots(kind.points()),
    }
}

const fn gann_placement(kind: GannKind) -> Placement {
    Placement::points(kind.points())
}

pub(super) const GANN_BOX: ToolSpec = ToolSpec::new(
    || tr!("Gann box"),
    Gann,
    gann_placement(GannKind::Box),
    LEVELS,
    || gann_style(Tool::GannBox, true),
    outline(Needs::Spread, |placed| gann(GannKind::Box, placed)),
);

pub(super) const GANN_SQUARE_FIXED: ToolSpec = ToolSpec::new(
    || tr!("Gann square fixed"),
    Gann,
    gann_placement(GannKind::SquareFixed),
    LEVELS,
    || gann_style(Tool::GannSquareFixed, false),
    outline(Needs::Spread, |placed| gann(GannKind::SquareFixed, placed)),
);

pub(super) const GANN_SQUARE: ToolSpec = ToolSpec::new(
    || tr!("Gann square"),
    Gann,
    gann_placement(GannKind::Square),
    LEVELS,
    || gann_style(Tool::GannSquare, false),
    outline(Needs::Spread, |placed| gann(GannKind::Square, placed)),
);

pub(super) const GANN_FAN: ToolSpec = ToolSpec::new(
    || tr!("Gann fan"),
    Gann,
    gann_placement(GannKind::Fan),
    LEVELS,
    || gann_style(Tool::GannFan, true),
    outline(Needs::Spread, |placed| gann(GannKind::Fan, placed)),
);
