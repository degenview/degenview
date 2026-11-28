//! What a venue is, as data: the facts about it that need no request to know.

use super::candles::Spans;
use crate::model::DataSource;
use crate::service::market::ports::http::{Pace, Request};
use std::time::Duration;

pub struct VenueInfo {
    /// The id a saved chart, a watchlist row and a cache key name the venue by.
    pub id: DataSource,
    /// Which of its candle series the cache holds in memory.
    pub caching: Caching,
    /// Which spans of candles its API can be asked for.
    pub spans: Spans,
    /// The hosts it asks that keep a schedule of their own for requests. A request that waits for
    /// its turn there ([`Self::paced`]) must not hold a worker that other venues' requests need,
    /// so the venue's requests run on a lane of that schedule ([`Self::pace`]).
    pub paced_hosts: &'static [PacedHost],
}

/// A host that keeps a minimum gap between requests, whoever asks.
pub struct PacedHost {
    pub host: &'static str,
    pub pace: Pace,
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
    /// The schedule the venue's requests wait on, when its host keeps one: one every few seconds.
    /// No venue asks two hosts that keep different ones.
    pub fn pace(&self) -> Option<Pace> {
        self.paced_hosts.first().map(|paced| paced.pace)
    }

    /// Whether the venue's host keeps a schedule of its own for requests.
    pub fn is_paced(&self) -> bool {
        self.pace().is_some()
    }

    /// `request` on the schedule its host keeps, if the venue says it keeps one: a request to
    /// another host of the venue (DEXScreener's own API, beside the GeckoTerminal that draws its
    /// candles) is sent as it is.
    pub fn paced<'a>(&self, request: Request<'a>) -> Request<'a> {
        let host = request
            .url
            .split_once("://")
            .map_or(request.url, |(_, rest)| rest)
            .split(['/', ':', '?'])
            .next()
            .unwrap_or_default();
        match self.paced_hosts.iter().find(|paced| paced.host == host) {
            Some(paced) => request.paced(paced.pace),
            None => request,
        }
    }
}
