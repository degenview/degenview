//! Bitpanda Fusion, Bitpanda's trading venue: crypto against euros and other quotes. Every
//! endpoint needs a Fusion API key (Settings ▸ Market Data ▸ Bitpanda), sent as `x-api-key`; a key for the
//! Bitpanda Public API is refused. There is no socket, so charts and watchlists poll.
//!
//! Built from the published specification (`docs.fusion.bitpanda.com`, read 2026-12-20) and
//! **not yet run with a key**.
//!
//! Its concerns are beside this file: `klines` (candles), `catalog` (the market list and the
//! search over it), `wire` (the key, the host and what the statuses mean) and `quotes`
//! (watchlist prices).

mod catalog;
mod klines;
mod quotes;
mod wire;

use self::catalog::Pair;
use self::wire::{Api, LIST_STATUSES};
use super::catalog::Catalog;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::credentials::Credentials;
use super::ports::http::Retry;
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::info::{Caching, OlderPages, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::{NamedAssets, SymbolSearch};
use crate::error::ProviderError;
use crate::venue::price_steps::PriceSteps;
use degenview_market_core::{DataSource, Listing};
use std::sync::Arc;
use std::time::Duration;

pub struct Bitpanda {
    api: Api,
    clock: Arc<dyn Clock>,
    credentials: Arc<dyn Credentials>,
    /// Every market Fusion lists, the same for every key, downloaded at most once a day.
    catalog: Catalog<Pair>,
    /// The prices of a day ago the quotes are measured against, kept between rounds.
    day_ago: quotes::DayAgo,
}

impl Bitpanda {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            api: Api::new(context.http.clone()),
            clock: context.clock.clone(),
            credentials: context.credentials.clone(),
            catalog: Catalog::new(
                Listing::spot(DataSource::Bitpanda),
                "catalog_bitpanda",
                context,
            ),
            day_ago: quotes::DayAgo::default(),
        }
    }

    /// Settings ▸ Market Data ▸ Bitpanda ▸ Test Connection: one market of the list, asked for with the saved key.
    pub fn test_connection(&self) -> Result<(), ProviderError> {
        self.api
            .get(
                &self.key()?,
                "/pairs?pair=BTC-EUR",
                LIST_STATUSES,
                Retry::Never,
            )
            .map(drop)
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Bitpanda,
    // A refresh asks for the newest rows only: 240 market data requests a minute are shared by
    // everything the account does.
    caching: Caching::Always(Duration::ZERO),
    older_pages: OlderPages::Reuse,
    pace: None,
};

impl Venue for Bitpanda {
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

    fn asset_names(&self) -> Option<&dyn NamedAssets> {
        Some(self)
    }
}
