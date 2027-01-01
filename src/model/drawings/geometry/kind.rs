//! Which of several alike tools a geometry is, where the tools share one.

use crate::i18n::tr;
use crate::model::drawings::tool::Tool;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ArrowDirection {
    Up,
    Down,
}

/// The text and note tools that sit on one anchor.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationKind {
    /// A box of text with its top-left corner on the anchor.
    Text,
    /// A speech bubble whose tail points at the anchor.
    Comment,
    /// The price at the anchor, in a tag that points at it.
    PriceLabel,
    /// A small flag on a pole planted at the anchor.
    FlagMark,
    /// A pin planted at the anchor; its note opens when the pin is clicked.
    Pin,
}

impl AnnotationKind {
    pub const fn tool(self) -> Tool {
        match self {
            Self::Text => Tool::Text,
            Self::Comment => Tool::Comment,
            Self::PriceLabel => Tool::PriceLabel,
            Self::FlagMark => Tool::FlagMark,
            Self::Pin => Tool::Pin,
        }
    }
}

/// The note tools that point from a label at an anchor.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LeaderKind {
    /// A card joined to its anchor by a leader line ending in a dot.
    Note,
    /// The same with the price of the anchor written first.
    PriceNote,
    /// A speech bubble whose tail points at the anchor.
    Callout,
}

impl LeaderKind {
    pub const fn tool(self) -> Tool {
        match self {
            Self::Note => Tool::Note,
            Self::PriceNote => Tool::PriceNote,
            Self::Callout => Tool::Callout,
        }
    }
}

/// Which Andrews pitchfork a [`Geometry::Pitchfork`] is.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PitchforkVariant {
    /// The median runs from P1 through the middle of P2 and P3.
    #[default]
    Standard,
    /// As Standard, but from P1's time at the price halfway between P1 and P2.
    Schiff,
    /// As Standard, but from the middle of P1 and P2 in both time and price.
    ModifiedSchiff,
    /// From the middle of P1 and P2 to P3, with the levels measured across P1 and P2.
    Inside,
}

impl PitchforkVariant {
    pub const ALL: [Self; 4] = [
        Self::Standard,
        Self::Schiff,
        Self::ModifiedSchiff,
        Self::Inside,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => tr!("Original"),
            Self::Schiff => tr!("Schiff"),
            Self::ModifiedSchiff => tr!("Modified Schiff"),
            Self::Inside => tr!("Inside"),
        }
    }

    pub const fn tool(self) -> Tool {
        match self {
            Self::Standard => Tool::Pitchfork,
            Self::Schiff => Tool::SchiffPitchfork,
            Self::ModifiedSchiff => Tool::ModifiedSchiffPitchfork,
            Self::Inside => Tool::InsidePitchfork,
        }
    }
}
