//! The lines: the trend line and its relatives, and the lines at one price or one time.

use super::ToolGroup::TrendLines;
use super::look::tinted;
use super::spec::Placement::{Points, Single};
use super::spec::{Caps, Needs, ToolSpec, outline};
use crate::i18n::tr;
use crate::model::drawings::Geometry;
use crate::model::drawings::style::{
    ArrowStats, BLUE, DrawingStyle, HorizontalAlign, StatsPosition, TextOrientation, VerticalAlign,
};

/// What every two-point line offers: text along it, ends, statistics and price tags.
const LINE: Caps = Caps::LINE
    .with(Caps::EXTEND)
    .with(Caps::ENDS)
    .with(Caps::MIDDLE_POINT)
    .with(Caps::PRICE_LABELS)
    .with(Caps::STATS)
    .with(Caps::TEXT)
    .with(Caps::INLINE_TEXT);

/// What a line at one price offers.
const LEVEL: Caps = Caps::LINE
    .with(Caps::TEXT)
    .with(Caps::INLINE_TEXT)
    .with(Caps::PRICE_LABELS);

/// The Charting Library's line: its blue, 2 px, nothing extended, no tags, and text below it.
fn line() -> DrawingStyle {
    let mut style = tinted(BLUE);
    style.text.valign = VerticalAlign::Bottom;
    style
}

/// A line at one price: its tag on the axis, its text above it.
fn level() -> DrawingStyle {
    let mut style = line();
    style.text.size = 12.0;
    style.text.valign = VerticalAlign::Top;
    style.price_labels = true;
    style
}

pub(super) const TREND_LINE: ToolSpec = ToolSpec::new(
    || tr!("Trend line"),
    TrendLines,
    Points(2),
    LINE,
    DrawingStyle::trend_line,
    outline(Needs::Extent, |placed| Geometry::TrendLine {
        a: placed.first(),
        b: placed.last,
    }),
)
.hotkey('T');

pub(super) const RAY: ToolSpec = ToolSpec::new(
    || tr!("Ray"),
    TrendLines,
    Points(2),
    LINE,
    || {
        let mut style = line();
        style.extend_right = true;
        style.stats.position = StatsPosition::Right;
        style
    },
    outline(Needs::Extent, |placed| Geometry::Ray {
        a: placed.first(),
        b: placed.last,
    }),
);

pub(super) const INFO_LINE: ToolSpec = ToolSpec::new(
    || tr!("Info line"),
    TrendLines,
    Points(2),
    LINE,
    || {
        let mut style = line();
        style.stats = ArrowStats {
            price_range: true,
            percent: true,
            bars: true,
            time: true,
            distance: true,
            angle: true,
            position: StatsPosition::Center,
            always_show: true,
        };
        style
    },
    outline(Needs::Extent, |placed| Geometry::InfoLine {
        a: placed.first(),
        b: placed.last,
    }),
);

pub(super) const EXTENDED_LINE: ToolSpec = ToolSpec::new(
    || tr!("Extended line"),
    TrendLines,
    Points(2),
    LINE,
    || {
        let mut style = line();
        style.extend_left = true;
        style.extend_right = true;
        style.stats.position = StatsPosition::Right;
        style
    },
    outline(Needs::Extent, |placed| Geometry::ExtendedLine {
        a: placed.first(),
        b: placed.last,
    }),
);

pub(super) const TREND_ANGLE: ToolSpec = ToolSpec::new(
    || tr!("Trend angle"),
    TrendLines,
    Points(2),
    LINE.without(Caps::ENDS),
    || {
        let mut style = line();
        style.text.size = 12.0;
        style.stats.position = StatsPosition::Right;
        style
    },
    outline(Needs::Extent, |placed| Geometry::TrendAngle {
        a: placed.first(),
        b: placed.last,
    }),
);

pub(super) const HORIZONTAL_LINE: ToolSpec = ToolSpec::new(
    || tr!("Horizontal line"),
    TrendLines,
    Single,
    LEVEL,
    level,
    outline(Needs::Anchors, |placed| Geometry::HorizontalLine {
        at: placed.last,
    }),
)
.hotkey('H');

pub(super) const HORIZONTAL_RAY: ToolSpec = ToolSpec::new(
    || tr!("Horizontal ray"),
    TrendLines,
    Single,
    LEVEL,
    level,
    outline(Needs::Anchors, |placed| Geometry::HorizontalRay {
        at: placed.last,
    }),
)
.hotkey('J');

pub(super) const VERTICAL_LINE: ToolSpec = ToolSpec::new(
    || tr!("Vertical line"),
    TrendLines,
    Single,
    LEVEL
        .without(Caps::PRICE_LABELS)
        .with(Caps::ORIENTATION)
        .with(Caps::TIME_LABEL),
    || {
        let mut style = line();
        style.text.align = HorizontalAlign::Right;
        style.text.valign = VerticalAlign::Top;
        style.text.orientation = TextOrientation::Vertical;
        style.time_label = true;
        style
    },
    outline(Needs::Anchors, |placed| Geometry::VerticalLine {
        at: placed.last,
    }),
)
.hotkey('V');

pub(super) const CROSSLINE: ToolSpec = ToolSpec::new(
    || tr!("Crossline"),
    TrendLines,
    Single,
    Caps::LINE.with(Caps::PRICE_LABELS).with(Caps::TIME_LABEL),
    || {
        let mut style = line();
        style.price_labels = true;
        style.time_label = true;
        style
    },
    outline(Needs::Anchors, |placed| Geometry::Crossline {
        at: placed.last,
    }),
)
.hotkey('C');
