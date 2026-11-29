//! An exchange's order book: the sockets and look-ups the depth feed follows a market with. The
//! feed (`service::depth`) holds a `dyn DepthVenue` and never knows which exchange it runs on.

use crate::model::depth::{BookSync, Event, Price, Snapshot};
use crate::model::exchange::Market;
use crate::service::market::ports::http;
use crate::service::market::venue::socket::Session;
use serde_json::Value;

/// An exchange whose order book the depth panel follows.
pub trait DepthSource: Send + Sync {
    /// How the book of `market` is followed.
    fn book(&self, market: Market) -> Box<dyn DepthVenue + '_>;
}

/// The sockets of one market, with whatever must be sent once connected.
pub struct Sessions {
    /// The order book, and the trades where one socket carries both. The book is only as good as
    /// this one: it going down lets the book go.
    pub book: Session,
    /// The trades, from an exchange that serves them apart. It going down costs only trades.
    pub trades: Option<Session>,
}

/// What a depth feed needs of an exchange's market.
pub trait DepthVenue: Send + Sync {
    /// The sockets for the market `symbol` (the exchange's own name for it).
    fn sessions(&self, symbol: &str) -> Sessions;

    /// The smallest step the market's price moves in.
    fn tick_size(&self, symbol: &str) -> Result<Price, DepthError>;

    /// The rules that judge this exchange's book updates. Which book protocol an exchange speaks
    /// is stated here and nowhere else.
    fn book_sync(&self) -> Box<dyn BookSync>;

    /// The whole book, fetched over REST. Called only while the venue's [`BookSync`] says it
    /// `needs_snapshot`; a venue whose socket sends its own snapshots answers
    /// [`DepthError::Unsupported`] and is never asked.
    fn snapshot(&self, symbol: &str) -> Result<Snapshot, DepthError>;

    /// What one message of the socket says; nothing for a message that is not news (an
    /// acknowledgement, a heartbeat, another topic).
    fn parse(&self, text: &str) -> Vec<Event>;
}

/// Why a look-up a depth feed needs before it can start did not give an answer.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum DepthError {
    #[error("{0}")]
    Http(#[from] http::Error),
    #[error("unexpected reply from the exchange: {0}")]
    Parse(&'static str),
    #[error("the exchange does not list {0}")]
    UnknownSymbol(String),
    #[error("the exchange has no book snapshot to fetch")]
    Unsupported,
}

/// The shape exchanges send a side of the book in: `[["59090.00","0.283"],…]`, price and size as
/// decimal strings. The levels `value` lists; `None` when it is not a list of price and size
/// pairs, so that a damaged message is dropped whole rather than half applied.
pub fn parse_levels(value: &Value) -> Option<Vec<(Price, f64)>> {
    value
        .as_array()?
        .iter()
        .map(|level| {
            let price = Price::parse(level.get(0)?.as_str()?)?;
            let size = level.get(1)?.as_str()?.parse::<f64>().ok()?;
            (size >= 0.0).then_some((price, size))
        })
        .collect()
}
