//! Which exchange and which of its markets a feed is about. Liquidations, taker flow and the order
//! book all name their sources this way, so adding an exchange starts here. [`Market`] is also
//! which market a chart's instrument is (`InstrumentId::market`).

use crate::DataSource;
use serde::{Deserialize, Serialize};

/// An exchange whose public sockets the app follows.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Exchange {
    Binance,
    Bybit,
    Bitvavo,
}

impl Exchange {
    pub fn name(self) -> &'static str {
        match self {
            Self::Binance => "Binance",
            Self::Bybit => "Bybit",
            Self::Bitvavo => "Bitvavo",
        }
    }

    /// The exchange behind `source`, when its public sockets are followed.
    pub fn of(source: DataSource) -> Option<Self> {
        match source {
            DataSource::Binance => Some(Self::Binance),
            DataSource::Bybit => Some(Self::Bybit),
            DataSource::Bitvavo => Some(Self::Bitvavo),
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
    /// The markets whose trades are added into an asset's taker flow, in the order a panel lists
    /// them. They are priced in dollars, which a euro exchange's trades are not, so Bitvavo has
    /// no market here.
    pub const TAKER_FLOW: [Self; 4] = [
        Self::new(Exchange::Binance, Market::Spot),
        Self::new(Exchange::Binance, Market::Perpetual),
        Self::new(Exchange::Bybit, Market::Spot),
        Self::new(Exchange::Bybit, Market::Perpetual),
    ];

    pub const fn new(exchange: Exchange, market: Market) -> Self {
        Self { exchange, market }
    }
}
