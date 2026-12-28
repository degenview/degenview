//! MEXC spot. Public v3 endpoints, no key.
//!
//! Its concerns are beside this file: `klines` (candles), `catalog` (its market list and the
//! search over it), `wire` (what its statuses mean and the envelope an error comes in),
//! `quotes` (watchlist prices) and `candle_stream` (its public socket).

mod candle_stream;
mod catalog;
mod klines;
mod protobuf;
mod quotes;
mod wire;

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
use super::venue::streams::CandleStream;
use crate::venue::price_steps::PriceSteps;
use degenview_market_core::{DataSource, Listing};
use std::sync::Arc;
use std::time::Duration;

pub(crate) const BASE_URL: &str = "https://api.mexc.com/api/v3";

pub struct Mexc {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    /// Every spot market that is enabled, downloaded at most once a day.
    catalog: Catalog<Pair>,
}

impl Mexc {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            http: context.http.clone(),
            clock: context.clock.clone(),
            catalog: Catalog::new(Listing::spot(DataSource::Mexc), "catalog_mexc_v2", context),
        }
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Mexc,
    caching: Caching::Always(Duration::ZERO),
    older_pages: OlderPages::Reuse,
    pace: None,
};

impl Venue for Mexc {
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

    fn asset_names(&self) -> Option<&dyn NamedAssets> {
        Some(self)
    }
}
