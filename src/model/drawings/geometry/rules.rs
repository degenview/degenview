//! What a geometry can be: which coordinates it reads, which follow others, and when it is valid.

use super::{Anchor, Geometry};
use crate::model::drawings::MAX_POINTS;
use crate::model::forecast::measure::MeasureKind;
use crate::model::pattern::cycle::CycleKind;

impl Geometry {
    /// Which parts of anchor `index` mean something, as `(time, price)`. The others are where
    /// a handle was left and are never read, so the Coordinates tab does not offer them.
    pub fn reads(&self, index: usize) -> (bool, bool) {
        match (self, index) {
            (Self::HorizontalLine { .. }, _) | (Self::FlatChannel { .. }, 2) => (false, true),
            (Self::VerticalLine { .. }, _)
            | (Self::Regression { .. }, _)
            | (Self::DisjointChannel { .. }, 3) => (true, false),
            // A signpost's plate stays on its anchor's bar: only its height is the user's.
            (Self::Signpost { .. }, 1) => (false, true),
            // A position's stop is under its target: only its price is its own.
            (Self::Position { .. }, 2) => (false, true),
            // A time cycle's baseline is one price: the end of its first cycle is only a time.
            (
                Self::Cycle {
                    kind: CycleKind::TimeCycles,
                    ..
                },
                1,
            ) => (true, false),
            // What a VWAP or a profile reads is the bar, not the price the handle was left at.
            (Self::Vwap { .. } | Self::AnchoredProfile { .. } | Self::FixedProfile { .. }, _) => {
                (true, false)
            }
            (
                Self::Measure {
                    kind: MeasureKind::Date,
                    ..
                },
                _,
            ) => (true, false),
            _ => (true, true),
        }
    }

    /// `self`, just edited from `original`, brought back to what its tool can be: a horizontal
    /// line keeps its time and a vertical one its price (the handle slid along the line), and
    /// the parts that follow other anchors are lined up again.
    pub fn constrain(&mut self, original: &Self) {
        match (&mut *self, original) {
            (Self::HorizontalLine { at }, Self::HorizontalLine { at: before }) => {
                at.time_ms = before.time_ms;
            }
            (Self::VerticalLine { at }, Self::VerticalLine { at: before }) => {
                at.price = before.price;
            }
            _ => {}
        }
        self.align_followers();
    }

    /// Puts each time (or price) that follows other anchors back where they are: a flat
    /// channel's level edge in the middle of the sloped one, a signpost's plate on its anchor's
    /// bar, a position's stop under its target and a time cycle's end at its start's price.
    /// Handles are drawn at these.
    pub(in crate::model::drawings) fn align_followers(&mut self) {
        match self {
            Self::FlatChannel { a, b, c } => {
                c.time_ms = a.time_ms / 2 + b.time_ms / 2 + (a.time_ms % 2 + b.time_ms % 2) / 2;
            }
            Self::Signpost { anchor, label } => label.time_ms = anchor.time_ms,
            Self::Position { target, stop, .. } => stop.time_ms = target.time_ms,
            // Both ends of a time cycle are on its baseline, at the first one's price, as in
            // TradingView: the second handle slides along it and the arcs always rise from it.
            Self::Cycle {
                kind: CycleKind::TimeCycles,
                a,
                b,
            } => b.price = a.price,
            _ => {}
        }
    }

    /// Whether the geometry is one a tool could have drawn: finite coordinates, enough
    /// vertices and not an absurd number of them.
    pub fn is_valid(&self) -> bool {
        let anchors = self.anchors();
        let enough = match self {
            Self::Highlighter { .. } => !anchors.is_empty(),
            Self::Path { .. } => anchors.len() >= 2,
            Self::Polyline { closed, .. } => anchors.len() >= if *closed { 3 } else { 2 },
            Self::Table(table) => table.is_valid(),
            Self::Image(image) => image.is_valid(),
            Self::Card { card, .. } => card.is_valid(),
            // A pattern or a wave has its tool's number of pivots and no other.
            Self::Fib { kind, .. } => anchors.len() == kind.points(),
            Self::Gann { kind, .. } => anchors.len() == kind.points(),
            Self::Pattern { kind, .. } => anchors.len() == kind.points(),
            Self::Wave { kind, .. } => anchors.len() == kind.points(),
            Self::Bars(pattern) => pattern.is_valid(),
            _ => true,
        };
        enough && anchors.len() <= MAX_POINTS && anchors.iter().all(Anchor::is_finite)
    }
}
