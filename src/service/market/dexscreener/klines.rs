//! DEXScreener candles. It publishes none on its free tier, so they come from GeckoTerminal,
//! which indexes the same pools.

use super::DexScreener;
use crate::model::{Kline, Timeframe, VenueSymbol};
use crate::service::ProviderError;
use crate::service::market::venue::candles::{CandleRange, CandleSource};

impl CandleSource for DexScreener {
    fn fetch_klines(
        &self,
        symbol: &VenueSymbol,
        timeframe: Timeframe,
        limit: u32,
    ) -> Result<Vec<Kline>, ProviderError> {
        self.geckoterminal
            .fetch_klines(symbol.as_str(), timeframe, limit)
    }
}

impl CandleRange for DexScreener {
    fn fetch_klines_range(
        &self,
        symbol: &VenueSymbol,
        timeframe: Timeframe,
        start_ms: i64,
        end_ms: i64,
        max: usize,
    ) -> Result<Vec<Kline>, ProviderError> {
        self.geckoterminal
            .fetch_klines_range(symbol.as_str(), timeframe, start_ms, end_ms, max)
    }
}
