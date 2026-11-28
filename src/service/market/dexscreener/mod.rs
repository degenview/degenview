//! DEXScreener: DEX pairs by address, with prices of their own and a search over them. No key.
//!
//! Its concerns are beside this file: `klines` (candles, which another service draws), `search`
//! (the pairs that match a query) and `quotes` (watchlist prices and the network of a pool).

mod klines;
mod quotes;
mod search;

use super::geckoterminal::GeckoTerminal;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::http::{Http, Pace};
use super::venue::Venue;
use super::venue::candles::{CandleRange, CandleSource};
use super::venue::info::{Caching, VenueInfo};
use super::venue::quotes::{PoolChains, QuoteSource};
use super::venue::search::SymbolSearch;
use crate::model::DataSource;
use std::sync::Arc;
use std::time::Duration;

pub(super) const BASE_URL: &str = "https://api.dexscreener.com/latest/dex";

pub struct DexScreener {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    geckoterminal: GeckoTerminal,
}

impl DexScreener {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            http: context.http.clone(),
            clock: context.clock.clone(),
            geckoterminal: GeckoTerminal::new(context),
        }
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::DexScreener,
    caching: Caching::Always(Duration::from_secs(30)),
    pace: Some(Pace::GeckoTerminal),
};

impl Venue for DexScreener {
    fn info(&self) -> &'static VenueInfo {
        &INFO
    }

    fn candles(&self) -> &dyn CandleSource {
        self
    }

    fn candle_range(&self) -> Option<&dyn CandleRange> {
        Some(self)
    }

    fn search(&self) -> &dyn SymbolSearch {
        self
    }

    fn quotes(&self) -> Option<&dyn QuoteSource> {
        Some(self)
    }

    fn pool_chains(&self) -> Option<&dyn PoolChains> {
        Some(self)
    }
}
