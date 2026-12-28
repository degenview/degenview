//! Gate.io spot. Public v4 endpoints, no key.
//!
//! Its concerns are beside this file: `klines` (candles), `catalog` (its market list and the
//! search over it), `wire` (what its statuses mean and the one request every call goes
//! through), `quotes` (watchlist prices), `candle_stream` and `quote_stream` (its public
//! sockets).

mod candle_stream;
mod catalog;
mod klines;
mod quote_stream;
mod quotes;
pub(crate) mod wire;

use self::catalog::Pair;
use super::catalog::Catalog;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::http::Http;
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::info::{Caching, OlderPages, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::{NamedAssets, SymbolSearch};
use super::venue::streams::{CandleStream, QuoteStream};
use crate::venue::price_steps::PriceSteps;
use degenview_market_core::{DataSource, Listing};
use std::sync::Arc;
use std::time::Duration;

pub(crate) const BASE_URL: &str = "https://api.gateio.ws/api/v4/spot";

pub struct Gate {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    /// Every spot market that is tradable, downloaded at most once a day.
    catalog: Catalog<Pair>,
}

impl Gate {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            http: context.http.clone(),
            clock: context.clock.clone(),
            catalog: Catalog::new(
                Listing::spot(DataSource::Gate),
                "catalog_gateio_v2",
                context,
            ),
        }
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Gate,
    caching: Caching::Always(Duration::ZERO),
    older_pages: OlderPages::Reuse,
    pace: None,
};

impl Venue for Gate {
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
}
