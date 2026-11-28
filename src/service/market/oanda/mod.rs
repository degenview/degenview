//! Oanda's v3 API: OHLCV candles of any instrument of the account, and the account's instrument
//! list for search. Both need a login (a personal access token and the account id, Settings ▸
//! Oanda), sent as a bearer token; the candles endpoint itself takes only the token. The login is
//! looked up once per answer and passed down, so the pages of one history all come from one
//! environment even if Settings changes while they are being fetched.
//!
//! Its concerns are beside this file: `klines` (candles), `catalog` (the account's instrument
//! list and the search over it), `wire` (the login, the host of its environment and what the
//! statuses mean) and `quotes` (watchlist prices).

mod catalog;
mod klines;
mod quotes;
#[cfg(test)]
mod tests;
mod wire;

use self::catalog::Instrument;
use self::wire::Api;
use super::catalog::Catalog;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::credentials::Credentials;
use super::venue::Venue;
use super::venue::candles::{CandleRange, CandleSource};
use super::venue::info::{Caching, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use crate::model::{DataSource, Listing};
use std::sync::Arc;

pub struct Oanda {
    api: Api,
    clock: Arc<dyn Clock>,
    credentials: Arc<dyn Credentials>,
    /// The instrument list belongs to the account whose credentials downloaded it.
    catalog: Catalog<Instrument>,
    /// The prices of a day ago the quotes are measured against, kept between rounds.
    day_ago: quotes::DayAgo,
}

impl Oanda {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            api: Api::new(context.http.clone()),
            clock: context.clock.clone(),
            credentials: context.credentials.clone(),
            catalog: Catalog::new(
                Listing::spot(DataSource::Oanda),
                "catalog_oanda_v2",
                context,
            ),
            day_ago: quotes::DayAgo::default(),
        }
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Oanda,
    caching: Caching::Never,
    pace: None,
};

impl Venue for Oanda {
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
