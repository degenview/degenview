//! The magnet, which every tool is placed with.

use crate::i18n::tr;
use serde::{Deserialize, Serialize};

/// How a drawing's anchors snap to the bars' open, high, low and close.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MagnetMode {
    #[default]
    Off,
    /// Snaps only when the pointer is already near a price of the bar.
    Weak,
    /// Always snaps to the nearest price of the nearest bar.
    Strong,
}

impl MagnetMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => tr!("Magnet off"),
            Self::Weak => tr!("Weak magnet"),
            Self::Strong => tr!("Strong magnet"),
        }
    }

    /// The next mode when the toolbar button is clicked.
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::Weak,
            Self::Weak => Self::Strong,
            Self::Strong => Self::Off,
        }
    }

    /// The mode in force while the invert key (Ctrl/⌘) is held: it turns the magnet on when it is
    /// off (weak) and off when it is on.
    pub const fn inverted(self, held: bool) -> Self {
        match (held, self) {
            (false, mode) => mode,
            (true, Self::Off) => Self::Weak,
            (true, _) => Self::Off,
        }
    }
}
