//! What a tool is: where it sits, how it is placed, what it offers, how it starts out and the
//! geometry it makes.

use super::ToolGroup;
use crate::model::drawings::style::DrawingStyle;
use crate::model::drawings::{Anchor, Geometry, MAX_TEXT_CHARS};

/// Everything that tells one tool from another. Each tool has one, in the file of its family.
#[derive(Clone, Copy, Debug)]
pub struct ToolSpec {
    pub label: fn() -> &'static str,
    pub group: ToolGroup,
    pub placement: Placement,
    pub caps: Caps,
    /// Its look before the user changes it (TradingView's defaults, except the Brush, which keeps
    /// the orange it has always had).
    pub style: fn() -> DrawingStyle,
    /// How its anchors make a geometry. `None` for what is more than its anchors: a stroke of the
    /// Brush and the ruler, which are drawings of their own, and a picture, a post or copied bars,
    /// whose content comes from elsewhere.
    pub(in crate::model::drawings) outline: Option<Outline>,
    /// The key that arms it with Alt (Option on a Mac), where TradingView has one.
    pub hotkey: Option<char>,
    /// The most characters of text a drawing by it may carry.
    pub max_text: usize,
}

impl ToolSpec {
    pub(super) const fn new(
        label: fn() -> &'static str,
        group: ToolGroup,
        placement: Placement,
        caps: Caps,
        style: fn() -> DrawingStyle,
        outline: Option<Outline>,
    ) -> Self {
        Self {
            label,
            group,
            placement,
            caps,
            style,
            outline,
            hotkey: None,
            max_text: MAX_TEXT_CHARS,
        }
    }

    pub(super) const fn hotkey(self, key: char) -> Self {
        Self {
            hotkey: Some(key),
            ..self
        }
    }

    pub(super) const fn max_text(self, max_text: usize) -> Self {
        Self { max_text, ..self }
    }
}

/// How a tool's geometry comes from its anchors.
#[derive(Clone, Copy, Debug)]
pub(in crate::model::drawings) struct Outline {
    /// What a finished drawing needs of its anchors, beyond their number.
    pub needs: Needs,
    /// The geometry, of any number of anchors: a preview has fewer than the finished drawing.
    /// What follows other anchors ([`Geometry::align_followers`]) is lined up after it.
    pub geometry: fn(Placed) -> Geometry,
}

/// The outline of a tool whose anchors are all there is to its geometry.
pub(super) const fn outline(needs: Needs, geometry: fn(Placed) -> Geometry) -> Option<Outline> {
    Some(Outline { needs, geometry })
}

/// What the anchors of a finished drawing must be, so that it has an extent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::model::drawings) enum Needs {
    /// Just to be there.
    Anchors,
    /// The first two on different points.
    Extent,
    /// The first two at different times.
    Duration,
    /// The first two at different prices.
    Height,
    /// Not every one on the same point.
    Spread,
    /// A position's entry, or its entry, target and stop: it is placed by the one and sized by the
    /// view into the three.
    EntryOrPosition,
}

impl Needs {
    /// Whether `anchors`, placed as `placement` says, make a finished drawing.
    pub fn met_by(self, anchors: &[Anchor], placement: Placement) -> bool {
        let sized = self == Self::EntryOrPosition && anchors.len() == 3;
        (placement.is_done_with(anchors.len()) || sized)
            && match (self, anchors) {
                (Self::Extent, [a, b, ..]) => a != b,
                (Self::Duration, [a, b, ..]) => a.time_ms != b.time_ms,
                (Self::Height, [a, b, ..]) => a.price != b.price,
                (Self::Spread, _) => anchors.windows(2).any(|pair| pair[0] != pair[1]),
                _ => true,
            }
    }
}

/// The anchors a geometry is made of: at least one, all finite. In a preview the last is the
/// pointer, which stands in for every anchor still to come.
#[derive(Clone, Copy, Debug)]
pub(in crate::model::drawings) struct Placed<'a> {
    anchors: &'a [Anchor],
    pub last: Anchor,
}

impl<'a> Placed<'a> {
    pub fn new(anchors: &'a [Anchor]) -> Option<Self> {
        let last = *anchors.last()?;
        anchors
            .iter()
            .all(Anchor::is_finite)
            .then_some(Self { anchors, last })
    }

    pub fn count(self) -> usize {
        self.anchors.len()
    }

    /// Anchor `index`, or the last one where that is not placed yet.
    pub fn at(self, index: usize) -> Anchor {
        self.anchors.get(index).copied().unwrap_or(self.last)
    }

    pub fn first(self) -> Anchor {
        self.at(0)
    }

    /// The first `count` anchors. Those still to come are on the pointer, so a preview is already
    /// the whole shape: it moves with the pointer and settles as each pivot is placed.
    pub fn pivots(self, count: usize) -> Vec<Anchor> {
        (0..count).map(|index| self.at(index)).collect()
    }

