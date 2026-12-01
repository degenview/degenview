//! An exchange whose public sockets the app follows (`degenview_market_core::exchange::Exchange`): what it gives
//! beyond candles and prices. Every one has an order book; its forced liquidations and its part in
//! an asset's taker flow are capabilities of their own, `None` where it has none (a spot exchange
//! liquidates nobody). A venue that is one says so by [`Venue::exchange`](super::Venue::exchange).

use super::depth::DepthSource;
use super::flows::{LiquidationStream, TakerFlowStream};

pub trait ExchangeVenue: Send + Sync {
    /// The order book of its markets.
    fn depth(&self) -> &dyn DepthSource;

    /// Its forced liquidations.
    fn liquidations(&self) -> Option<&dyn LiquidationStream>;

    /// Its trades, to add up into an asset's taker flow: only for an exchange whose markets
    /// `ExchangeMarket::TAKER_FLOW` lists.
    fn taker_flow(&self) -> Option<&dyn TakerFlowStream>;
}
