//! Positions, forecasts and the sector, the volume tools, and the measurers.

use super::ToolGroup::{Forecasting, Measurers, VolumeBased};
use super::look::{WHITE, filled, tinted};
use super::spec::Placement::{Points, Single};
use super::spec::{Caps, Needs, Placed, ToolSpec, outline};
use crate::i18n::tr;
use crate::model::drawings::style::{BLUE, DrawingStyle};
use crate::model::drawings::{Anchor, Geometry};
use crate::model::forecast::measure::MeasureKind;
use crate::model::forecast::position::Side;

/// A position's line, the font of its stats, the prices on the axis and its account.
const POSITION: Caps = Caps::STROKE
    .with(Caps::AUTO_TEXT)
    .with(Caps::PRICE_LABELS)
    .with(Caps::POSITION);

/// A measurer's line and background, what it prints, and a note.
const MEASURE: Caps = Caps::LINE
    .with(Caps::FILL)
    .with(Caps::MEASURE)
    .with(Caps::TEXT)
    .with(Caps::AUTO_TEXT);

/// The library's position: a 1 px grey line, white 12 px stats, the prices on the axis.
fn position_style() -> DrawingStyle {
    let mut style = tinted([128, 128, 128, 255]);
    style.stroke.width = 1.0;
    style.text.color = WHITE;
    style.text.size = 12.0;
    style.price_labels = true;
    style
}

/// A position through its entry, target and stop, or around its entry alone: the layer sizes a new
/// one from the view.
fn position(side: Side, placed: Placed) -> Geometry {
    if placed.count() == 3 {
        Geometry::Position {
            side,
            entry: placed.first(),
            target: placed.at(1),
            stop: placed.last,
        }
    } else {
        default_position(side, placed.last)
    }
}

/// How far a position's target and stop are from its entry, as a fraction of the price, when only
/// the entry is known.
const DEFAULT_TARGET: f64 = 0.04;
const DEFAULT_STOP: f64 = 0.02;
/// How wide a position is, in milliseconds, when only the entry is known.
const DEFAULT_WIDTH_MS: i64 = 24 * 60 * 60 * 1000;

/// A position of `side` at `entry` with a target and a stop at the default distances and the
/// default width: for a preview and for a position made from its entry alone.
fn default_position(side: Side, entry: Anchor) -> Geometry {
    let unit = (entry.price.abs() * DEFAULT_TARGET).max(f64::MIN_POSITIVE);
    let time_ms = entry.time_ms.saturating_add(DEFAULT_WIDTH_MS);
    Geometry::Position {
        side,
        entry,
        target: Anchor {
            time_ms,
            price: entry.price + side.sign() * unit,
        },
        stop: Anchor {
            time_ms,
            price: entry.price - side.sign() * unit * (DEFAULT_STOP / DEFAULT_TARGET),
        },
    }
}

pub(super) const LONG_POSITION: ToolSpec = ToolSpec::new(
    || tr!("Long position"),
    Forecasting,
    Single,
    POSITION,
    position_style,
    outline(Needs::EntryOrPosition, |placed| {
        position(Side::Long, placed)
    }),
);

pub(super) const SHORT_POSITION: ToolSpec = ToolSpec::new(
    || tr!("Short position"),
    Forecasting,
    Single,
    POSITION,
    position_style,
    outline(Needs::EntryOrPosition, |placed| {
        position(Side::Short, placed)
    }),
);

pub(super) const POSITION_FORECAST: ToolSpec = ToolSpec::new(
    || tr!("Position forecast"),
    Forecasting,
    Points(2),
    Caps::LINE.with(Caps::AUTO_TEXT).with(Caps::FORECAST),
    || {
        let mut style = tinted(BLUE);
        style.stroke.width = 2.0;
        style.text.color = WHITE;
        style.text.size = 12.0;
        style
    },
    outline(Needs::Extent, |placed| Geometry::Forecast {
        source: placed.first(),
        target: placed.last,
    }),
);

