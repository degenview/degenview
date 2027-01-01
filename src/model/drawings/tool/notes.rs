//! Text on the chart (notes, labels, markers) and the content that is chosen before it is placed.

use super::ToolGroup::{Content, TextNotes};
use super::look::{WHITE, filled, tinted};
use super::spec::Placement::{Points, Single};
use super::spec::{Caps, Needs, Placed, ToolSpec, outline};
use crate::i18n::tr;
use crate::model::annotation::table::TableData;
use crate::model::chart::kind::Rgba;
use crate::model::drawings::style::{BLUE, DrawingStyle, HorizontalAlign, VerticalAlign};
use crate::model::drawings::{AnnotationKind, Geometry, LONG_TEXT_CHARS, LeaderKind};

/// A box of text on the chart: typed in place, with a background and a border.
const BOXED: Caps = Caps::BOX
    .with(Caps::FILL)
    .with(Caps::TEXT)
    .with(Caps::INLINE_TEXT);

/// The blue of a card, which lets the chart through.
const CARD_BLUE: Rgba = [BLUE[0], BLUE[1], BLUE[2], 179];

/// A filled box with white text and a border, as the Charting Library's bubbles.
fn text_box(fill: Rgba, border: Rgba) -> DrawingStyle {
    let mut style = DrawingStyle::colored(fill, fill[3], true);
    style.text.color = WHITE;
    style.border.color = border;
    style.border.enabled = true;
    style
}

fn annotated(kind: AnnotationKind, placed: Placed) -> Geometry {
    Geometry::Annotation {
        kind,
        at: placed.last,
    }
}

fn led(kind: LeaderKind, placed: Placed) -> Geometry {
    Geometry::Leader {
        kind,
        at: placed.first(),
        label: placed.last,
    }
}

/// The Charting Library's look: blue text, nothing behind it, no border.
pub(super) const TEXT: ToolSpec = ToolSpec::new(
    || tr!("Text"),
    TextNotes,
    Single,
    BOXED.with(Caps::TEXT_FIRST),
    || {
        let mut style = DrawingStyle::colored(BLUE, 64, false);
        style.border.color = [112, 112, 112, 255];
        style.box_width = 200.0;
        style.text.align = HorizontalAlign::Left;
        style
    },
    outline(Needs::Anchors, |placed| {
        annotated(AnnotationKind::Text, placed)
    }),
);

/// The Charting Library's look: a blue card, its marker and leader the same blue.
pub(super) const NOTE: ToolSpec = ToolSpec::new(
    || tr!("Note"),
    TextNotes,
    Points(2),
    BOXED
        .with(Caps::STROKE)
        .with(Caps::DASH)
        .with(Caps::TEXT_FIRST),
    || {
        let mut style = text_box(CARD_BLUE, BLUE);
        style.stroke.color = BLUE;
        style.stroke.width = 1.5;
        style
    },
    outline(Needs::Extent, |placed| led(LeaderKind::Note, placed)),
)
.max_text(LONG_TEXT_CHARS);

/// Not in the Charting Library: the price tag's look on a leader.
pub(super) const PRICE_NOTE: ToolSpec = ToolSpec::new(
    || tr!("Price note"),
    TextNotes,
    Points(2),
    BOXED.with(Caps::COLOR),
    || {
        let mut style = text_box(BLUE, BLUE);
        style.stroke.width = 1.5;
        style.text.bold = true;
        style
    },
    outline(Needs::Extent, |placed| led(LeaderKind::PriceNote, placed)),
);

/// Not in the Charting Library: the note's look is a blue card like its Note.
pub(super) const PIN: ToolSpec = ToolSpec::new(
    || tr!("Pin"),
    TextNotes,
    Single,
    BOXED.with(Caps::COLOR).with(Caps::COLLAPSIBLE),
    || {
        let mut style = text_box(CARD_BLUE, BLUE);
        style.border.enabled = false;
        style.stroke.color = BLUE;
        style.wrap = true;
        style.box_width = 220.0;
        style.text.align = HorizontalAlign::Left;
        // A note longer than the plot is cut at its end, so it starts at the top.
        style.text.valign = VerticalAlign::Top;
        style
    },
    outline(Needs::Anchors, |placed| {
        annotated(AnnotationKind::Pin, placed)
    }),
)
.max_text(LONG_TEXT_CHARS);

