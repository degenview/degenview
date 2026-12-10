//! cTrader Open API v2 market adapter (IC Markets, Pepperstone, FxPro, and any cTID-linked
//! cTrader broker).
//!
//! Candles, quotes, symbol lists and live prices all go over one authenticated WebSocket
//! (`session`); the app only opens the socket (`ports::socket`). Bars are cut on the forex day
//! (17:00 New York).

mod catalog;
mod klines;
mod quotes;
mod session;
mod streams;
#[cfg(test)]
mod tests;
pub mod wire;

use self::catalog::SymbolEntry;
use self::quotes::DayAgo;
use self::session::Client;
use super::catalog::Catalog;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::credentials::Credentials;
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::info::{Caching, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use super::venue::streams::{CandleStream, QuoteStream};
use crate::error::{ErrorKind, ProviderError};
use degenview_market_core::market::ctrader::CTraderCredentials;
use degenview_market_core::{DataSource, Listing};
use std::sync::Arc;

/// Cheap to clone: a live feed's thread takes one with it.
#[derive(Clone)]
pub struct CTrader {
    client: Arc<Client>,
    clock: Arc<dyn Clock>,
    credentials: Arc<dyn Credentials>,
    catalog: Arc<Catalog<SymbolEntry>>,
    day_ago: DayAgo,
}

impl CTrader {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            client: Arc::new(Client::new(context)),
            clock: context.clock.clone(),
            credentials: context.credentials.clone(),
            catalog: Arc::new(Catalog::new(
                Listing::spot(DataSource::CTrader),
                "catalog_ctrader_v1",
                context,
            )),
            day_ago: DayAgo::default(),
        }
    }

    fn login(&self) -> Result<CTraderCredentials, ProviderError> {
        self.credentials
            .ctrader()
            .map(|login| login.trimmed())
            .filter(CTraderCredentials::is_configured)
            .ok_or(ProviderError::new(
                DataSource::CTrader,
                ErrorKind::MissingKey,
            ))
    }

    /// Settings ▸ cTrader ▸ Test Connection: authenticates the login typed on the page and
    /// returns the account it resolves to.
    pub fn test_connection(&self, login: &CTraderCredentials) -> Result<u64, ProviderError> {
        let login = login.trimmed();
        if !login.is_configured() {
            return Err(ProviderError::new(
                DataSource::CTrader,
                ErrorKind::MissingKey,
            ));
        }
        self.client.test(&login)
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::CTrader,
    caching: Caching::WhenFolded,
    pace: None,
};

impl Venue for CTrader {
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
