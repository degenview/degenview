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
use super::venue::candles::{CandleSource, Spans};
use super::venue::info::{Caching, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::{SymbolSearch, Trending};
use crate::model::DataSource;
use std::sync::Arc;

const GAMMA_BASE: &str = "https://gamma-api.polymarket.com";
const CLOB_BASE: &str = "https://clob.polymarket.com";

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
    spans: Spans::Latest,
    paced_hosts: &[],
};

impl Venue for Polymarket {
    fn info(&self) -> &'static VenueInfo {
        &INFO
    }

    fn candles(&self) -> &dyn CandleSource {
        self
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
