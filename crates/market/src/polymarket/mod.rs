//! Polymarket prediction markets: a market's probability as a line, and a search over its events.
//! Public endpoints, no key.
//!
//! Its concerns are beside this file: `klines` (the line of a market), `search` (the events that
//! search and trending list), `wire` (how Gamma writes what it answers) and `quotes` (watchlist
//! prices).

mod klines;
mod quotes;
mod search;
mod wire;

use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::http::Http;
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::info::{Caching, OlderPages, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::{SymbolSearch, Trending};
use degenview_market_core::DataSource;
use std::sync::Arc;

const GAMMA_BASE: &str = "https://gamma-api.polymarket.com";
const CLOB_BASE: &str = "https://clob.polymarket.com";
const DATA_BASE: &str = "https://data-api.polymarket.com";

pub struct Polymarket {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
}

impl Polymarket {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            http: context.http.clone(),
            clock: context.clock.clone(),
        }
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Polymarket,
    caching: Caching::Never,
    older_pages: OlderPages::Reuse,
    pace: None,
};

impl Venue for Polymarket {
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

    fn trending(&self) -> Option<&dyn Trending> {
        Some(self)
    }
}
