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

/// What a taker flow market's trades are priced in.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FlowCurrency {
    /// A dollar coin (USDT), taken as dollars.
    Dollar,
    /// Euros, converted to dollars before they are added up.
    Euro,
}

/// One market of an asset on one exchange.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ExchangeMarket {
    pub exchange: Exchange,
    pub market: Market,
}

impl ExchangeMarket {
    /// The markets whose trades are added into an asset's taker flow, in the order a panel lists
    /// them.
    pub const TAKER_FLOW: [Self; 5] = [
        Self::new(Exchange::Binance, Market::Spot),
        Self::new(Exchange::Binance, Market::Perpetual),
        Self::new(Exchange::Bybit, Market::Spot),
        Self::new(Exchange::Bybit, Market::Perpetual),
        Self::new(Exchange::Bitvavo, Market::Spot),
    ];

    pub const fn new(exchange: Exchange, market: Market) -> Self {
        Self { exchange, market }
    }

    /// What the market's trades are priced in.
    pub const fn flow_currency(self) -> FlowCurrency {
        match self.exchange {
            Exchange::Binance | Exchange::Bybit => FlowCurrency::Dollar,
            Exchange::Bitvavo => FlowCurrency::Euro,
        }
    }
}
