//! An exchange whose public sockets the app follows (`degenview_market_core::exchange::Exchange`): what it gives
//! beyond candles and prices, all three at once. An exchange with one of them and not the others
//! is not one, so a venue that is one says so by [`Venue::exchange`](super::Venue::exchange) and
//! nothing asks for a part of it that may be missing.

use super::depth::DepthSource;
use super::flows::{LiquidationStream, TakerFlowStream};

pub trait ExchangeVenue: Send + Sync {
    /// The order book of its markets.
    fn depth(&self) -> &dyn DepthSource;

    /// Its forced liquidations.
    fn liquidations(&self) -> &dyn LiquidationStream;

    /// Its trades, to add up into an asset's taker flow.
    fn taker_flow(&self) -> &dyn TakerFlowStream;
}
