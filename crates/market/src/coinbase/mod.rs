//! Coinbase Exchange spot. Public endpoints, no key.
//!
//! Its concerns are beside this file: `klines` (candles, paged back by time window), `catalog`
//! (its product list and the search over it), `quotes` (watchlist prices) and `quote_stream`
//! (its public ticker socket).

mod catalog;
mod klines;
mod quote_stream;
mod quotes;

use self::catalog::Product;
use super::catalog::Catalog;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::http::Http;
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::info::{Caching, OlderPages, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use super::venue::streams::QuoteStream;
use crate::error::{ErrorKind, Statuses};
use crate::venue::price_steps::PriceSteps;
use degenview_market_core::{DataSource, Listing};
use std::sync::Arc;
use std::time::Duration;

pub(crate) const BASE_URL: &str = "https://api.exchange.coinbase.com";

pub struct Coinbase {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    /// Every product that is online, downloaded at most once a day.
    catalog: Catalog<Product>,
}

impl Coinbase {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            http: context.http.clone(),
            clock: context.clock.clone(),
            catalog: Catalog::new(
                Listing::spot(DataSource::Coinbase),
                "catalog_coinbase",
                context,
            ),
        }
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Coinbase,
    caching: Caching::Always(Duration::ZERO),
    older_pages: OlderPages::Reuse,
    pace: None,
};

impl Venue for Coinbase {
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

    fn quote_stream(&self) -> Option<&dyn QuoteStream> {
        Some(self)
    }
}

/// What the statuses of a request for one product mean at Coinbase (candles, stats): a 404 names a
/// product it does not list. The product list has no table: a 404 there is a changed endpoint.
pub(crate) const PRODUCT_STATUSES: Statuses = &[(404, ErrorKind::UnknownSymbol)];
