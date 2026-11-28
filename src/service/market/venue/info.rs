//! What a venue is, as data: the facts about it that need no request to know.

use super::candles::Spans;
use crate::model::DataSource;
use crate::service::market::ports::http::Pace;
use std::time::Duration;

pub struct VenueInfo {
    /// The id a saved chart, a watchlist row and a cache key name the venue by.
    pub id: DataSource,
    /// Which of its candle series the cache holds in memory.
    pub caching: Caching,
    /// Which spans of candles its API can be asked for.
    pub spans: Spans,
    /// The schedule its host keeps for requests, when it keeps one of its own. A request waiting
    /// for its turn there must not hold a worker that other venues' requests need.
    pub pace: Option<Pace>,
}

/// Which of a venue's candle series are held in memory, and for how long they are then served
/// without a request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Caching {
    /// None: the venue answers a series in one cheap request, or the series is small.
    Never,
    /// Every series. A request that is slow or rationed (CoinGecko, GeckoTerminal) or pages (OKX
    /// answers 300 candles a request, so even a chart of its own length takes two) is not made
    /// twice for two charts of one market.
    Always(Duration),
    /// A series folded from finer candles, never one the venue serves itself. Binance answers a
    /// length of its own in one cheap request and has a live feed; folded, a series can take a
    /// dozen requests.
    WhenFolded,
}

impl VenueInfo {
    /// Whether the venue's host keeps a schedule of its own for requests: one every few seconds.
    pub fn is_paced(&self) -> bool {
        self.pace.is_some()
    }
}
