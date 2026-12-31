//! Pionex spot and perpetual futures. Public endpoints, no key. A symbol says which market
//! (`degenview_market_core::market::grammar::perpetual`): `BTCUSDT` is the spot pair and
//! `BTCUSDT.P` its perpetual, as on Binance, Bybit, Bitget and BingX. Pionex itself writes
//! `BTC_USDT` and `BTC_USDT_PERP` (`wire::native`).
//!
//! Its concerns are beside this file: `klines` (candles), `catalog` (its market lists and the
//! search over them), `wire` (the envelope every answer comes in, how a market is named and what
//! a failure means), `quotes` (watchlist prices) and `streams` (its public socket, which has
//! trades and no candles).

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
use super::venue::price_steps::PriceSteps;
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use super::venue::streams::{CandleStream, QuoteStream};
use degenview_market_core::exchange::Market;
use degenview_market_core::{DataSource, Listing};
use std::sync::Arc;
use std::time::Duration;

pub(crate) const BASE_URL: &str = "https://api.pionex.com/api/v1";

/// Pionex allows an address 10 requests a second (a market list counts as five) and shuts it out
/// for a minute past that. The pages of a long history take half of it.
const PAGE_PAUSE: Duration = Duration::from_millis(200);

pub struct Pionex {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    /// Every spot market that is trading, downloaded at most once a day.
    spot_catalog: Catalog<Pair>,
    /// Every perpetual that is trading.
    perpetual_catalog: Catalog<Pair>,
}

impl Pionex {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            http: context.http.clone(),
            clock: context.clock.clone(),
            spot_catalog: Catalog::new(
                Listing::spot(DataSource::Pionex),
                "catalog_pionex",
                context,
            ),
            perpetual_catalog: Catalog::new(
                Listing::PIONEX_PERPETUAL,
                "catalog_pionex_perpetual",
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
    id: DataSource::Pionex,
    caching: Caching::WhenFolded,
    older_pages: OlderPages::Reuse,
    pace: None,
};

impl Venue for Pionex {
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
