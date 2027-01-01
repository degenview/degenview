//! Drawings on a chart: pinned to market coordinates (time and price), never to pixels, so a
//! drawing survives zoom, scroll, a resize and a timeframe switch.
//!
//! The brush and the ruler have variants of their own;
//! every other tool is one [`Drawing::Shape`] whose typed [`Geometry`] owns its anchors. Styling,
//! text and per-timeframe visibility live beside the geometry, so moving, restyling and hiding a
//! drawing never touch each other.

pub mod favorites;
pub mod filing;
pub mod groups;
pub mod layers;
pub mod market;
pub mod own;
pub mod patch;
pub mod regression;
pub mod style;
pub mod synced;
pub mod template;
pub mod tool;

mod command;
mod drawing;
mod format;
mod geometry;

pub use command::{DrawingCommand, apply_commands, moved_by};
pub use drawing::Drawing;
pub use format::{FILED_FORMAT, MARKET_FORMAT, PANE_FORMAT, lenient};
pub use geometry::{
    Anchor, AnnotationKind, ArrowDirection, Geometry, LeaderKind, PitchforkVariant,
};

/// The most vertices one drawing may hold: a safety limit on memory and rendering, far above
/// anything drawn by hand.
pub const MAX_POINTS: usize = 5_000;
/// The most characters of text one drawing may carry.
pub const MAX_TEXT_CHARS: usize = 500;
/// The most a note that is meant to hold a paragraph may carry. Far below what a synced
/// drawing may hold in one string.
pub const LONG_TEXT_CHARS: usize = 2_000;
