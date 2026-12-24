//! MetaTrader 5: the markets of the user's own broker, read from the terminal running on this
//! computer (`ports::terminal`). Only what is asked for is read: a chart's newest bars, older
//! pages as it is scrolled back, the price of a watched row. The terminal keeps what it has
//! downloaded, so nothing is kept here.

mod klines;
mod quotes;
mod search;
#[cfg(test)]
mod tests;

use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::terminal::{Error, Terminal};
use super::venue::Venue;
use super::venue::candles::{Candles, KeptCandles};
use super::venue::info::{Caching, OlderPages, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use crate::error::{ErrorKind, ProviderError};
use degenview_market_core::DataSource;
use std::sync::Arc;
use std::time::Duration;

pub struct MetaTrader {
    terminal: Arc<dyn Terminal>,
    clock: Arc<dyn Clock>,
}

impl MetaTrader {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            terminal: context.terminal.clone(),
            clock: context.clock.clone(),
        }
    }
}

fn failed(error: Error) -> ProviderError {
    let kind = match error {
        Error::Off => ErrorKind::TerminalOff,
        Error::Closed => ErrorKind::TerminalClosed,
        Error::Busy => ErrorKind::Downloading,
        Error::UnknownSymbol => ErrorKind::UnknownSymbol,
        Error::NoHistory => ErrorKind::NoData,
        Error::Failed(words) => ErrorKind::Refused(Some(words)),
    };
    ProviderError::new(DataSource::MetaTrader, kind)
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::MetaTrader,
    // A chart opens with thousands of bars; a refresh reads the newest only.
    caching: Caching::Always(Duration::ZERO),
    // The terminal fills its history as it is asked, so a short or empty answer may not last.
    older_pages: OlderPages::Refetch,
    pace: None,
};

impl Venue for MetaTrader {
    fn info(&self) -> &'static VenueInfo {
        &INFO
    }

    fn candles(&self) -> Candles<'_> {
        Candles::Ranged(self)
    }

    fn kept(&self) -> Option<&dyn KeptCandles> {
        Some(self)
    }

    fn search(&self) -> &dyn SymbolSearch {
        self
    }

    fn quotes(&self) -> Option<&dyn QuoteSource> {
        Some(self)
    }
}
