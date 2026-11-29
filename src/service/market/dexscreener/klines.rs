//! DEXScreener candles. It publishes none on its free tier, so they come from GeckoTerminal,
//! which indexes the same pools.

use super::DexScreener;
use crate::model::Kline;
use crate::service::market::error::ProviderError;
use crate::service::market::venue::candles::{CandleRequest, CandleSource};

impl CandleSource for DexScreener {
    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        self.geckoterminal.fetch_candles(request)
    }
}