/// It copies the bars the chart has, which its anchors alone do not hold: the layer makes it.
pub(super) const BARS_PATTERN: ToolSpec = ToolSpec::new(
    || tr!("Bars pattern"),
    Forecasting,
    Points(3),
    Caps::COLOR.with(Caps::BARS),
    || tinted(BLUE),
    None,
);

pub(super) const GHOST_FEED: ToolSpec = ToolSpec::new(
    || tr!("Ghost feed"),
    Forecasting,
    Points(2),
    Caps::GHOST,
    DrawingStyle::default,
    outline(Needs::Extent, |placed| Geometry::Ghost {
        start: placed.first(),
        end: placed.last,
        seed: ghost_seed(placed.first()),
    }),
);

/// The seed of a ghost feed that starts at `start`: the same start always draws the same candles.
/// (The dialog can change the seed to draw another run.)
fn ghost_seed(start: Anchor) -> u64 {
    (start.time_ms as u64)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .rotate_left(17)
        ^ start.price.to_bits()
}

/// Not in the Charting Library: a blue border and background, as the other shapes.
pub(super) const SECTOR: ToolSpec = ToolSpec::new(
    || tr!("Sector"),
    Forecasting,
    Points(3),
    Caps::LINE.with(Caps::FILL),
    || filled(BLUE),
    outline(Needs::Extent, |placed| Geometry::Sector {
        center: placed.first(),
        radius: placed.at(1),
        tip: placed.last,
    }),
);

pub(super) const ANCHORED_VWAP: ToolSpec = ToolSpec::new(
    || tr!("Anchored VWAP"),
    VolumeBased,
    Single,
    Caps::LINE.with(Caps::VWAP),
    || {
        let mut style = tinted([30, 136, 229, 255]);
        style.stroke.width = 1.0;
        style
    },
    outline(Needs::Anchors, |placed| Geometry::Vwap { at: placed.last }),
);

/// A profile of a range needs a range: two different times.
pub(super) const FIXED_RANGE_VOLUME_PROFILE: ToolSpec = ToolSpec::new(
    || tr!("Fixed range volume profile"),
    VolumeBased,
    Points(2),
    Caps::PROFILE,
    DrawingStyle::default,
    outline(Needs::Duration, |placed| Geometry::FixedProfile {
        a: placed.first(),
        b: placed.last,
    }),
);

pub(super) const ANCHORED_VOLUME_PROFILE: ToolSpec = ToolSpec::new(
    || tr!("Anchored volume profile"),
    VolumeBased,
    Single,
    Caps::PROFILE,
    DrawingStyle::default,
    outline(Needs::Anchors, |placed| Geometry::AnchoredProfile {
        at: placed.last,
    }),
);

/// The library's measurer: a 2 px blue line, the background 60 % transparent, and 12 px custom
/// text in the same blue (the label is white on its grey plate).
fn measure_style() -> DrawingStyle {
    let mut style = DrawingStyle::colored(BLUE, 102, true);
    style.stroke.width = 2.0;
    style.text.size = 12.0;
    style
}

fn measure(kind: MeasureKind, placed: Placed) -> Geometry {
    Geometry::Measure {
        kind,
        a: placed.first(),
        b: placed.last,
    }
}

pub(super) const PRICE_RANGE: ToolSpec = ToolSpec::new(
    || tr!("Price range"),
    Measurers,
    Points(2),
    MEASURE,
    measure_style,
    outline(Needs::Extent, |placed| measure(MeasureKind::Price, placed)),
);

pub(super) const DATE_RANGE: ToolSpec = ToolSpec::new(
    || tr!("Date range"),
    Measurers,
    Points(2),
    MEASURE,
    measure_style,
    outline(Needs::Extent, |placed| measure(MeasureKind::Date, placed)),
);

pub(super) const DATE_AND_PRICE_RANGE: ToolSpec = ToolSpec::new(
    || tr!("Date and price range"),
    Measurers,
    Points(2),
    MEASURE,
    measure_style,
    outline(Needs::Extent, |placed| {
        measure(MeasureKind::DateAndPrice, placed)
    }),
);
