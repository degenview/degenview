//! The chart patterns, Elliott waves and cycles. A pattern's and a wave's kind say how many pivots
//! it takes.

use super::ToolGroup::{ChartPatterns, Cycles, ElliottWaves};
use super::look::{GREEN, ORANGE, PURPLE, WHITE, filled, tinted};
use super::spec::{Caps, Needs, Placed, Placement, ToolSpec, outline};
use crate::i18n::tr;
use crate::model::chart::kind::Rgba;
use crate::model::drawings::Geometry;
use crate::model::drawings::style::{BLUE, DrawingStyle};
use crate::model::pattern::PatternKind;
use crate::model::pattern::cycle::CycleKind;
use crate::model::pattern::elliott::WaveKind;

/// A pattern's border and background, the font of its labels, and what it prints.
const PATTERN: Caps = Caps::LINE
    .with(Caps::FILL)
    .with(Caps::AUTO_TEXT)
    .with(Caps::PATTERN);

/// A wave's line, the font of its labels, and the degree that writes them.
const WAVE: Caps = Caps::LINE.with(Caps::AUTO_TEXT).with(Caps::WAVE);

/// A pattern, as the Charting Library draws a new one: a 2 px line, a background at the given
/// opacity (none for the ABCD pattern, which has no background) and 12 px white labels on plates of
/// the line's colour.
fn pattern_style(color: Rgba, fill_alpha: u8) -> DrawingStyle {
    let mut style = DrawingStyle::colored(color, fill_alpha, fill_alpha > 0);
    style.stroke.width = 2.0;
    style.text.color = WHITE;
    style.text.size = 12.0;
    style
}

/// A wave's line and its labels in one colour, 2 px, labels a little larger than a pattern's and
/// bold (**inferred**: the library has no label overrides for them).
fn wave_style(color: Rgba) -> DrawingStyle {
    let mut style = DrawingStyle::colored(color, 0, false);
    style.stroke.width = 2.0;
    style.text.size = 14.0;
    style.text.bold = true;
    style
}

fn pattern(kind: PatternKind, placed: Placed) -> Geometry {
    Geometry::Pattern {
        kind,
        points: placed.pivots(kind.points()),
    }
}

const fn pattern_placement(kind: PatternKind) -> Placement {
    Placement::points(kind.points())
}

pub(super) const XABCD_PATTERN: ToolSpec = ToolSpec::new(
    || tr!("XABCD pattern"),
    ChartPatterns,
    pattern_placement(PatternKind::Xabcd),
    PATTERN,
    || pattern_style(GREEN, 38),
    outline(Needs::Spread, |placed| pattern(PatternKind::Xabcd, placed)),
);

pub(super) const CYPHER_PATTERN: ToolSpec = ToolSpec::new(
    || tr!("Cypher pattern"),
    ChartPatterns,
    pattern_placement(PatternKind::Cypher),
    PATTERN,
    || pattern_style(BLUE, 38),
    outline(Needs::Spread, |placed| pattern(PatternKind::Cypher, placed)),
);

pub(super) const HEAD_AND_SHOULDERS: ToolSpec = ToolSpec::new(
    || tr!("Head and shoulders"),
    ChartPatterns,
    pattern_placement(PatternKind::HeadAndShoulders),
    PATTERN,
    || pattern_style(GREEN, 38),
    outline(Needs::Spread, |placed| {
        pattern(PatternKind::HeadAndShoulders, placed)
    }),
);

pub(super) const ABCD_PATTERN: ToolSpec = ToolSpec::new(
    || tr!("ABCD pattern"),
    ChartPatterns,
    pattern_placement(PatternKind::Abcd),
    PATTERN.without(Caps::FILL),
    || pattern_style(GREEN, 0),
    outline(Needs::Spread, |placed| pattern(PatternKind::Abcd, placed)),
);

pub(super) const TRIANGLE_PATTERN: ToolSpec = ToolSpec::new(
    || tr!("Triangle pattern"),
    ChartPatterns,
    pattern_placement(PatternKind::Triangle),
    PATTERN,
    || pattern_style(PURPLE, 38),
    outline(Needs::Spread, |placed| {
        pattern(PatternKind::Triangle, placed)
    }),
);

