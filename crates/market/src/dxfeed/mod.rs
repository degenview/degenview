//! dxFeed, from the public demo or the user's own account, over dxLink (`ports::dxlink`): candles
//! and their live updates, watchlist prices, and search over dxFeed's list of instruments plus a
//! lookup of the exact symbol typed.

mod candle_stream;
mod klines;
mod quote_stream;
mod quotes;
mod search;
#[cfg(test)]
mod tests;
mod wire;

use super::catalog::Catalog;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::dxlink::{DxLink, Error};
use super::ports::http::Http;
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::info::{Caching, OlderPages, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use super::venue::streams::{CandleStream, QuoteStream};
use crate::error::{ErrorKind, ProviderError};
use degenview_market_core::DataSource;
use std::sync::Arc;
use std::time::Duration;

pub struct DxFeed {
    link: Arc<dyn DxLink>,
    clock: Arc<dyn Clock>,
    http: Arc<dyn Http>,
    instruments: Catalog<search::Instrument>,
}

impl DxFeed {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            link: context.dxlink.clone(),
            clock: context.clock.clone(),
            http: context.http.clone(),
            instruments: search::catalog(context),
        }
    }
}

fn failed(error: Error) -> ProviderError {
    let kind = match error {
        Error::Off => ErrorKind::TerminalOff,
        Error::NotSetUp => ErrorKind::MissingKey,
        Error::Unauthorized => ErrorKind::Unauthorized,
        Error::Unreachable => ErrorKind::TerminalClosed,
        Error::Silent => ErrorKind::NoData,
        Error::Refused(words) => ErrorKind::Refused(Some(words)),
    };
    ProviderError::new(DataSource::DxFeed, kind)
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::DxFeed,
    caching: Caching::Always(Duration::ZERO),
    older_pages: OlderPages::Reuse,
    pace: None,
};

impl Venue for DxFeed {
    fn info(&self) -> &'static VenueInfo {
        &INFO
    }

    fn candles(&self) -> Candles<'_> {
        Candles::Ranged(self)
    }

    fn search(&self) -> &dyn SymbolSearch {
        self
    }

    fn quotes(&self) -> Option<&dyn QuoteSource> {
        Some(self)
    }

    fn quote_stream(&self) -> Option<&dyn QuoteStream> {
        Some(self)
    }

    fn candle_stream(&self) -> Option<&dyn CandleStream> {
        Some(self)
    }
}
