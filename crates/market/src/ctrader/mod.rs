//! cTrader, through a bridge: a program on this computer that holds the user's own cTrader keys,
//! talks to cTrader and serves the app over a local WebSocket (`degenview/ctrader-bridge`). This
//! venue speaks only the bridge protocol, version 1 (`docs/protocol.md` there); the app has no
//! cTrader code and never sees a cTrader key.
//!
//! Its concerns are beside this file: `wire` (the connection, the messages and what a bridge's
//! answers mean), `klines` (candles), `search`, `quotes` (watchlist prices), `candle_stream` and
//! `quote_stream` (its live feeds).
//!
//! The bridge keeps the candles and follows the provider's limits; the app keeps none. Each feed
//! is one connection that says once everything it follows.

mod candle_stream;
mod klines;
mod quote_stream;
mod quotes;
mod search;
#[cfg(test)]
mod tests;
mod wire;

use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::credentials::Credentials;
use super::ports::socket::Socket;
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::info::{Caching, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use super::venue::streams::{CandleStream, QuoteStream};
use degenview_market_core::DataSource;
use std::sync::Arc;

pub struct CTrader {
    socket: Arc<dyn Socket>,
    credentials: Arc<dyn Credentials>,
    clock: Arc<dyn Clock>,
}

impl CTrader {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            socket: context.socket.clone(),
            credentials: context.credentials.clone(),
            clock: context.clock.clone(),
        }
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::CTrader,
    // The bridge is the cache: two copies of a candle could disagree.
    caching: Caching::Never,
    pace: None,
};

impl Venue for CTrader {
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

    fn candle_stream(&self) -> Option<&dyn CandleStream> {
        Some(self)
    }

    fn quote_stream(&self) -> Option<&dyn QuoteStream> {
        Some(self)
    }
}
