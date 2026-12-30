//! Tiingo's forex API: currency pairs, metals and index CFDs, on the free plan (an API token,
//! Settings ▸ Market Data ▸ Tiingo). The plan allows 50 requests an hour, 1,000 a day and 1 GB a month, so
//! nothing is drawn straight from a request: every pair's half hours are kept for good in the
//! archive (`ports::archive`), and charts of any length are folded from there on the forex trading
//! day (`Grid::Forex`). How the archive is filled and kept current is `history`; the socket's
//! quotes extend the forming half hour (`ticks`).
//!
//! Its concerns are beside this file: `wire` (the token, the endpoints, the shapes), `history`
//! (what is downloaded, and when), `klines` (charts), `ticks` (the socket's quotes, kept),
//! `candle_stream` and `quote_stream` (the socket), `quotes` (watchlist prices) and `catalog` (the
//! instrument list and the search over it).

mod candle_stream;
mod catalog;
mod history;
mod klines;
mod quote_stream;
mod quotes;
#[cfg(test)]
mod tests;
mod ticks;
mod wire;

pub use history::{CORE_PAIRS, Filled};

use self::history::History;
use self::ticks::Ticks;
use self::wire::Api;
use super::ports::context::MarketContext;
use super::ports::credentials::Credentials;
use super::ports::http::Pace;
use super::venue::Venue;
use super::venue::candles::{Candles, KeptCandles};
use super::venue::info::{Caching, OlderPages, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use super::venue::streams::{CandleStream, QuoteStream};
use crate::error::ProviderError;
use degenview_market_core::{DataSource, Timeframe};
use std::sync::Arc;
use std::time::Duration;

/// The one candle length Tiingo is asked for and kept in.
const HALF_HOUR: Timeframe = Timeframe::MINUTE_30;
const HALF_HOUR_MS: i64 = 30 * 60_000;

pub struct Tiingo {
    credentials: Arc<dyn Credentials>,
    history: Arc<History>,
    ticks: Arc<Ticks>,
}

impl Tiingo {
    pub fn new(context: &MarketContext) -> Self {
        let ticks = Arc::new(Ticks::new(
            context.archive.clone(),
            context.diagnostics.clone(),
        ));
        Self {
            credentials: context.credentials.clone(),
            history: Arc::new(History::new(
                Api::new(context.http.clone()),
                context.clock.clone(),
                context.archive.clone(),
                context.ledger.clone(),
                context.diagnostics.clone(),
                ticks.clone(),
            )),
            ticks,
        }
    }

    /// Settings ▸ Market Data ▸ Tiingo ▸ Test Connection: the top of the book of EUR/USD, asked for with the
    /// saved token (a key is saved as it is typed), within the plan's budget.
    pub fn test_connection(&self) -> Result<(), ProviderError> {
        self.history.test_connection(&self.token()?)
    }

    /// The archived candles were deleted: what was remembered about them no longer holds.
    pub fn history_deleted(&self) {
        self.history.forget();
        self.ticks.forget();
    }

    /// One step of the background fill of the main pairs' history (`history`).
    pub fn fill_history(&self) -> Result<Filled, ProviderError> {
        self.history.fill(&self.token()?)
    }
}

/// Charts are read from the archive, so a series held in memory is served for a second and then
/// brought up to date from there; Tiingo itself is asked only when the archive needs it.
static INFO: VenueInfo = VenueInfo {
    id: DataSource::Tiingo,
    caching: Caching::Always(Duration::from_secs(1)),
    // Its archive on this computer already holds the past.
    older_pages: OlderPages::Refetch,
    pace: Some(Pace::Tiingo),
};

impl Venue for Tiingo {
    fn info(&self) -> &'static VenueInfo {
        &INFO
    }

    fn candles(&self) -> Candles<'_> {
        Candles::Ranged(self)
    }

    fn search(&self) -> &dyn SymbolSearch {
        self
    }

    fn kept(&self) -> Option<&dyn KeptCandles> {
        Some(self)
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