pub(super) const THREE_DRIVES_PATTERN: ToolSpec = ToolSpec::new(
    || tr!("Three drives pattern"),
    ChartPatterns,
    pattern_placement(PatternKind::ThreeDrives),
    PATTERN,
    || {
        let mut style = pattern_style(PURPLE, 128);
        style.fill.color = [149, 40, 204, 128];
        style
    },
    outline(Needs::Spread, |placed| {
        pattern(PatternKind::ThreeDrives, placed)
    }),
);

fn wave(kind: WaveKind, placed: Placed) -> Geometry {
    Geometry::Wave {
        kind,
        points: placed.pivots(kind.points()),
    }
}

const fn wave_placement(kind: WaveKind) -> Placement {
    Placement::points(kind.points())
}

const WAVE_BLUE: Rgba = [61, 133, 198, 255];
const WAVE_GREEN: Rgba = [106, 168, 79, 255];

pub(super) const ELLIOTT_IMPULSE: ToolSpec = ToolSpec::new(
    || tr!("Elliott impulse wave (1\u{b7}2\u{b7}3\u{b7}4\u{b7}5)"),
    ElliottWaves,
    wave_placement(WaveKind::Impulse),
    WAVE,
    || wave_style(WAVE_BLUE),
    outline(Needs::Spread, |placed| wave(WaveKind::Impulse, placed)),
);

pub(super) const ELLIOTT_CORRECTION: ToolSpec = ToolSpec::new(
    || tr!("Elliott correction wave (A\u{b7}B\u{b7}C)"),
    ElliottWaves,
    wave_placement(WaveKind::Correction),
    WAVE,
    || wave_style(WAVE_BLUE),
    outline(Needs::Spread, |placed| wave(WaveKind::Correction, placed)),
);

pub(super) const ELLIOTT_TRIANGLE: ToolSpec = ToolSpec::new(
    || tr!("Elliott triangle wave (A\u{b7}B\u{b7}C\u{b7}D\u{b7}E)"),
    ElliottWaves,
    wave_placement(WaveKind::Triangle),
    WAVE,
    || wave_style(ORANGE),
    outline(Needs::Spread, |placed| wave(WaveKind::Triangle, placed)),
);

pub(super) const ELLIOTT_DOUBLE_COMBO: ToolSpec = ToolSpec::new(
    || tr!("Elliott double combo wave (W\u{b7}X\u{b7}Y)"),
    ElliottWaves,
    wave_placement(WaveKind::DoubleCombo),
    WAVE,
    || wave_style(WAVE_GREEN),
    outline(Needs::Spread, |placed| wave(WaveKind::DoubleCombo, placed)),
);

pub(super) const ELLIOTT_TRIPLE_COMBO: ToolSpec = ToolSpec::new(
    || tr!("Elliott triple combo wave (W\u{b7}X\u{b7}Y\u{b7}X\u{b7}Z)"),
    ElliottWaves,
    wave_placement(WaveKind::TripleCombo),
    WAVE,
    || wave_style(WAVE_GREEN),
    outline(Needs::Spread, |placed| wave(WaveKind::TripleCombo, placed)),
);

/// A cycle's period is the distance in time between its anchors, so they need two times.
fn cycle(kind: CycleKind, placed: Placed) -> Geometry {
    Geometry::Cycle {
        kind,
        a: placed.first(),
        b: placed.last,
    }
}

const CYCLE_GREEN: Rgba = [21, 153, 128, 255];

pub(super) const CYCLIC_LINES: ToolSpec = ToolSpec::new(
    || tr!("Cyclic lines"),
    Cycles,
    Placement::Points(2),
    Caps::LINE,
    || {
        let mut style = tinted([128, 204, 219, 255]);
        style.stroke.width = 1.0;
        style
    },
    outline(Needs::Duration, |placed| {
        cycle(CycleKind::CyclicLines, placed)
    }),
);

pub(super) const TIME_CYCLES: ToolSpec = ToolSpec::new(
    || tr!("Time cycles"),
    Cycles,
    Placement::Points(2),
    Caps::LINE.with(Caps::FILL),
    || {
        let mut style = filled(CYCLE_GREEN);
        style.fill.color = [106, 168, 79, 128];
        style
    },
    outline(Needs::Duration, |placed| {
        cycle(CycleKind::TimeCycles, placed)
    }),
);

pub(super) const SINE_LINE: ToolSpec = ToolSpec::new(
    || tr!("Sine line"),
    Cycles,
    Placement::Points(2),
    Caps::LINE,
    || tinted(CYCLE_GREEN),
    outline(Needs::Duration, |placed| cycle(CycleKind::SineLine, placed)),
);
