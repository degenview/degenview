//! Which exchange and which of its markets a feed is about. Liquidations, taker flow and the order
//! book all name their sources this way, so adding an exchange starts here. [`Market`] is also
//! which market a chart's instrument is (`InstrumentId::market`).

use crate::model::DataSource;
use serde::{Deserialize, Serialize};

/// An exchange whose public sockets the app follows.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Exchange {
    Binance,
    Bybit,
}

impl Exchange {
    pub fn name(self) -> &'static str {
        match self {
            Self::Binance => "Binance",
            Self::Bybit => "Bybit",
        }
    }

    /// The exchange behind `source`, when its public sockets are followed.
    pub fn of(source: DataSource) -> Option<Self> {
        match source {
            DataSource::Binance => Some(Self::Binance),
            DataSource::Bybit => Some(Self::Bybit),
            _ => None,
        }
    }
}

/// Spot or the perpetual contract of the same asset.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub enum Market {
    #[default]
    Spot,
    Perpetual,
}

/// One market of an asset on one exchange.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ExchangeMarket {
    pub exchange: Exchange,
    pub market: Market,
}

impl ExchangeMarket {
    /// Every venue, in the order a panel lists them.
    pub const ALL: [Self; 4] = [
        Self::new(Exchange::Binance, Market::Spot),
        Self::new(Exchange::Binance, Market::Perpetual),
        Self::new(Exchange::Bybit, Market::Spot),
        Self::new(Exchange::Bybit, Market::Perpetual),
    ];

    pub const fn new(exchange: Exchange, market: Market) -> Self {
        Self { exchange, market }
    }
}
