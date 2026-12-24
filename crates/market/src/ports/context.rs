//! The ports a venue is built with.

use super::archive::CandleArchive;
use super::cache::CacheStore;
use super::clock::Clock;
use super::credentials::Credentials;
use super::diagnostics::Diagnostics;
use super::dxlink::DxLink;
use super::gateway::Gateway;
use super::http::Http;
use super::ledger::RequestLedger;
use super::legs::Legs;
use super::series::SeriesLibrary;
use super::socket::Socket;
use super::terminal::Terminal;
use crate::catalog::registry::Registry;
use std::sync::Arc;

#[derive(Clone)]
pub struct MarketContext {
    pub http: Arc<dyn Http>,
    /// Questions asked over a WebSocket, for a venue with no HTTP address.
    pub socket: Arc<dyn Socket>,
    /// The program on this computer a venue reads from (Interactive Brokers' TWS or IB Gateway).
    pub gateway: Arc<dyn Gateway>,
    pub clock: Arc<dyn Clock>,
    pub credentials: Arc<dyn Credentials>,
    pub cache: Arc<dyn CacheStore>,
    /// Candles a rationed provider downloaded, kept for good.
    pub archive: Arc<dyn CandleArchive>,
    /// The requests and rows a rationed provider's plan has been asked for.
    pub ledger: Arc<dyn RequestLedger>,
    /// Where failures nobody is waiting on are written down.
    pub diagnostics: Arc<dyn Diagnostics>,
    /// The catalogs built from this context, which forget their lists when the cache is cleared.
    pub catalogs: Arc<Registry>,
    /// Other venues' candles, for the formulas made of them.
    pub legs: Arc<dyn Legs>,
    /// The user's own series.
    pub series: Arc<dyn SeriesLibrary>,
    /// The user's MetaTrader 5 terminal.
    pub terminal: Arc<dyn Terminal>,
    /// dxFeed, as the user set it up.
    pub dxlink: Arc<dyn DxLink>,
}
