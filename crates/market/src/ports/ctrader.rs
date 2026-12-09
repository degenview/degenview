//! What the cTrader venue needs of the transport layer: authenticated JSON RPC requests over a
//! shared persistent WebSocket, connection verification, and live spot/trendbar subscriptions.
//!
//! Kept behind a trait in `ports` so `degenview-market` stays free of `std::net`, `tungstenite`
//! and proxies, and tests run against an offline fake in [`super::fakes`].

use crate::error::ProviderError;
use degenview_market_core::market::ctrader::CTraderCredentials;
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// One live spot/trendbar event delivered by `ProtoOASpotEvent` (`payloadType` 2131).
#[derive(Clone, Debug, PartialEq)]
pub struct CTraderSpotEvent {
    pub symbol_id: i64,
    pub bid: Option<u64>,
    pub ask: Option<u64>,
    pub timestamp_ms: Option<i64>,
    pub session_close: Option<u64>,
    pub trendbars: Vec<Value>,
}

/// What a live subscription stream asks the connection to follow.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum CTraderSubscription {
    /// Spot price updates (`ProtoOASubscribeSpotsReq` 2127).
    Spots { symbol_id: i64 },
    /// Live trendbar updates for `(symbol_id, period)` (`ProtoOASubscribeLiveTrendbarReq` 2135,
    /// which requires spots to be subscribed first).
    Trendbars {
        symbol_id: i64,
        period: &'static str,
    },
}

/// Handle to update an open watchlist spot subscription in place without tearing down the feed.
pub type CTraderRetarget = Arc<dyn Fn(Vec<CTraderSubscription>) -> bool + Send + Sync>;

/// Runner for a live stream, invoked on a background thread until `shutdown` is set.
pub type CTraderStreamRun =
    Box<dyn FnOnce(&AtomicBool, Box<dyn FnMut(CTraderSpotEvent) -> bool + Send>) + Send>;

/// The transport port behind [`crate::ctrader::CTrader`].
pub trait CTraderPort: Send + Sync {
    /// Sends an authenticated Open API request `(payload_type, payload)` on the shared session
    /// for `login` and returns `(response_payload_type, response_payload)`.
    fn request(
        &self,
        login: &CTraderCredentials,
        payload_type: u32,
        payload: Value,
    ) -> Result<(u32, Value), ProviderError>;

    /// Verifies `login` (app auth, account list / resolution, account auth) and returns the
    /// resolved `ctidTraderAccountId`.
    fn test_connection(&self, login: &CTraderCredentials) -> Result<u64, ProviderError>;

    /// Builds a live stream runner + optional dynamic retargeting handle for `specs`.
    fn open_stream(
        &self,
        login: &CTraderCredentials,
        specs: Vec<CTraderSubscription>,
    ) -> (CTraderStreamRun, CTraderRetarget);
}
