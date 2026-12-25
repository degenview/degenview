//! Deriv's synthetic indices: prices Deriv generates itself (Volatility, Boom, Crash, Jump, Step,
//! Range Break), around the clock. The public WebSocket API, no account, key or app id.
//!
//! Its concerns are beside this file: `klines` (candles), `catalog` (the list of indices and the
//! search over it), `quotes` (watchlist prices), `candle_stream` and `quote_stream` (its live
//! feeds), and `wire` (the one question every request goes through).
//!
//! Deriv has no HTTP address for market data, so requests are asked over a socket
//! (`ports::socket`). Candles carry no volume.
//!
//! Limits, measured 2026-12-18: an address may ask 220 questions a minute, and 30 of those that
//! reach candles more than 60 days old; a connection carries 50 subscriptions; a candle answer
//! holds at most 2,000 candles; history reaches back about a year.

mod candle_stream;
mod catalog;
mod klines;
mod quote_stream;
mod quotes;
#[cfg(test)]
mod tests;
mod wire;

use self::catalog::ListedIndex;
use super::catalog::Catalog;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::http::Pace;
use super::ports::socket::Socket;
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::info::{Caching, OlderPages, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use super::venue::streams::{CandleStream, QuoteStream};
use degenview_market_core::{DataSource, Listing};
use std::sync::Arc;
use std::time::Duration;

pub struct Deriv {
    socket: Arc<dyn Socket>,
    clock: Arc<dyn Clock>,
    /// The indices, downloaded at most once a day.
    catalog: Catalog<ListedIndex>,
}

impl Deriv {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            socket: context.socket.clone(),
            clock: context.clock.clone(),
            catalog: Catalog::new(Listing::spot(DataSource::Deriv), "catalog_deriv", context),
        }
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Deriv,
    // A year of hourly candles is five answers, so a held series is refreshed by its last few.
    caching: Caching::Always(Duration::ZERO),
    older_pages: OlderPages::Reuse,
    pace: Some(Pace::Deriv),
};

impl Venue for Deriv {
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

    fn candle_stream(&self) -> Option<&dyn CandleStream> {
        Some(self)
    }

    fn quote_stream(&self) -> Option<&dyn QuoteStream> {
        Some(self)
    }
}
