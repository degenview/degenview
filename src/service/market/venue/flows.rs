//! What an exchange's public sockets give beyond a chart's candles: its order book, its
//! liquidations and its trades. Only the exchanges of `model::exchange::Exchange` have them.

use crate::model::exchange::{Market, Venue};
use crate::model::liquidation::Liquidation;
use crate::model::taker_flow::Trade;
use crate::service::depth::DepthVenue;
use crate::service::net::ws::Session;
use crate::service::stream::Worker;

/// An exchange whose order book the depth panel follows.
pub trait DepthSource: Send + Sync {
    /// How the book of `market` is followed.
    fn book(&self, market: Market) -> Box<dyn DepthVenue>;
}

/// Turns one message of a liquidation socket into liquidations.
pub type LiquidationParser = fn(&str) -> Vec<Liquidation>;

/// An exchange whose forced liquidations are followed.
pub trait LiquidationStream: Send + Sync {
    /// The socket of the exchange's liquidations, once it is known which markets to follow; `None`
    /// when the feed was shut down first.
    fn open(&self, worker: &Worker) -> Option<(Session, LiquidationParser)>;
}

/// Turns one message of a trade socket into trades of `venue`.
pub type TradeParser = fn(Venue, &str) -> Vec<Trade>;

/// An exchange whose trades are added up into one asset's taker flow.
pub trait TakerFlowStream: Send + Sync {
    /// The trades of the `{asset}USDT` market of `market`; `asset` is upper case letters and
    /// digits.
    fn open(&self, market: Market, asset: &str) -> (Session, TradeParser);
}
