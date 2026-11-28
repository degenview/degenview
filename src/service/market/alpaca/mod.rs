//! Alpaca's market data API for US stocks: bars, and the account's asset list for search. Both
//! need the saved keys.
//!
//! Its concerns are beside this file: `klines` (bars, and the SIP delay that decides which
//! requests are worth making), `catalog` (the asset list and the search over it), `wire` (the
//! saved keys and what the statuses of each kind of request mean) and `quotes` (watchlist
//! prices).

mod catalog;
mod klines;
mod quotes;
#[cfg(test)]
mod tests;
mod wire;

use self::catalog::Asset;
use super::catalog::Catalog;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::credentials::Credentials;
use super::ports::http::Http;
use super::venue::Venue;
use super::venue::candles::{CandleRange, CandleSource};
use super::venue::info::{Caching, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use crate::model::{DataSource, Listing};
use std::sync::Arc;
use std::time::Duration;

pub(super) const BARS_URL: &str = "https://data.alpaca.markets/v2/stocks";

pub struct Alpaca {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    credentials: Arc<dyn Credentials>,
    /// Every tradable asset (the response is tens of megabytes), downloaded at most once a day.
    catalog: Catalog<Asset>,
}

impl Alpaca {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            http: context.http.clone(),
            clock: context.clock.clone(),
            credentials: context.credentials.clone(),
            catalog: Catalog::new(Listing::spot(DataSource::Alpaca), "catalog_alpaca", context),
        }
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Alpaca,
    caching: Caching::Always(Duration::ZERO),
    pace: None,
};

impl Venue for Alpaca {
    fn info(&self) -> &'static VenueInfo {
        &INFO
    }

    fn candles(&self) -> &dyn CandleSource {
        self
    }

    fn candle_range(&self) -> Option<&dyn CandleRange> {
        Some(self)
    }

    fn search(&self) -> &dyn SymbolSearch {
        self
    }

    fn quotes(&self) -> Option<&dyn QuoteSource> {
        Some(self)
    }
}
