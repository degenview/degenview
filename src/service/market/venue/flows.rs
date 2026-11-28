//! What an exchange's public sockets give beyond a chart's candles: its liquidations and its
//! trades (its order book is `depth`). Only the exchanges of `model::exchange::Exchange` have them.

use crate::model::exchange::{ExchangeMarket, Market};
use crate::model::liquidation::Liquidation;
use crate::model::taker_flow::Trade;
use crate::service::net::ws::Session;
use std::sync::atomic::AtomicBool;

/// Turns one message of a liquidation socket into liquidations.
pub type LiquidationParser = fn(&str) -> Vec<Liquidation>;

/// An exchange whose forced liquidations are followed.
pub trait LiquidationStream: Send + Sync {
    /// The socket of the exchange's liquidations, once it is known which markets to follow; `None`
    /// when the feed was shut down (`shutdown` set) first.
    fn open(&self, shutdown: &AtomicBool) -> Option<(Session, LiquidationParser)>;
}

/// Turns one message of a trade socket into trades of `venue`.
pub type TradeParser = fn(ExchangeMarket, &str) -> Vec<Trade>;

/// An exchange whose trades are added up into one asset's taker flow.
pub trait TakerFlowStream: Send + Sync {
    /// The trades of the `{asset}USDT` market of `market`; `asset` is upper case letters and
    /// digits.
    fn open(&self, market: Market, asset: &str) -> (Session, TradeParser);
}
