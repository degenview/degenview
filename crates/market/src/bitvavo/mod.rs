//! Bitvavo spot, quoted in euros (a few markets in USDC). Public v2 endpoints, no key.
//!
//! Its concerns are beside this file: `klines` (candles), `catalog` (its market list, the asset
//! names and the search over them), `quotes` (watchlist prices), `candle_stream` and
//! `quote_stream` (its public sockets for charts and watchlists), `depth` and `taker_flow` (its
//! order book and its trades), and `wire` (what its statuses mean and the one request every call
//! goes through).
//!
//! Its host allows 1,000 weight a minute per address and blocks one that passes it for 15 minutes,
//! so what is asked often is cheap or asked less often: a page of candles weighs 1, every market's
//! ticker together 25.

mod candle_stream;
mod catalog;
mod depth;
mod klines;
mod quote_stream;
mod quotes;
mod taker_flow;
pub(crate) mod wire;

use self::catalog::Pair;
use super::catalog::Catalog;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::http::Http;
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::depth::DepthSource;
use super::venue::exchange::ExchangeVenue;
use super::venue::flows::{LiquidationStream, TakerFlowStream};
use super::venue::info::{Caching, OlderPages, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::{NamedAssets, SymbolSearch};
use super::venue::streams::{CandleStream, QuoteStream};
use crate::venue::price_steps::PriceSteps;
use degenview_market_core::{DataSource, Listing};
use std::sync::Arc;
use std::time::Duration;

pub(crate) const BASE_URL: &str = "https://api.bitvavo.com/v2";
const HOST: &str = "ws.bitvavo.com";
const SOCKET_URL: &str = "wss://ws.bitvavo.com/v2/";

pub struct Bitvavo {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    /// Every market that is open, downloaded at most once a day.
    catalog: Catalog<Pair>,
}

impl Bitvavo {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            http: context.http.clone(),
            clock: context.clock.clone(),
            catalog: Catalog::new(
                Listing::spot(DataSource::Bitvavo),
                "catalog_bitvavo",
                context,
            ),
        }
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Bitvavo,
    caching: Caching::Always(Duration::ZERO),
    older_pages: OlderPages::Reuse,
    pace: None,
};

impl Venue for Bitvavo {
    fn info(&self) -> &'static VenueInfo {
        &INFO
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

    fn quote_stream(&self) -> Option<&dyn QuoteStream> {
        Some(self)
    }

    fn asset_names(&self) -> Option<&dyn NamedAssets> {
        Some(self)
    }

    fn exchange(&self) -> Option<&dyn ExchangeVenue> {
        Some(self)
    }
}

/// A spot exchange: nothing is liquidated on it.
impl ExchangeVenue for Bitvavo {
    fn depth(&self) -> &dyn DepthSource {
        self
    }

    fn liquidations(&self) -> Option<&dyn LiquidationStream> {
        None
    }

    fn taker_flow(&self) -> Option<&dyn TakerFlowStream> {
        Some(self)
    }
}
