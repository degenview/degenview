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
pub mod coins;
pub mod depth;
pub mod exchange;
pub mod flows;
pub mod info;
pub mod options;
pub(crate) mod prediction;
pub mod price_steps;
pub mod quotes;
pub mod search;
pub mod socket;
pub mod streams;
pub(crate) mod ticker;

#[cfg(test)]
mod tests;

use candles::{Candles, KeptCandles};
use coins::CoinDirectory;
use exchange::ExchangeVenue;
use info::VenueInfo;
use options::OptionChains;
use price_steps::PriceSteps;
use quotes::{PoolChains, QuoteSource};
use search::{NamedAssets, SymbolSearch, TraditionalListings, Trending};
use streams::{CandleStream, QuoteStream};

pub trait Venue: Send + Sync {
    fn info(&self) -> &'static VenueInfo;

    /// How it serves candles: the newest only, or any span.
    fn candles(&self) -> Candles<'_>;

    fn search(&self) -> &dyn SymbolSearch;

    /// Its candles as kept on this computer, for a glance that must not ask the provider.
    fn kept(&self) -> Option<&dyn KeptCandles> {
        None
    }

    /// The venue's busiest markets, when it can say.
    fn trending(&self) -> Option<&dyn Trending> {
        None
    }

    /// The price step it publishes for each of its markets.
    fn price_steps(&self) -> Option<&dyn PriceSteps> {
        None
    }

    /// The option contracts on a market it lists.
    fn option_chains(&self) -> Option<&dyn OptionChains> {
        None
    }

    /// The names it publishes for the assets it lists.
    fn asset_names(&self) -> Option<&dyn NamedAssets> {
        None
    }

    /// Which of its perpetuals are of stocks, funds, commodities or currencies, when it lists any.
    fn traditional(&self) -> Option<&dyn TraditionalListings> {
        None
    }

    /// The coins it ranks by market cap, with their artwork.
    fn coins(&self) -> Option<&dyn CoinDirectory> {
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

    /// Its public sockets beyond candles and prices, when it is one of the exchanges the app
    /// follows: its order book, and the liquidations and trades it has.
    fn exchange(&self) -> Option<&dyn ExchangeVenue> {
        None
    }
}
