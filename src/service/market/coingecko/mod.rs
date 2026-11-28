//! CoinGecko's public API: coins by id, priced in USD, with a chart of price samples and a search.
//! No key.
//!
//! Its concerns are beside this file: `klines` (candles folded from the price samples), `search`
//! (the coins that match a query) and `quotes` (watchlist prices).

mod klines;
mod quotes;
mod search;

use super::ports::context::MarketContext;
use super::ports::http::{Http, Pace};
use super::venue::Venue;
use super::venue::candles::{CandleSource, Spans};
use super::venue::info::{Caching, PacedHost, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use crate::model::DataSource;
use std::sync::Arc;
use std::time::Duration;

pub(in crate::service) const BASE_URL: &str = "https://api.coingecko.com/api/v3";

pub struct CoinGecko {
    http: Arc<dyn Http>,
}

impl CoinGecko {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            http: context.http.clone(),
        }
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::CoinGecko,
    caching: Caching::Always(Duration::from_secs(120)),
    spans: Spans::Latest,
    paced_hosts: &[PacedHost {
        host: "api.coingecko.com",
        pace: Pace::CoinGecko,
    }],
};

impl Venue for CoinGecko {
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
}
