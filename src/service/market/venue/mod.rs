//! What a venue is: an id and what it can do. Each thing it can do is a capability, a trait of its
//! own that a venue has or has not, so what a venue cannot do shows in its type and is `None`,
//! never an error at run time.
//!
//! Every venue draws candles and searches its markets, so those two are required. The others are
//! optional: a venue answers `None` for what it lacks, and what the app lists about the venues
//! (the ones that stream candles, the ones that rank trending markets, how a request to one waits
//! its turn) is read from the venues, not written down beside them.
//!
//! `Venues::venue` (the registry, `venues.rs`) is the one place that maps an id to its venue.

pub mod candles;
pub mod depth;
pub mod flows;
pub mod info;
pub(in crate::service) mod prediction;
pub mod quotes;
pub mod search;
pub mod streams;
pub(in crate::service) mod ticker;

#[cfg(test)]
mod tests;

use candles::{CandleRange, CandleSource};
use depth::DepthSource;
use flows::{LiquidationStream, TakerFlowStream};
use info::VenueInfo;
use quotes::{PoolChains, QuoteSource};
use search::{NamedAssets, SymbolSearch, Trending};
use streams::{CandleStream, QuoteStream};

pub trait Venue: Send + Sync {
    fn info(&self) -> &'static VenueInfo;

    fn candles(&self) -> &dyn CandleSource;

    /// Candles in a time range, for a venue whose endpoint takes one.
    fn candle_range(&self) -> Option<&dyn CandleRange> {
        None
    }

    fn search(&self) -> &dyn SymbolSearch;

    /// The venue's busiest markets, when it can say.
    fn trending(&self) -> Option<&dyn Trending> {
        None
    }

    /// The names it publishes for the assets it lists.
    fn asset_names(&self) -> Option<&dyn NamedAssets> {
        None
    }

    /// Watchlist prices.
    fn quotes(&self) -> Option<&dyn QuoteSource> {
        None
    }

    /// The network of a pool saved without one.
    fn pool_chains(&self) -> Option<&dyn PoolChains> {
        None
    }

    /// The forming candle of a chart, from a socket.
    fn candle_stream(&self) -> Option<&dyn CandleStream> {
        None
    }

    /// Watchlist prices, from one shared ticker socket.
    fn quote_stream(&self) -> Option<&dyn QuoteStream> {
        None
    }

    /// The order book of its markets.
    fn depth(&self) -> Option<&dyn DepthSource> {
        None
    }

    /// Its forced liquidations.
    fn liquidations(&self) -> Option<&dyn LiquidationStream> {
        None
    }

    /// Its trades, to add up into an asset's taker flow.
    fn taker_flow(&self) -> Option<&dyn TakerFlowStream> {
        None
    }
}