    pub fn all(self) -> Vec<Anchor> {
        self.anchors.to_vec()
    }
}

/// How a tool's anchors are placed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Placement {
    /// Press, drag, release: every sampled pointer position is a point.
    Freehand,
    /// One click.
    Single,
    /// Exactly this many anchors. Drag places the first two; clicks place the rest.
    Points(u8),
    /// Any number of vertices, each placed by a click, finished by a double-click, Enter or
    /// Escape. `closable` lets a click on the first vertex close the shape.
    Open { closable: bool },
}

impl Placement {
    /// Exactly `count` anchors, for the tools whose kind says how many.
    pub(super) const fn points(count: usize) -> Self {
        Self::Points(count as u8)
    }

    /// Whether `count` anchors are a finished drawing.
    fn is_done_with(self, count: usize) -> bool {
        match self {
            Self::Freehand => count >= 1,
            Self::Single => count == 1,
            Self::Points(points) => count == usize::from(points),
            Self::Open { .. } => count >= 2,
        }
    }
}

/// The style controls a tool offers. A tool shows exactly these in its floating toolbar and its
/// properties dialog; nothing else is drawn or editable.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Caps(u64);

impl Caps {
    pub const NONE: Self = Self(0);
    pub const COLOR: Self = Self(1);
    pub const WIDTH: Self = Self(1 << 1);
    pub const DASH: Self = Self(1 << 2);
    pub const FILL: Self = Self(1 << 3);
    pub const TEXT: Self = Self(1 << 4);
    pub const EXTEND: Self = Self(1 << 5);
    pub const MIDDLE_LINE: Self = Self(1 << 6);
    pub const ENDS: Self = Self(1 << 7);
    pub const STATS: Self = Self(1 << 8);
    pub const PRICE_LABELS: Self = Self(1 << 9);
    pub const MIDDLE_POINT: Self = Self(1 << 10);
    /// Extra lines at editable ratios (a channel's, a pitchfork's).
    pub const LEVELS: Self = Self(1 << 11);
    /// The regression trend's source, deviations and lines.
    pub const REGRESSION: Self = Self(1 << 12);
    /// Text that can be turned along, across or up the line.
    pub const ORIENTATION: Self = Self(1 << 13);
    /// A tag on the time axis.
    pub const TIME_LABEL: Self = Self(1 << 14);
    /// Text typed in place on the chart, where it sits (a line's, a note's), rather than in the
    /// dialog alone.
    pub const INLINE_TEXT: Self = Self(1 << 15);
    /// A text box: its background, border and wrapping.
    pub const BOX: Self = Self(1 << 16);
    /// Nothing without its text: placing it opens the editor, and it is added once it has some.
    pub const TEXT_FIRST: Self = Self(1 << 17);
    /// The tool writes its text itself (a price): the dialog offers the font, not the content.
    pub const AUTO_TEXT: Self = Self(1 << 18);
    /// A note that is shown only once its marker is clicked (a pin's).
    pub const COLLAPSIBLE: Self = Self(1 << 19);
    /// An emoji at the anchor, shown or not, and what it sits on.
    pub const EMOJI: Self = Self(1 << 20);
    /// A grid of editable cells: edited cell by cell, pinned to the chart or to the screen.
    pub const TABLE: Self = Self(1 << 21);
    /// Something chosen first (a picture, a link) and placed by a click; it has a Content page.
    pub const CONTENT: Self = Self(1 << 22);
    /// A chart pattern's pivot labels and the Fibonacci ratios printed between its legs.
    pub const PATTERN: Self = Self(1 << 23);
    /// An Elliott wave's degree, which writes its labels.
    pub const WAVE: Self = Self(1 << 24);
    /// A position's account, risk and quantity, its stats and its zone colours.
    pub const POSITION: Self = Self(1 << 25);
    /// A bars pattern's mode and reflections.
    pub const BARS: Self = Self(1 << 26);
    /// A ghost feed's average range, variance and candle colours.
    pub const GHOST: Self = Self(1 << 27);
    /// An anchored VWAP's source and bands.
    pub const VWAP: Self = Self(1 << 28);
    /// A volume profile's rows, value area and look.
    pub const PROFILE: Self = Self(1 << 29);
    /// What a measurer prints.
    pub const MEASURE: Self = Self(1 << 30);
    /// A position forecast's success and failure colours.
    pub const FORECAST: Self = Self(1 << 31);
    /// A Fibonacci or Gann tool's level lists and the switches of its `FibStyle`.
    pub const FIB: Self = Self(1 << 32);
    /// Colour and thickness.
    pub const STROKE: Self = Self(Self::COLOR.0 | Self::WIDTH.0);
    /// Colour, thickness and line pattern.
    pub const LINE: Self = Self(Self::STROKE.0 | Self::DASH.0);

    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// These capabilities without `other`.
    pub const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    pub const fn has(self, other: Self) -> bool {
        self.0 & other.0 == other.0 && other.0 != 0
    }

    #[cfg(test)]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}
