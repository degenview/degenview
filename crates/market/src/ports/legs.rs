//! The candles of another venue's market: what a formula is made of. The app answers them as it
//! answers a chart's, through its cache and the venue's own pace.

use crate::error::{ErrorKind, ProviderError};
use crate::venue::candles::CandleRequest;
use degenview_market_core::Kline;

pub trait Legs: Send + Sync {
    /// The candles `request` names from the venue of its symbol, oldest first and normalised.
    fn candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError>;

    /// Called on the thread that asks; what it returns is run on each thread the legs are then
    /// asked from, to give it what the asking thread was allowed (waiting for a venue's budget).
    fn inherit(&self) -> Box<dyn Fn() + Send + Sync> {
        Box::new(|| {})
    }
}

/// For a context that makes no formulas.
pub struct NoLegs;

impl Legs for NoLegs {
    fn candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        Err(ProviderError::new(
            request.symbol.source(),
            ErrorKind::NoData,
        ))
    }
}
