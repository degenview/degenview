//! Kraken spot. Public endpoints, no key.
//!
//! Its concerns are beside this file: `klines` (candles), `catalog` (its market list and the
//! search over it), `wire` (the envelope every answer comes in), `quotes` (watchlist prices),
//! `candle_stream` and `quote_stream` (its public socket).

mod candle_stream;
mod catalog;
mod klines;
mod quote_stream;
mod quotes;
mod wire;

use self::catalog::Pair;
use super::catalog::Catalog;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::http::{Http, Pace};
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::info::{Caching, OlderPages, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use super::venue::streams::{CandleStream, QuoteStream};
use crate::venue::price_steps::PriceSteps;
use degenview_market_core::{DataSource, Listing};
use std::sync::Arc;

pub(crate) const BASE_URL: &str = "https://api.kraken.com/0/public";

pub struct Kraken {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    /// Every market that is online, downloaded at most once a day.
    catalog: Catalog<Pair>,
}

impl Kraken {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            http: context.http.clone(),
            clock: context.clock.clone(),
            catalog: Catalog::new(Listing::spot(DataSource::Kraken), "catalog_kraken", context),
        }
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Kraken,
    caching: Caching::Never,
    older_pages: OlderPages::Reuse,
    // Its OHLC answers the newest 720 candles whatever is asked: the chart's first 500 leave the
    // rest for the first older page, and a second page is empty.
    pace: Some(PACE),
};

/// The schedule of `api.kraken.com`.
const PACE: Pace = Pace::Kraken;

impl Venue for Kraken {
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

    fn candle_stream(&self) -> Option<&dyn CandleStream> {
        Some(self)
    }

    fn quote_stream(&self) -> Option<&dyn QuoteStream> {
        Some(self)
    }
}
