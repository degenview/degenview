//! CoinGecko's public API: coins by id, priced in USD, with a chart of price samples and a search.
//! No key.
//!
//! Its concerns are beside this file: `klines` (candles folded from the price samples), `search`
//! (the coins that match a query), `coins` (the market-cap ranking and the coins' artwork) and
//! `quotes` (watchlist prices).

mod coins;
mod klines;
mod quotes;
mod search;

use super::ports::context::MarketContext;
use super::ports::http::{Http, Pace};
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::coins::CoinDirectory;
use super::venue::info::{Caching, OlderPages, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use degenview_market_core::DataSource;
use std::sync::Arc;
use std::time::Duration;

pub(crate) const BASE_URL: &str = "https://api.coingecko.com/api/v3";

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
    older_pages: OlderPages::Reuse,
    pace: Some(PACE),
};

/// The schedule of `api.coingecko.com`.
const PACE: Pace = Pace::CoinGecko;

impl Venue for CoinGecko {
    fn info(&self) -> &'static VenueInfo {
        &INFO
    }

    fn candles(&self) -> Candles<'_> {
        Candles::Newest(self)
    }

    fn search(&self) -> &dyn SymbolSearch {
        self
    }

    fn coins(&self) -> Option<&dyn CoinDirectory> {
        Some(self)
    }

    fn quotes(&self) -> Option<&dyn QuoteSource> {
        Some(self)
    }
}
