//! What the card is told of the market it draws: how its prices are written, whether it trades
//! volume, and the prices and words the workspace reads beside the candles. The card draws these
//! and looks none of them up.

use super::*;

/// The market on the chart, as the workspace last described it.
pub(super) struct MarketFacts {
    /// The places its prices are quoted in (`DataSource::quoted_decimals`).
    pub(super) quoted_decimals: Option<u8>,
    /// Whether its prices are written in units (`DataSource::quoted_in_units`).
    pub(super) quoted_in_units: bool,
    /// What one point of it is worth (`DataSource::money_point_value`), which a position drawing
    /// sizes by.
    pub(super) money_point_value: f64,
    /// Whether it has volume at the timeframe asked for ([`DataSource::provides_volume`]), told by
    /// the fetch that asks.
    pub(super) has_volume: bool,
    /// The user's series has had nothing new for longer than it says it may.
    pub(super) stale: bool,
    /// The time the forming bar has left, which the workspace works out each frame from the
    /// chart's data and the clock. The card draws it and never looks at either.
    pub(super) countdown: Option<Countdown>,
    /// The extended-hours price of a stock, which the workspace reads from the quote book.
    /// Drawn as a second price tag; not part of a replayed chart.
    pub(super) extended: Option<ExtendedQuote>,
    /// What a stock is listed as (company, exchange), which the workspace reads from its listing
    /// book. Names the market in the header, as TradingView does.
    pub(super) listing: Option<StockListing>,
}

impl Default for MarketFacts {
    fn default() -> Self {
        Self {
            quoted_decimals: None,
            quoted_in_units: false,
            money_point_value: 1.0,
            // Until a fetch says otherwise.
            has_volume: true,
            stale: false,
            countdown: None,
            extended: None,
            listing: None,
        }
    }
}

impl MarketFacts {
    /// Takes how `source` writes and sizes the prices of `symbol`.
    pub(super) fn quote_as(&mut self, source: DataSource, symbol: &str) {
        self.quoted_decimals = source.quoted_decimals(symbol);
        self.quoted_in_units = source.quoted_in_units(symbol);
        self.money_point_value = source.money_point_value(symbol);
    }
}
