//! Robinhood crypto, US dollar markets. No key.
//!
//! **These endpoints are not published.** They are the ones Robinhood's own apps and web pages
//! read, measured on 2026-12-18; Robinhood documents none of them and can change or close them
//! without notice. Its documented Crypto Trading API has no candles and needs a key.
//!
//! Its concerns are beside this file: `klines` (candles), `catalog` (its market list and the
//! search over it) and `quotes` (watchlist prices). Robinhood has no socket.

mod catalog;
mod klines;
mod quotes;

use self::catalog::Pair;
use self::quotes::DayAgo;
use super::catalog::Catalog;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::http::Http;
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::info::{Caching, OlderPages, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::{NamedAssets, SymbolSearch};
use crate::error::{ErrorKind, ProviderError, Statuses};
use crate::venue::price_steps::PriceSteps;
use degenview_market_core::{DataSource, Listing};
use std::sync::Arc;
use std::time::Duration;

/// Prices and candles.
const BASE_URL: &str = "https://api.robinhood.com/marketdata/forex";
/// The market list, which another of Robinhood's hosts serves.
const PAIRS_URL: &str = "https://nummus.robinhood.com/currency_pairs/";

/// What the statuses of the market list and the batched requests mean beyond a rate limit.
const STATUSES: Statuses = &[(403, ErrorKind::Blocked)];

pub struct Robinhood {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    /// Every market that can be traded, downloaded at most once a day.
    catalog: Catalog<Pair>,
    /// Each priced market's price a day ago.
    day_ago: DayAgo,
    /// The first day of each market that has been walked back to it.
    first_days: klines::FirstDays,
}

impl Robinhood {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            http: context.http.clone(),
            clock: context.clock.clone(),
            catalog: Catalog::new(
                Listing::spot(DataSource::Robinhood),
                "catalog_robinhood",
                context,
            ),
            day_ago: DayAgo::default(),
            first_days: klines::FirstDays::default(),
        }
    }
}

/// The name Robinhood's market data takes (`BTCUSD`) for the market `id` (`BTC-USD`). It is
/// written into an address, so anything but letters, digits and the dash is no market.
fn code(id: &str) -> Result<String, ProviderError> {
    let plain = id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    (plain && !id.is_empty())
        .then(|| id.replace('-', ""))
        .ok_or_else(|| ProviderError::new(DataSource::Robinhood, ErrorKind::UnknownSymbol))
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Robinhood,
    // A refresh asks for the newest rows only; the whole window is large.
    caching: Caching::Always(Duration::ZERO),
    older_pages: OlderPages::Reuse,
    pace: None,
};

impl Venue for Robinhood {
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
