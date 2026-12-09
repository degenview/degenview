//! cTrader Open API v2 market adapter (IC Markets, Pepperstone, FxPro, and any cTID-linked
//! cTrader broker).
//!
//! All requests and streams share a single persistent authenticated WebSocket connection per
//! account/environment through [`CTraderPort`]. Historical trendbars are paced at cTrader's
//! 5 req/s historical limit and decoded from `ProtoOATrendbar` (`1e-5` scaled deltas). Daily and
//! intraday bars align on `Grid::Forex` (17:00 New York rollover), and `CandleStream` +
//! `QuoteStream` stream real-time spot ticks and live trendbars.

mod catalog;
mod klines;
mod quotes;
mod streams;
#[cfg(test)]
mod tests;
pub mod wire;

use self::catalog::{AccountCache, SymbolEntry};
use self::quotes::DayAgo;
use super::catalog::Catalog;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::credentials::Credentials;
use super::ports::ctrader::CTraderPort;
use super::venue::Venue;
use super::venue::candles::Candles;
use super::venue::info::{Caching, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use super::venue::streams::{CandleStream, QuoteStream};
use crate::error::{ErrorKind, ProviderError};
use degenview_market_core::lock::lock;
use degenview_market_core::market::ctrader::{CTraderCredentials, CTraderEnvironment};
use degenview_market_core::{DataSource, Kline, Listing, Timeframe};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Cached live spot price pushed by `QuoteStream` or read during quote fallback.
#[derive(Clone, Copy, Debug)]
pub(super) struct CachedSpot {
    pub price: f64,
    pub previous_day_price: Option<f64>,
    pub timestamp_ms: Option<i64>,
    pub cached_at_ms: i64,
}

#[derive(Default)]
pub(super) struct SpotCache {
    spots: Mutex<HashMap<(CTraderEnvironment, String), CachedSpot>>,
    digits: Mutex<HashMap<(CTraderEnvironment, i64), u8>>,
}

impl SpotCache {
    pub(super) fn get(&self, env: CTraderEnvironment, symbol: &str) -> Option<CachedSpot> {
        lock(&self.spots)
            .get(&(env, symbol.to_uppercase()))
            .copied()
    }

    pub(super) fn put(&self, env: CTraderEnvironment, symbol: &str, spot: CachedSpot) {
        lock(&self.spots).insert((env, symbol.to_uppercase()), spot);
    }

    pub(super) fn digits(&self, env: CTraderEnvironment, symbol_id: i64) -> Option<u8> {
        lock(&self.digits).get(&(env, symbol_id)).copied()
    }

    pub(super) fn set_digits(&self, env: CTraderEnvironment, symbol_id: i64, digits: u8) {
        lock(&self.digits).insert((env, symbol_id), digits);
    }
}

/// Latest live forming candle received over `ProtoOASpotEvent` (`2131`) for a `(env, symbol_id,
/// base)` stream. Spotware's `GET_TRENDBARS_REQ` returns only closed bars, so `fetch_candles`
/// merges this cached live candle when a background refresh omits the active bar.
#[derive(Clone, Debug)]
pub(super) struct CachedLiveBar {
    pub kline: Kline,
    pub cached_at_ms: i64,
}

#[derive(Default)]
pub(super) struct LiveBarCache {
    bars: Mutex<HashMap<(CTraderEnvironment, i64, Timeframe), CachedLiveBar>>,
}

impl LiveBarCache {
    pub(super) fn get(
        &self,
        env: CTraderEnvironment,
        symbol_id: i64,
        bar: Timeframe,
    ) -> Option<CachedLiveBar> {
        lock(&self.bars).get(&(env, symbol_id, bar)).cloned()
    }

    pub(super) fn put(
        &self,
        env: CTraderEnvironment,
        symbol_id: i64,
        bar: Timeframe,
        kline: Kline,
        cached_at_ms: i64,
    ) {
        let mut map = lock(&self.bars);
        let key = (env, symbol_id, bar);
        if map
            .get(&key)
            .is_some_and(|prev| kline.open_time < prev.kline.open_time)
        {
            return;
        }
        map.insert(
            key,
            CachedLiveBar {
                kline,
                cached_at_ms,
            },
        );
    }
}

pub struct CTrader {
    port: Arc<dyn CTraderPort>,
    clock: Arc<dyn Clock>,
    credentials: Arc<dyn Credentials>,
    catalog: Arc<Catalog<SymbolEntry>>,
    accounts: Arc<AccountCache>,
    spots: Arc<SpotCache>,
    live_bars: Arc<LiveBarCache>,
    day_ago: DayAgo,
}

impl CTrader {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            port: context.ctrader.clone(),
            clock: context.clock.clone(),
            credentials: context.credentials.clone(),
            catalog: Arc::new(Catalog::new(
                Listing::spot(DataSource::CTrader),
                "catalog_ctrader_v1",
                context,
            )),
            accounts: Arc::default(),
            spots: Arc::default(),
            live_bars: Arc::default(),
            day_ago: DayAgo::default(),
        }
    }

    pub(super) fn login(&self) -> Result<CTraderCredentials, ProviderError> {
        self.credentials
            .ctrader()
            .filter(CTraderCredentials::is_configured)
            .ok_or(ProviderError::new(
                DataSource::CTrader,
                ErrorKind::MissingKey,
            ))
    }

    /// Settings ▸ cTrader ▸ Test Connection: tests the provided credentials directly against the
    /// cTrader Open API handshake and returns the resolved account ID.
    pub fn test_connection(&self, login: &CTraderCredentials) -> Result<u64, ProviderError> {
        let login = login.trimmed();
        if !login.is_configured() {
            return Err(ProviderError::new(
                DataSource::CTrader,
                ErrorKind::MissingKey,
            ));
        }
        self.port.test_connection(&login)
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::CTrader,
    caching: Caching::WhenFolded,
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
