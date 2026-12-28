//! Bybit spot, linear and inverse perpetuals. Public v5 endpoints, no key. A symbol says which
//! market (`degenview_market_core::market::grammar::perpetual`), and `wire::Category` which of
//! Bybit's categories it is: a perpetual quoted in `USD` is inverse.
//!
//! Its concerns are beside this file: `klines` (candles), `catalog` (its market list and the
//! search over it), `wire` (the envelope every answer comes in and what its statuses mean),
//! `quotes` (watchlist prices), `candle_stream` (its public sockets), `quote_stream` (spot only),
//! `depth`, `liquidations` and `taker_flow`.

mod candle_stream;
mod catalog;
mod depth;
mod klines;
mod liquidations;
mod open_interest;
mod quote_stream;
mod quotes;
mod taker_flow;
mod wire;

use self::catalog::Pair;
use super::catalog::Catalog;
use super::open_interest::SampleCache;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::http::Http;
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::depth::DepthSource;
use super::venue::exchange::ExchangeVenue;
use super::venue::flows::{LiquidationStream, TakerFlowStream};
use super::venue::info::{Caching, OlderPages, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use super::venue::streams::{CandleStream, QuoteStream};
use crate::ports::archive::CandleArchive;
use crate::venue::price_steps::PriceSteps;
use crate::venue::search::TraditionalListings;
use crate::venue::socket::Keepalive;
use degenview_market_core::exchange::Market;
use degenview_market_core::{DataSource, Listing};
use std::sync::Arc;
use std::time::Duration;

pub(crate) const BASE_URL: &str = "https://api.bybit.com/v5/market";

pub struct Bybit {
    /// Where a chart's open interest samples are kept.
    archive: Arc<dyn CandleArchive>,
    /// The open interest samples read so far.
    open_interest: SampleCache,
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    /// Every spot market that is trading, downloaded at most once a day.
    spot_catalog: Catalog<Pair>,
    /// Every perpetual that is trading, linear and inverse.
    perpetual_catalog: Catalog<Pair>,
}

impl Bybit {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            open_interest: SampleCache::default(),
            archive: context.archive.clone(),
            http: context.http.clone(),
            clock: context.clock.clone(),
            spot_catalog: Catalog::new(Listing::spot(DataSource::Bybit), "catalog_bybit", context),
            perpetual_catalog: Catalog::new(
                Listing::BYBIT_PERPETUAL,
                "catalog_bybit_perpetual_listings",
                context,
            ),
        }
    }
}

impl Bybit {
    fn catalog(&self, market: Market) -> &Catalog<Pair> {
        match market {
            Market::Spot => &self.spot_catalog,
            Market::Perpetual => &self.perpetual_catalog,
        }
    }
}

/// Bybit's heartbeat on every public socket: `{"op":"ping"}`, answered by a reply that starts
/// `{"success":true,"ret_msg":"pong"`.
pub const KEEPALIVE: Keepalive = Keepalive::Text {
    ping: r#"{"op":"ping"}"#,
    pong: r#"{"success":true,"ret_msg":"pong""#,
};

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Bybit,
    caching: Caching::Always(Duration::ZERO),
    older_pages: OlderPages::Reuse,
    pace: None,
};

impl Venue for Bybit {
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

    fn exchange(&self) -> Option<&dyn ExchangeVenue> {
        Some(self)
    }
}

impl ExchangeVenue for Bybit {
    fn depth(&self) -> &dyn DepthSource {
        self
    }

    fn liquidations(&self) -> Option<&dyn LiquidationStream> {
        Some(self)
    }

    fn taker_flow(&self) -> Option<&dyn TakerFlowStream> {
        Some(self)
    }
}
