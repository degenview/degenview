//! What a venue says about the markets it lists, apart from their candles and prices.

use crate::service::{ProviderError, SearchResult};

pub trait SymbolSearch: Send + Sync {
    /// The venue's markets matching `query`, best first.
    fn search_tickers(&self, query: &str) -> Result<Vec<SearchResult>, ProviderError>;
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
