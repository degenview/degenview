//! biquote (<https://biquote.io/docs/>): indicative prices of currencies, metals, indices, shares
//! and coins, with no key. REST gives candles (`klines`, a few hundred bars of each length), the
//! list of markets and the search over it (`catalog`) and watchlist prices (`quotes`); its
//! SignalR hub pushes quotes between refreshes (`hub`).

mod catalog;
mod hub;
mod klines;
mod quotes;
#[cfg(test)]
mod tests;

use self::catalog::Instrument;
use super::catalog::Catalog;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::http::Http;
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::info::{Caching, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::{NamedAssets, SymbolSearch};
use super::venue::streams::{CandleStream, QuoteStream};
use degenview_market_core::{DataSource, Listing};
use std::sync::Arc;

const BASE_URL: &str = "https://biquote.io/api";
const DAY_MS: i64 = 24 * 60 * 60_000;

pub struct Biquote {
    http: Arc<dyn Http>,
    catalog: Catalog<Instrument>,
    /// The closes a day's change is measured from, kept between rounds.
    previous: quotes::PreviousCloses,
    clock: Arc<dyn Clock>,
}

impl Biquote {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            http: context.http.clone(),
            catalog: Catalog::new(
                Listing::spot(DataSource::Biquote),
                "catalog_biquote_v1",
                context,
            ),
            previous: quotes::PreviousCloses::default(),
            clock: context.clock.clone(),
        }
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Biquote,
    caching: Caching::Never,
    pace: None,
};

impl Venue for Biquote {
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

    fn candle_stream(&self) -> Option<&dyn CandleStream> {
        Some(self)
    }

    fn quote_stream(&self) -> Option<&dyn QuoteStream> {
        Some(self)
    }
}
