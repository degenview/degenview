//! The channels and the pitchforks.

use super::ToolGroup::{Channels, Pitchforks};
use super::look::{GREEN, ORANGE, RED, filled};
use super::spec::Placement::Points;
use super::spec::{Caps, Needs, Placed, ToolSpec, outline};
use crate::i18n::tr;
use crate::model::chart::kind::{LineDash, Rgba};
use crate::model::drawings::style::{BLUE, DrawingStyle, HorizontalAlign, VerticalAlign};
use crate::model::drawings::{Anchor, Geometry, PitchforkVariant};

const CHANNEL: Caps = Caps::LINE
    .with(Caps::FILL)
    .with(Caps::EXTEND)
    .with(Caps::TEXT)
    .with(Caps::INLINE_TEXT);

const FORK: Caps = Caps::LINE
    .with(Caps::FILL)
    .with(Caps::EXTEND)
    .with(Caps::LEVELS);

fn channel(color: Rgba) -> DrawingStyle {
    let mut style = filled(color);
    style.text.align = HorizontalAlign::Left;
    style.text.valign = VerticalAlign::Bottom;
    style
}

// The first edge of a channel follows the pointer until it is placed; then the pointer pulls the
// second edge out beside it.

pub(super) const PARALLEL_CHANNEL: ToolSpec = ToolSpec::new(
    || tr!("Parallel channel"),
    Channels,
    Points(3),
    CHANNEL.with(Caps::MIDDLE_LINE).with(Caps::LEVELS),
    || {
        let mut style = channel(BLUE);
        style.middle_line.enabled = true;
        style.middle_line.width = 1.0;
        style.middle_line.dash = LineDash::Dashed;
        style
    },
    outline(Needs::Extent, |placed| Geometry::ParallelChannel {
        a: placed.first(),
        b: placed.at(1),
        c: placed.last,
    }),
);

/// It needs two different bars to fit a line through. Its bands are filled at the Charting
/// Library's 70 % transparency.
pub(super) const REGRESSION_TREND: ToolSpec = ToolSpec::new(
    || tr!("Regression trend"),
    Channels,
    Points(2),
    Caps::FILL.with(Caps::EXTEND).with(Caps::REGRESSION),
    || DrawingStyle::colored(BLUE, 77, true),
    outline(Needs::Duration, |placed| Geometry::Regression {
        a: placed.first(),
        b: placed.last,
    }),
);

pub(super) const FLAT_CHANNEL: ToolSpec = ToolSpec::new(
    || tr!("Flat top/bottom"),
    Channels,
    Points(3),
    CHANNEL.with(Caps::PRICE_LABELS),
    || channel(ORANGE),
    outline(Needs::Extent, |placed| Geometry::FlatChannel {
        a: placed.first(),
        b: placed.at(1),
        c: placed.last,
    }),
);

pub(super) const DISJOINT_CHANNEL: ToolSpec = ToolSpec::new(
    || tr!("Disjoint channel"),
    Channels,
    Points(3),
    CHANNEL.with(Caps::PRICE_LABELS),
    || channel(GREEN),
    outline(Needs::Extent, |placed| {
        let (a, b) = (placed.first(), placed.at(1));
        let c = if placed.count() >= 3 { placed.last } else { a };
        Geometry::DisjointChannel {
            a,
            b,
            c,
            d: disjoint_end(a, b, c),
        }
    }),
);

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

/// The median is the stroke; the bands take their colours from the levels. All four variants
/// start alike: the variant is geometry, not look.
fn fork() -> DrawingStyle {
    filled(RED)
}

fn forked(variant: PitchforkVariant, placed: Placed) -> Geometry {
    Geometry::Pitchfork {
        variant,
        p1: placed.first(),
        p2: placed.at(1),
        p3: placed.last,
    }
}

pub(super) const PITCHFORK: ToolSpec = ToolSpec::new(
    || tr!("Pitchfork"),
    Pitchforks,
    Points(3),
    FORK,
    fork,
    outline(Needs::Extent, |placed| {
        forked(PitchforkVariant::Standard, placed)
    }),
);

pub(super) const SCHIFF_PITCHFORK: ToolSpec = ToolSpec::new(
    || tr!("Schiff pitchfork"),
    Pitchforks,
    Points(3),
    FORK,
    fork,
    outline(Needs::Extent, |placed| {
        forked(PitchforkVariant::Schiff, placed)
    }),
);

pub(super) const MODIFIED_SCHIFF_PITCHFORK: ToolSpec = ToolSpec::new(
    || tr!("Modified Schiff pitchfork"),
    Pitchforks,
    Points(3),
    FORK,
    fork,
    outline(Needs::Extent, |placed| {
        forked(PitchforkVariant::ModifiedSchiff, placed)
    }),
);

pub(super) const INSIDE_PITCHFORK: ToolSpec = ToolSpec::new(
    || tr!("Inside pitchfork"),
    Pitchforks,
    Points(3),
    FORK,
    fork,
    outline(Needs::Extent, |placed| {
        forked(PitchforkVariant::Inside, placed)
    }),
);
