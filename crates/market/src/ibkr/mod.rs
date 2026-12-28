//! Interactive Brokers, read from the program the person runs on this computer (Trader
//! Workstation or IB Gateway) through `ports::gateway`: US shares, funds and their options on the
//! SMART router, in dollars, for the regular session, and CME Group futures for their whole
//! session. The person's own brokerage session is the program's, so the
//! app holds no key, and what it may show is what their market data subscriptions allow.
//!
//! Its concerns are beside this file: `klines` (bars), `search` (the shares the program lists),
//! `quotes` (watchlist prices), `options` (chains), `futures` (months and rolls) and `wire` (the program's error codes and how a share is named).
//!
//! The program serves every bar of the regular session from a bar of minutes to one of a day;
//! lengths between fold from those on the session's grid (`DataSource::natives`).

mod futures;
mod klines;
mod options;
mod quotes;
mod search;
#[cfg(test)]
mod tests;
mod wire;

use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::gateway::Gateway;
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::info::{Caching, OlderPages, VenueInfo};
use super::venue::options::OptionChains;
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use degenview_market_core::DataSource;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub struct Ibkr {
    gateway: Arc<dyn Gateway>,
    clock: Arc<dyn Clock>,
    /// Futures bars before a moment, as they were answered.
    past: Mutex<HashMap<klines::PastBars, klines::Held>>,
}

impl Ibkr {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            gateway: context.gateway.clone(),
            clock: context.clock.clone(),
            past: Mutex::default(),
        }
    }

    /// Settings ▸ Market Data ▸ Interactive Brokers ▸ Test Connection: whether the program answers.
    pub fn test_connection(&self) -> Result<(), crate::error::ProviderError> {
        self.gateway.check().map_err(wire::provider_error)
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Ibkr,
    // The program answers from this computer, and keeps the newest bars current itself: a held
    // series is refreshed by its last few.
    caching: Caching::Always(Duration::ZERO),
    older_pages: OlderPages::Reuse,
    // Its request limits are the connection's to keep (`service::wiring::gateway`).
    pace: None,
};

impl Venue for Ibkr {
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

    fn option_chains(&self) -> Option<&dyn OptionChains> {
        Some(self)
    }
}
