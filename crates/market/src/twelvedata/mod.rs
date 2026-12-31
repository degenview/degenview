//! Twelve Data: US shares and funds, currency pairs, metals, energies and coins on one key
//! (Settings ▸ Market Data ▸ Twelve Data), which the free plan gives for nothing: 8 credits a minute and 800 a
//! day, the US markets, currency pairs and coins. Its socket is a Pro plan's, so charts and
//! watchlists poll, within the budget the plan says (`Pace::TwelveData`).
//!
//! Its concerns are beside this file: `klines` (candles), `catalog` (the market lists and the
//! search over them), `wire` (the key, the host, the budget and what the statuses mean) and
//! `quotes` (watchlist prices).

mod catalog;
mod klines;
mod quotes;
mod wire;

use self::catalog::Listed;
use self::wire::{Api, FREE_PER_MINUTE};
use super::catalog::Catalog;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::credentials::Credentials;
use super::ports::http::Pace;
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::info::{Caching, OlderPages, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::{NamedAssets, SymbolSearch};
use crate::error::ProviderError;
use degenview_market_core::{DataSource, Listing};
use std::sync::{Arc, Once};
use std::time::Duration;

pub struct TwelveData {
    api: Api,
    clock: Arc<dyn Clock>,
    credentials: Arc<dyn Credentials>,
    /// Every market the lists name, the same for every key, downloaded at most once a day.
    catalog: Catalog<Listed>,
    /// Whether the key's plan has been read: its budget is the one requests keep to.
    plan_read: Once,
}

impl TwelveData {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            api: Api::new(context.http.clone()),
            clock: context.clock.clone(),
            credentials: context.credentials.clone(),
            catalog: Catalog::new(
                Listing::spot(DataSource::TwelveData),
                "catalog_twelvedata",
                context,
            ),
            plan_read: Once::new(),
        }
    }

    /// Settings ▸ Market Data ▸ Twelve Data ▸ Test Connection: the plan of the saved key, which only a key
    /// that is accepted can read.
    pub fn test_connection(&self) -> Result<(), ProviderError> {
        let key = self.credentials.twelvedata().ok_or(ProviderError::new(
            DataSource::TwelveData,
            crate::error::ErrorKind::MissingKey,
        ))?;
        self.api.read_plan(&key)
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::TwelveData,
    // A series is asked for again only when a chart needs newer bars: every request is a credit.
    caching: Caching::Always(Duration::from_secs(30)),
    older_pages: OlderPages::Reuse,
    pace: Some(Pace::TwelveData {
        per_minute: FREE_PER_MINUTE,
    }),
};

impl Venue for TwelveData {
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

    fn asset_names(&self) -> Option<&dyn NamedAssets> {
        Some(self)
    }
}
