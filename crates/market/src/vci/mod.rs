//! Vietcap (VCI): HOSE, HNX and UPCOM listings, the Vietnamese indices and the VN30 and VN100
//! index futures, with no key. Candles come from the chart API (`klines`, columnar answers cut on
//! the Ho Chi Minh clock), search from the public listing (`catalog`, cached like every other
//! list) plus the indices and futures, and watchlist prices from the board endpoint (`quotes`,
//! one batch request for shares and one for futures).
//!
//! Buckets are cut on the zone's clock (`Grid::Zoned`): the lunch break holds no bars, so a
//! multi-hour bucket straddling it contains only the trades after it, and holidays are not
//! modeled — the same simplifications the European listings make.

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

pub(super) const BASE_URL: &str = "https://trading.vietcap.com.vn";
pub(super) const LISTING_URL: &str = "https://ai.vietcap.com.vn/api/get_all_tickers";

pub struct Vci {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    catalog: Catalog<Instrument>,
}

impl Vci {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            http: context.http.clone(),
            clock: context.clock.clone(),
            catalog: Catalog::new(Listing::spot(DataSource::Vci), "catalog_vci", context),
        }
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Vci,
    caching: Caching::Always(Duration::ZERO),
    older_pages: OlderPages::Reuse,
    pace: None,
};

impl Venue for Vci {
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
