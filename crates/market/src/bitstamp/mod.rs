//! Bitstamp spot, in dollars, euros, pounds, stablecoins and a few coins. Public v2 endpoints, no
//! key. Its perpetuals are not served here.
//!
//! Its concerns are beside this file: `klines` (candles), `catalog` (its market list and the
//! search over it), `quotes` (watchlist prices), `streams` (its socket for charts and
//! watchlists), and `wire` (what its statuses mean and the one request every call goes through).
//!
//! A market is `BTCUSD`; the candle address and the socket take it in lower case. The socket has
//! no candle or ticker channel, only trades, so a chart's forming candle is extended by them and a
//! watchlist is polled beside them for the price a day ago.

mod catalog;
mod klines;
mod quotes;
mod streams;
mod wire;

use self::catalog::Pair;
use super::catalog::Catalog;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::http::Http;
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::info::{Caching, OlderPages, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use super::venue::streams::{CandleStream, QuoteStream};
use crate::venue::price_steps::PriceSteps;
use degenview_market_core::{DataSource, Listing};
use std::sync::Arc;
use std::time::Duration;

const BASE_URL: &str = "https://www.bitstamp.net/api/v2";
const HOST: &str = "ws.bitstamp.net";
const SOCKET_URL: &str = "wss://ws.bitstamp.net";

pub struct Bitstamp {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    /// Every spot market that trades, downloaded at most once a day.
    catalog: Catalog<Pair>,
}

impl Bitstamp {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            http: context.http.clone(),
            clock: context.clock.clone(),
            catalog: Catalog::new(
                Listing::spot(DataSource::Bitstamp),
                "catalog_bitstamp",
                context,
            ),
        }
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Bitstamp,
    caching: Caching::Always(Duration::ZERO),
    older_pages: OlderPages::Reuse,
    pace: None,
};

impl Venue for Bitstamp {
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
