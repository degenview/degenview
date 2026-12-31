//! Binance's REST market data, spot and USDⓈ-M perpetuals alike: a symbol says which
//! (`degenview_market_core::market::grammar::perpetual`) and [`endpoints`] where that market is served.
//!
//! Its other capabilities are beside it: `quotes` (the 24-hour ticker), `candle_stream` (the
//! combined kline socket), `depth`, `liquidations` and `taker_flow`.

mod candle_stream;
mod catalog;
mod depth;
mod endpoints;
mod klines;
mod liquidations;
mod open_interest;
mod open_interest_files;
mod quotes;
mod taker_flow;

use super::catalog::Catalog;
use super::open_interest::SampleCache;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::http::{Http, Pace, Request};
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::depth::DepthSource;
use super::venue::exchange::ExchangeVenue;
use super::venue::flows::{LiquidationStream, TakerFlowStream};
use super::venue::info::{Caching, OlderPages, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::{Found, SymbolSearch, TraditionalListings};
use super::venue::streams::CandleStream;
use crate::error::{ErrorKind, ProviderError, Statuses};
use crate::ports::archive::CandleArchive;
use crate::venue::price_steps::PriceSteps;
use catalog::Pair;
use degenview_market_core::exchange::Market;
use degenview_market_core::{DataSource, Listing};
use std::sync::Arc;
use std::time::Duration;

pub(crate) use endpoints::{Endpoints, endpoints};

pub struct Binance {
    /// Where a chart's open interest samples are kept.
    archive: Arc<dyn CandleArchive>,
    /// The open interest samples read so far.
    open_interest: SampleCache,
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    /// Every spot market that trades, downloaded at most once a day.
    pub(super) spot_catalog: Catalog<Pair>,
    /// Every perpetual that trades.
    pub(super) perpetual_catalog: Catalog<Pair>,
}

impl Binance {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            open_interest: SampleCache::default(),
            archive: context.archive.clone(),
            http: context.http.clone(),
            clock: context.clock.clone(),
            spot_catalog: Catalog::new(
                Listing::spot(DataSource::Binance),
                "catalog_binance",
                context,
            ),
            perpetual_catalog: Catalog::new(
                Listing::BINANCE_PERPETUAL,
                "catalog_binance_perpetual_listings",
                context,
            ),
        }
    }

    fn catalog(&self, market: Market) -> &Catalog<Pair> {
        match market {
            Market::Spot => &self.spot_catalog,
            Market::Perpetual => &self.perpetual_catalog,
        }
    }

    /// A request of `listing`'s market that Binance charges `weight` for, on its host's budget.
    fn get(&self, listing: Listing, url: &str, weight: u16) -> Result<String, ProviderError> {
        self.http.fetch(
            listing,
            &Request::get(url)
                .statuses(MARKET_STATUSES)
                .paced(pace(listing, weight)),
        )
    }
}

/// What the statuses of a request that names a market mean at Binance (klines, a ticker asked for
/// by name): a 400 names a market it does not list. A request that names none (the exchange's
/// market list, the whole ticker) has no table: a 400 there says nothing about any market. A 418 is
/// Binance's ban of an address that went on asking after a 429: a rate limit too.
pub(crate) const MARKET_STATUSES: Statuses = &[
    (400, ErrorKind::UnknownSymbol),
    (418, ErrorKind::RateLimited),
];

/// What a request that names no market means by its statuses: only that a 418 is a ban.
pub(crate) const RATE_STATUSES: Statuses = &[(418, ErrorKind::RateLimited)];

/// The budget and pause of the host that serves `listing`, for a request that weighs `weight`.
pub(crate) fn pace(listing: Listing, weight: u16) -> Pace {
    Pace::Binance {
        futures: listing == Listing::BINANCE_PERPETUAL,
        weight,
    }
}

/// What Binance charges for a klines request of `limit` candles: fapi by the limit, spot the same
/// for any.
pub(crate) fn kline_weight(listing: Listing, limit: usize) -> u16 {
    if listing != Listing::BINANCE_PERPETUAL {
        return 2;
    }
    match limit {
        0..100 => 1,
        100..500 => 2,
        500..=1000 => 5,
        _ => 10,
    }
}

impl SymbolSearch for Binance {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        self.search(query)
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Binance,
    caching: Caching::Always(Duration::ZERO),
    older_pages: OlderPages::Reuse,
    // The workers' lane; each request says its own host and weight.
    pace: Some(Pace::Binance {
        futures: false,
        weight: 1,
    }),
};

impl Venue for Binance {
    fn info(&self) -> &'static VenueInfo {
        &INFO
    }

    fn traditional(&self) -> Option<&dyn TraditionalListings> {
        Some(self)
    }

    fn price_steps(&self) -> Option<&dyn PriceSteps> {
        Some(self)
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

    fn exchange(&self) -> Option<&dyn ExchangeVenue> {
        Some(self)
    }
}

impl ExchangeVenue for Binance {
    fn depth(&self) -> &dyn DepthSource {
        self
    }

    fn liquidations(&self) -> Option<&dyn LiquidationStream> {
        Some(self)
    }

    fn taker_flow(&self) -> Option<&dyn TakerFlowStream> {
        Some(self)
    }
}
