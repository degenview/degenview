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

    /// The source that lists its markets; the inverse of [`Self::of`].
    pub fn source(self) -> DataSource {
        match self {
            Self::Binance => DataSource::Binance,
            Self::Bybit => DataSource::Bybit,
            Self::Bitvavo => DataSource::Bitvavo,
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

/// Where an exchange lists a coin under another name than the ticker the coin lists know it by,
/// as (exchange, market, coin, listed name), checked against the listings on 2026-12-20. Bitvavo's
/// `LUNA` is Luna Classic and its `LUNA2` the new Terra, which is `LUNA2` on the futures too; a
/// cheap coin's market may count it in thousands or more.
#[rustfmt::skip]
const OWN_LISTINGS: [(Exchange, Market, &str, &str); 37] = {
    use Exchange::{Binance, Bitvavo, Bybit};
    use Market::{Perpetual, Spot};
    [
        (Bitvavo, Spot, "LUNC", "LUNA"),
        (Bitvavo, Spot, "LUNA", "LUNA2"),
        (Binance, Spot, "BABYDOGE", "1MBABYDOGE"),
        (Binance, Spot, "CAT", "1000CAT"),
        (Binance, Spot, "CHEEMS", "1000CHEEMS"),
        (Binance, Spot, "SATS", "1000SATS"),
        (Binance, Perpetual, "BABYDOGE", "1MBABYDOGE"),
        (Binance, Perpetual, "BONK", "1000BONK"),
        (Binance, Perpetual, "CAT", "1000CAT"),
        (Binance, Perpetual, "CHEEMS", "1000CHEEMS"),
        (Binance, Perpetual, "FLOKI", "1000FLOKI"),
        (Binance, Perpetual, "LUNA", "LUNA2"),
        (Binance, Perpetual, "LUNC", "1000LUNC"),
        (Binance, Perpetual, "MOG", "1000000MOG"),
        (Binance, Perpetual, "PEPE", "1000PEPE"),
        (Binance, Perpetual, "RATS", "1000RATS"),
        (Binance, Perpetual, "SATS", "1000SATS"),
        (Binance, Perpetual, "SHIB", "1000SHIB"),
        (Binance, Perpetual, "XEC", "1000XEC"),
        (Bybit, Perpetual, "BABYDOGE", "1000000BABYDOGE"),
        (Bybit, Perpetual, "BONK", "1000BONK"),
        (Bybit, Perpetual, "BTT", "1000BTT"),
        (Bybit, Perpetual, "CAT", "1000CAT"),
        (Bybit, Perpetual, "FLOKI", "1000FLOKI"),
        (Bybit, Perpetual, "LUNA", "LUNA2"),
        (Bybit, Perpetual, "LUNC", "1000LUNC"),
        (Bybit, Perpetual, "MOG", "1000000MOG"),
        (Bybit, Perpetual, "NEIROCTO", "1000NEIROCTO"),
        (Bybit, Perpetual, "NEX", "10000NEX"),
        (Bybit, Perpetual, "PEPE", "1000PEPE"),
        (Bybit, Perpetual, "RATS", "1000RATS"),
        (Bybit, Perpetual, "SATS", "10000SATS"),
        (Bybit, Perpetual, "SHIB", "SHIB1000"),
        (Bybit, Perpetual, "TAG", "1000TAG"),
        (Bybit, Perpetual, "TOSHI", "1000TOSHI"),
        (Bybit, Perpetual, "TURBO", "1000TURBO"),
        (Bybit, Perpetual, "XEC", "1000XEC"),
    ]
};

impl Exchange {
    /// The ticker of the coin this exchange lists as `listed`.
    pub fn coin_of(self, listed: &str) -> &str {
        OWN_LISTINGS
            .iter()
            .find(|(exchange, _, _, name)| *exchange == self && *name == listed)
            .map_or(listed, |(_, _, coin, _)| *coin)
    }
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

    /// The name this market lists `coin` under.
    pub fn listed_asset(self, coin: &str) -> &str {
        OWN_LISTINGS
            .iter()
            .find(|(exchange, market, name, _)| {
                *exchange == self.exchange && *market == self.market && *name == coin
            })
            .map_or(coin, |(_, _, _, listed)| *listed)
    }

    /// What the market's trades are priced in.
    pub const fn flow_currency(self) -> FlowCurrency {
        match self.exchange {
            Exchange::Binance | Exchange::Bybit => FlowCurrency::Dollar,
            Exchange::Bitvavo => FlowCurrency::Euro,
        }
    }
}
