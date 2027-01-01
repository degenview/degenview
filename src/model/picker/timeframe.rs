//! What can be changed in the lists the timeframe picker keeps.

use degenview_market_core::Timeframe;

/// A change to the picker's lists, which the owner of the picker saves.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TimeframeEdit {
    /// List it: add a custom timeframe, or bring a removed preset back.
    Keep(Timeframe),
    /// Take it out of the picker and off the bar.
    Remove(Timeframe),
    /// Star or unstar it; a star also lists it.
    ToggleFavorite(Timeframe),
    /// Bring every removed preset back. Custom ones stay.
    RestoreDefaults,
}
