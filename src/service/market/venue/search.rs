//! What a venue says about the markets it lists, apart from their candles and prices.

use crate::service::{ProviderError, SearchResult};

pub trait SymbolSearch: Send + Sync {
    /// The venue's markets matching `query`.
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError>;
}

/// What a venue found for a query. Which hit is best is the app's to say (the quote people trade
/// in, the exchanges they ask first): a venue that searches a list of its markets leaves the hits
/// unordered and says how many to keep.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub hits: Vec<SearchResult>,
    pub keep: Keep,
}

impl Found {
    /// Hits in the order the venue's own search answered, which stands.
    pub fn answered(hits: Vec<SearchResult>) -> Self {
        Self {
            hits,
            keep: Keep::Answered,
        }
    }

    /// No hit.
    pub fn none() -> Self {
        Self::answered(Vec::new())
    }
}

/// Which of a venue's hits are shown, and how they are chosen.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Keep {
    /// All of them, in the order the venue answered.
    Answered,
    /// The best `n`.
    Best(usize),
    /// The best `n` of the spot markets and the best `n` of the perpetuals, together.
    BestOfEachMarket(usize),
}

/// A venue that publishes names for the assets it lists.
pub trait NamedAssets: Send + Sync {
    /// The names this venue publishes for the assets it lists, as `(upper-case ticker, name)`.
    /// They describe the same assets on venues that publish none. Blocks: not for the frame loop.
    fn fetch_asset_names(&self) -> Vec<(String, String)>;
}

/// A venue that can say which markets are busiest right now (Kalshi cannot).
pub trait Trending: Send + Sync {
    /// The venue's busiest markets, flattened like search results.
    fn fetch_trending(&self, limit: usize) -> Result<Vec<SearchResult>, ProviderError>;
}
