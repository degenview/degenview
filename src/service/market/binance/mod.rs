//! Binance's REST market data, spot and USDⓈ-M perpetuals alike: a symbol says which
//! (`model::market::grammar::binance`) and [`endpoints`] where that market is served.
//!
//! Its other capabilities are beside it: `quotes` (the 24-hour ticker), `candle_stream` (the
//! combined kline socket), `depth`, `liquidations` and `taker_flow`.

mod candle_stream;
mod catalog;
mod depth;
mod endpoints;
mod klines;
mod liquidations;
pub(in crate::service) mod quotes;
mod taker_flow;

use super::catalog::Catalog;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::http::{Http, Request};
use super::search_rank::normalize;
use super::venue::Venue;
use super::venue::candles::{CandleSource, Spans};
use super::venue::depth::DepthSource;
use super::venue::exchange::ExchangeVenue;
use super::venue::flows::{LiquidationStream, TakerFlowStream};
use super::venue::info::{Caching, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use super::venue::streams::CandleStream;
use crate::model::exchange::Market;
use crate::model::{DataSource, Listing};
use crate::service::market::error::{ErrorKind, Statuses};
use crate::service::{ProviderError, SearchResult};
use catalog::Pair;
use std::sync::Arc;

pub(in crate::service) use endpoints::{Endpoints, endpoints};

pub struct Binance {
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
            http: context.http.clone(),
            clock: context.clock.clone(),
            spot_catalog: Catalog::new(
                Listing::spot(DataSource::Binance),
                "catalog_binance",
                context,
            ),
            perpetual_catalog: Catalog::new(
                Listing::BINANCE_PERPETUAL,
                "catalog_binance_futures",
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

    /// A request for the klines of `listing`'s market.
    fn get(&self, listing: Listing, url: &str) -> Result<String, ProviderError> {
        self.http
            .fetch(listing, &Request::get(url).statuses(MARKET_STATUSES))
    }
}

/// What the statuses of a request that names a market mean at Binance (klines, a ticker asked for
/// by name): a 400 names a market it does not list. A request that names none (the exchange's
/// market list, the whole ticker) has no table: a 400 there says nothing about any market.
pub(in crate::service) const MARKET_STATUSES: Statuses = &[(400, ErrorKind::UnknownSymbol)];

impl SymbolSearch for Binance {
    fn search_tickers(&self, query: &str) -> Result<Vec<SearchResult>, ProviderError> {
        // `BTC-USDT` and `btc/usdt` find `BTCUSDT`: Binance writes no separator.
        let needle = normalize(query);
        if needle.is_empty() {
            return Ok(Vec::new());
        }
        self.search(query, &needle)
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Binance,
    caching: Caching::WhenFolded,
    spans: Spans::Any,
    pace: None,
};

impl Venue for Binance {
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

    fn liquidations(&self) -> &dyn LiquidationStream {
        self
    }

    fn taker_flow(&self) -> &dyn TakerFlowStream {
        self
    }
}
