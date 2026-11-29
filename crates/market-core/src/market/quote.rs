//! What a venue says about one market's price, before the app turns it into a watchlist row.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VolumeKind {
    QuoteCurrency,
    Shares,
    Base,
}

/// A provider's answer for one market, before it becomes a row value. Mirrors the
/// Swift `SourceQuote`: only what the quote endpoints really return.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SourceQuote {
    pub price: f64,
    pub previous_day_price: Option<f64>,
    pub volume_24h: Option<f64>,
    pub volume_kind: Option<VolumeKind>,
    pub timestamp_ms: Option<i64>,
}
