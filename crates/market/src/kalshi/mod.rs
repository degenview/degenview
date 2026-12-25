//! Kalshi prediction markets: a market's probability as a line, and a search over its series.
//! Public endpoints, no key.
//!
//! Its concerns are beside this file: `klines` (the line of a market), `search` (the series
//! list and the events that search opens), `wire` (how it writes a price) and `quotes`
//! (watchlist prices).

mod klines;
mod quotes;
mod search;
mod wire;

use self::search::SeriesStore;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::http::Http;
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::info::{Caching, OlderPages, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use degenview_market_core::DataSource;
use std::sync::{Arc, Mutex};

const BASE_URL: &str = "https://external-api.kalshi.com/trade-api/v2";

pub struct Kalshi {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    /// The series list, which is one unpaginated request (~18 MB), held in memory for 12 hours.
    series: SeriesStore,
}

impl Kalshi {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            http: context.http.clone(),
            clock: context.clock.clone(),
            series: Mutex::new(None),
        }
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Kalshi,
    caching: Caching::Never,
    older_pages: OlderPages::Reuse,
    pace: None,
};

impl Venue for Kalshi {
    fn info(&self) -> &'static VenueInfo {
        &INFO
    }

    fn candles(&self) -> Candles<'_> {
        Candles::Newest(self)
    }

    fn search(&self) -> &dyn SymbolSearch {
        self
    }

    fn quotes(&self) -> Option<&dyn QuoteSource> {
        Some(self)
    }
}
