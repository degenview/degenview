//! What the symbols of a data preset trade like, which says where a day starts and ends. Shared by
//! the presets that write a source for a provider's candles (dxFeed, Twelve Data).

use degenview_data_core::SessionCalendar;

/// What the symbols trade like, which says where a day starts and ends.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Market {
    UsStocks,
    Forex,
    Futures,
    AroundTheClock,
}

impl Market {
    pub const ALL: [Market; 4] = [
        Market::UsStocks,
        Market::Forex,
        Market::Futures,
        Market::AroundTheClock,
    ];

    pub fn calendar(self) -> SessionCalendar {
        match self {
            Market::UsStocks => SessionCalendar::UsEquities,
            Market::Forex => SessionCalendar::Forex,
            Market::Futures => SessionCalendar::Futures,
            Market::AroundTheClock => SessionCalendar::Continuous,
        }
    }

    pub fn time_zone(self) -> &'static str {
        match self {
            Market::UsStocks => "America/New_York",
            Market::Forex | Market::Futures | Market::AroundTheClock => "UTC",
        }
    }
}
