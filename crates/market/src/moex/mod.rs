//! The Moscow Exchange (MOEX): the shares and funds of its main board, `TQBR`, in roubles, from
//! its public ISS service with no key. Candles come from `candles` (`klines`, cut on the Moscow
//! clock), search and names from the board's own listing (`catalog`, cached like every other
//! list), and watchlist prices from the board's market data (`quotes`, one batch request).
//!
//! The service's certificate is issued by the Russian Trusted Root CA, which no operating system
//! trusts: the app's transport trusts that one root for this host only
//! (`service::net::trust`). Buckets are cut on Moscow's clock (`Grid::Zoned`, UTC+3 since 2014).
//! The exchange trades in the morning, the day and the evening, and at the weekend; its own hours
//! are `market::schedule::MOEX`. Holidays are not modeled. There is no live stream: the service
//! publishes none without a subscription, so charts and watchlists poll like the other REST venues.

mod catalog;
mod klines;
mod quotes;
#[cfg(test)]
mod tests;
mod wire;

use self::catalog::Instrument;
use super::catalog::Catalog;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::http::Http;
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::info::{Caching, OlderPages, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::{NamedAssets, SymbolSearch};
use degenview_market_core::{DataSource, Listing};
use std::sync::Arc;
use std::time::Duration;

pub(super) const BASE_URL: &str = "https://iss.moex.com/iss";

/// The board shares and funds trade on, and the market its address names. A security is asked for
/// on its own market without a board (`…/shares/securities/SBER`), where the service answers on
/// its main one.
pub(super) const BOARD: &str = "TQBR";
pub(super) const MARKET_PATH: &str = "engines/stock/markets/shares";

pub struct Moex {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    catalog: Catalog<Instrument>,
}

impl Moex {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            http: context.http.clone(),
            clock: context.clock.clone(),
            catalog: Catalog::new(Listing::spot(DataSource::Moex), "catalog_moex", context),
        }
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Moex,
    caching: Caching::Always(Duration::ZERO),
    older_pages: OlderPages::Reuse,
    pace: None,
};

impl Venue for Moex {
    fn info(&self) -> &'static VenueInfo {
        &INFO
    }

    fn candles(&self) -> Candles<'_> {
        Candles::Ranged(self)
    }

    fn search(&self) -> &dyn SymbolSearch {
        self
    }

    fn asset_names(&self) -> Option<&dyn NamedAssets> {
        Some(self)
    }

    fn quotes(&self) -> Option<&dyn QuoteSource> {
        Some(self)
    }
}