/// Not in the Charting Library: a slate card with a grey grid and light text, so it reads over
/// the candles on a dark or a light chart.
pub(super) const TABLE: ToolSpec = ToolSpec::new(
    || tr!("Table"),
    TextNotes,
    Single,
    Caps::BOX
        .with(Caps::FILL)
        .with(Caps::AUTO_TEXT)
        .with(Caps::TABLE),
    || {
        let mut style = filled([230, 234, 242, 255]);
        style.fill.color = [38, 43, 56, 235];
        style.border.enabled = true;
        style.border.color = [112, 125, 150, 255];
        style.text.size = 13.0;
        style.text.align = HorizontalAlign::Left;
        style
    },
    outline(Needs::Anchors, |placed| {
        Geometry::Table(TableData::new(placed.last))
    }),
);

pub(super) const CALLOUT: ToolSpec = ToolSpec::new(
    || tr!("Callout"),
    TextNotes,
    Points(2),
    BOXED.with(Caps::TEXT_FIRST),
    || {
        let mut style = text_box([0, 151, 167, 179], [0, 151, 167, 255]);
        style.border.width = 2.0;
        style.box_width = 200.0;
        style
    },
    outline(Needs::Extent, |placed| led(LeaderKind::Callout, placed)),
)
.max_text(LONG_TEXT_CHARS);

pub(super) const COMMENT: ToolSpec = ToolSpec::new(
    || tr!("Comment"),
    TextNotes,
    Single,
    BOXED.with(Caps::TEXT_FIRST),
    || {
        let mut style = text_box(BLUE, BLUE);
        style.text.size = 16.0;
        style
    },
    outline(Needs::Anchors, |placed| {
        annotated(AnnotationKind::Comment, placed)
    }),
);

pub(super) const PRICE_LABEL: ToolSpec = ToolSpec::new(
    || tr!("Price label"),
    TextNotes,
    Single,
    Caps::BOX.with(Caps::FILL).with(Caps::AUTO_TEXT),
    || {
        let mut style = text_box(BLUE, BLUE);
        style.text.bold = true;
        style
    },
    outline(Needs::Anchors, |placed| {
        annotated(AnnotationKind::PriceLabel, placed)
    }),
);

/// Its plate is straight above or below the anchor, never on it. The plate's colour is the fill;
/// the stem and the dot at the anchor follow it.
pub(super) const SIGNPOST: ToolSpec = ToolSpec::new(
    || tr!("Signpost"),
    TextNotes,
    Points(2),
    Caps::FILL
        .with(Caps::TEXT)
        .with(Caps::INLINE_TEXT)
        .with(Caps::TEXT_FIRST)
        .with(Caps::EMOJI),
    || {
        let mut style = text_box(BLUE, BLUE);
        style.border.enabled = false;
        style.stroke.width = 1.5;
        style.text.size = 12.0;
        style
    },
    outline(Needs::Height, |placed| Geometry::Signpost {
        anchor: placed.first(),
        label: placed.last,
    }),
);

pub(super) const FLAG_MARK: ToolSpec = ToolSpec::new(
    || tr!("Flag mark"),
    TextNotes,
    Single,
    Caps::COLOR,
    || tinted(BLUE),
    outline(Needs::Anchors, |placed| {
        annotated(AnnotationKind::FlagMark, placed)
    }),
);

/// It has no look to style, and nothing to show until a picture is chosen.
pub(super) const IMAGE: ToolSpec = ToolSpec::new(
    || tr!("Image"),
    Content,
    Single,
    Caps::CONTENT,
    DrawingStyle::default,
    None,
);

/// Its card takes its look from the theme, and what it says from the link.
pub(super) const POST: ToolSpec = ToolSpec::new(
    || tr!("Post"),
    Content,
    Single,
    Caps::CONTENT,
    DrawingStyle::default,
    None,
);
