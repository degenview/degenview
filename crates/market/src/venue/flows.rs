//! What an exchange's public sockets give beyond a chart's candles: its liquidations and its
//! trades (its order book is `depth`). Only the exchanges of `degenview_market_core::exchange::Exchange` have them.

use crate::error::ProviderError;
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

/// What one message of a trade socket says.
#[derive(Debug, PartialEq)]
pub enum Heard {
    /// Trades; none for a message that is not news.
    Trades(Vec<Trade>),
    /// The exchange accepted the subscription: the market's trades arrive from here on.
    Subscribed,
    /// The exchange does not list the market.
    Unlisted,
}

/// Turns one message of a trade socket into what it says of `venue`.
pub type TradeParser = fn(ExchangeMarket, &str) -> Heard;

/// An exchange whose trades are added up into one asset's taker flow.
pub trait TakerFlowStream: Send + Sync {
    /// The trades of `asset`'s market on `market`, against USDT or the euro as
    /// `ExchangeMarket::flow_currency` says; `asset` is the name that market lists it under
    /// (`ExchangeMarket::listed_asset`), upper case letters and digits.
    fn open(&self, market: Market, asset: &str) -> (Session, TradeParser);

    /// Whether the exchange lists `ticker`'s USDT perpetual as a stock, fund, commodity or
    /// currency, not a coin. May block while the list of perpetuals is downloaded. An exchange
    /// without perpetuals lists none.
    fn lists_traditional(&self, _ticker: &str) -> Result<bool, ProviderError> {
        Ok(false)
    }

    /// Whether the socket answers a subscription. Where it does, the market counts as followed
    /// from the answer ([`Heard::Subscribed`]), not from the connection: a subscription may be
    /// refused on a socket that stays open. Where it does not, from the connection.
    fn confirms(&self) -> bool;
}
