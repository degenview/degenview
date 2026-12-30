//! FOREX.com over StoneX's API (the one its partner City Index also serves): candles, market
//! search and watchlist prices of the user's own account. It needs the account's username and
//! password and an AppKey StoneX issues on request (Settings ▸ Market Data ▸ FOREX.com). Demo and
//! live accounts are on one host.
//!
//! Nothing here has been run against a real account: it is built from StoneX's published CIAPI
//! reference and from what open-source clients of it send.
//!
//! Its concerns are beside this file: `wire` (the signed-in session and what a failure means),
//! `klines`, `catalog` (the market search and the market's number behind a saved name) and
//! `quotes`.

mod catalog;
mod klines;
mod quotes;
#[cfg(test)]
mod tests;
mod wire;

use self::wire::Api;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::credentials::Credentials;
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::info::{Caching, OlderPages, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use degenview_market_core::DataSource;
use degenview_market_core::market::forexcom::ForexComCredentials;
use std::sync::Arc;

pub struct ForexCom {
    api: Api,
    clock: Arc<dyn Clock>,
    credentials: Arc<dyn Credentials>,
    /// The number FOREX.com gives each market whose name has been looked up.
    markets: catalog::Markets,
}

impl ForexCom {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            api: Api::new(context.http.clone(), context.clock.clone()),
            clock: context.clock.clone(),
            credentials: context.credentials.clone(),
            markets: catalog::Markets::default(),
        }
    }

    /// Settings ▸ Market Data ▸ FOREX.com ▸ Test Connection: signs in with the login typed on the
    /// page, saved or not.
    pub fn test_connection(
        &self,
        login: &ForexComCredentials,
    ) -> Result<(), crate::error::ProviderError> {
        self.api.test(&login.trimmed())
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::ForexCom,
    caching: Caching::Never,
    older_pages: OlderPages::Reuse,
    pace: None,
};

impl Venue for ForexCom {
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
}
