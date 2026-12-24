//! Hyperliquid's perpetuals (the main dex and the HIP-3 dexes such as trade.xyz's `xyz:`) and spot
//! pairs. Public `/info` queries, POSTed, no key and no region block.
//!
//! Its concerns are beside this file: `klines` (candles), `catalog` (its market list and the search
//! over it), `quotes` (watchlist prices), `candle_stream` and `quote_stream` (its public sockets
//! for charts and watchlists), and `wire` (the one request every call goes through and what every
//! socket has in common).
//!
//! A candle request answers a window of time (`startTime`, `endTime`), and Hyperliquid keeps only
//! the newest ~5,000 candles of each interval: a 1-minute chart reaches back about three and a half
//! days. Prices and volume are strings; volume is in the base asset. The rate limit is 1,200 weight
//! a minute per address, a candle request weighing about 20.

mod candle_stream;
mod catalog;
mod klines;
mod quote_stream;
mod quotes;
#[cfg(test)]
mod tests;
mod wire;

use self::catalog::ListedPair;
use self::klines::ThinMarkets;
use super::catalog::Catalog;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::http::Http;
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::info::{Caching, OlderPages, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use super::venue::streams::{CandleStream, QuoteStream};
use degenview_market_core::{DataSource, Listing};
use std::sync::Arc;
use std::time::Duration;

pub struct Hyperliquid {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    /// Every market, downloaded at most once a day.
    catalog: Catalog<ListedPair>,
    /// The markets whose whole history is a few candles at an interval.
    thin: ThinMarkets,
}

impl Hyperliquid {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            http: context.http.clone(),
            clock: context.clock.clone(),
            catalog: Catalog::new(
                Listing::spot(DataSource::Hyperliquid),
                "catalog_hyperliquid",
                context,
            ),
            thin: ThinMarkets::default(),
        }
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Hyperliquid,
    // A request answers a window of candles, so a held series is refreshed by its last few.
    caching: Caching::Always(Duration::ZERO),
    older_pages: OlderPages::Reuse,
    pace: None,
};

impl Venue for Hyperliquid {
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
