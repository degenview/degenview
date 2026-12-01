//! What an exchange's public sockets give beyond a chart's candles: its liquidations and its
//! trades (its order book is `depth`). Only the exchanges of `degenview_market_core::exchange::Exchange` have them.

use crate::venue::socket::Session;
use degenview_market_core::exchange::{ExchangeMarket, Market};
use degenview_market_core::liquidation::Liquidation;
use degenview_market_core::taker_flow::Trade;

/// Turns one message of a liquidation socket into liquidations.
pub type LiquidationParser = fn(&str) -> Vec<Liquidation>;

/// An exchange whose forced liquidations are followed.
pub trait LiquidationStream: Send + Sync {
    /// The socket of the exchange's liquidations: one attempt. `None` when it is not yet known
    /// which markets to follow (a list that did not come); the feed asks again, until it is shut
    /// down.
    fn open(&self) -> Option<(Session, LiquidationParser)>;
}

/// Turns one message of a trade socket into trades of `venue`.
pub type TradeParser = fn(ExchangeMarket, &str) -> Vec<Trade>;

/// An exchange whose trades are added up into one asset's taker flow.
pub trait TakerFlowStream: Send + Sync {
    /// The trades of `asset`'s market on `market`, against USDT or the euro as
    /// `ExchangeMarket::flow_currency` says; `asset` is upper case letters and digits.
    fn open(&self, market: Market, asset: &str) -> (Session, TradeParser);
}
