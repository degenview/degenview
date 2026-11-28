//! A venue's candles: the newest of a market, and, where its API takes one, a time range.

use crate::model::{Kline, Timeframe, VenueSymbol};
use crate::service::ProviderError;

pub trait CandleSource: Send + Sync {
    fn fetch_klines(
        &self,
        symbol: &VenueSymbol,
        timeframe: Timeframe,
        limit: u32,
    ) -> Result<Vec<Kline>, ProviderError>;
}

/// A venue whose candle endpoint takes a time range. One that does not has no such capability
/// (`Venue::candle_range` is `None`), so asking it is one refusal, made where it is asked.
pub trait CandleRange: Send + Sync {
    /// Candles that open in `[start_ms, end_ms)`, oldest first, at most `max` of them (the newest
    /// if there are more).
    fn fetch_klines_range(
        &self,
        symbol: &VenueSymbol,
        timeframe: Timeframe,
        start_ms: i64,
        end_ms: i64,
        max: usize,
    ) -> Result<Vec<Kline>, ProviderError>;
}
