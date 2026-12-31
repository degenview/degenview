//! BingX spot and USDT-margined perpetual swaps. Public endpoints, no key. A symbol says which
//! market (`degenview_market_core::market::grammar::perpetual`): `BTCUSDT` is the spot pair and
//! `BTCUSDT.P` its perpetual, as on Binance, Bybit and Bitget. BingX itself writes both
//! `BTC-USDT` (`wire::native`).
//!
//! Its concerns are beside this file: `klines` (candles), `catalog` (its market lists and the
//! search over them), `wire` (the envelope every answer comes in, how each market is addressed
//! and what a failure means), `quotes` (watchlist prices), `candle_stream` and `quote_stream`
//! (its public sockets, whose messages are gzip-compressed and whose server pings).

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
use super::ports::http::Http;
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::info::{Caching, OlderPages, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::{SymbolSearch, TraditionalListings};
use super::venue::streams::{CandleStream, QuoteStream};
use crate::venue::price_steps::PriceSteps;
use degenview_market_core::exchange::Market;
use degenview_market_core::{DataSource, Listing};
use std::sync::Arc;
use std::time::Duration;

pub(crate) const BASE_URL: &str = "https://open-api.bingx.com/openApi";

/// BingX allows 100 market-data requests every 10 seconds to an address. Pages of a long history
/// follow each other at this pace, and the quote and list requests are few.
const PAGE_PAUSE: Duration = Duration::from_millis(150);

pub struct BingX {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    /// Every spot market that is trading, downloaded at most once a day.
    spot_catalog: Catalog<Pair>,
    /// Every USDT- or USDC-margined perpetual that is trading.
    perpetual_catalog: Catalog<Pair>,
}

impl BingX {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            http: context.http.clone(),
            clock: context.clock.clone(),
            spot_catalog: Catalog::new(Listing::spot(DataSource::BingX), "catalog_bingx", context),
            perpetual_catalog: Catalog::new(
                Listing::BINGX_PERPETUAL,
                "catalog_bingx_perpetual_listings",
                context,
            ),
        }
    }

    fn catalog(&self, market: Market) -> &Catalog<Pair> {
        match market {
            Market::Spot => &self.spot_catalog,
            Market::Perpetual => &self.perpetual_catalog,
        }
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::BingX,
    caching: Caching::Always(Duration::ZERO),
    older_pages: OlderPages::Reuse,
    pace: None,
};

impl Venue for BingX {
    fn info(&self) -> &'static VenueInfo {
        &INFO
    }

    fn traditional(&self) -> Option<&dyn TraditionalListings> {
        Some(self)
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
