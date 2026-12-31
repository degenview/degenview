//! What a market's charts give an indicator to work from.

/// Ordered from least to most: a market that gives more serves every indicator that needs less.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum IndicatorFeed {
    /// Nothing to study.
    Nothing,
    /// One value per bar: no highs, no lows, no volume.
    Values,
    /// Whole bars, with volume where the market reports it.
    Bars,
}
