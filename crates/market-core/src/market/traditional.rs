//! Perpetuals of stocks, funds, commodities and currencies, listed by crypto exchanges under
//! tickers that coins also carry (`CAT`, `ON`, `META`). Nothing in such a market's name says which
//! it is: only its exchange's listing does.

use super::source::DataSource;
use crate::exchange::Market;
use crate::market::grammar::perpetual::split_market;
use serde::{Deserialize, Serialize};

/// What a perpetual that is not a coin's is, as far as its exchange's listing says. It never
/// takes a coin's name or artwork.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraditionalAsset {
    /// The US ticker of its company or fund, which its artwork is filed under. None for a
    /// commodity, a currency pair or a share listed elsewhere.
    pub us_ticker: Option<String>,
    /// What it is called, where that is known.
    pub name: Option<String>,
}

impl DataSource {
    /// Whether `symbol` is a perpetual on an exchange that lists perpetuals of traditional assets
    /// beside coins, so that only the listing says which it is.
    pub fn may_be_traditional(self, symbol: &str) -> bool {
        matches!(
            self,
            Self::Binance | Self::Bybit | Self::Bitget | Self::BingX
        ) && split_market(symbol).1 == Market::Perpetual
    }
}
