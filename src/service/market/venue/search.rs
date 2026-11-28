//! What a venue says about the markets it lists, apart from their candles and prices.

use crate::service::{ProviderError, SearchResult};

pub trait SymbolSearch: Send + Sync {
    /// The venue's markets matching `query`.
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError>;
}

/// What a venue found for a query, and how the app is to put it in order and cut it. Which hit is
/// best is the app's to say (the quote people trade in, the exchanges they ask first): a venue that
/// searches a list of its markets leaves the hits unordered, and says what it looked for and how
/// many to keep.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub hits: Vec<SearchResult>,
    pub order: Order,
    pub cut: Cut,
}

impl Found {
    /// Hits in the order the venue's own search answered, which stands, all of them.
    pub fn answered(hits: Vec<SearchResult>) -> Self {
        Self {
            hits,
            order: Order::Answered,
            cut: Cut::All,
        }
    }

    /// Hits for the app to rank by `looked_for`, then cut.
    pub fn ranked(hits: Vec<SearchResult>, looked_for: impl Into<String>, cut: Cut) -> Self {
        Self {
            hits,
            order: Order::ranked(looked_for),
            cut,
        }
    }

    /// No hit.
    pub fn none() -> Self {
        Self::answered(Vec::new())
    }
}

/// Which hit comes first.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Order {
    /// The order the venue answered.
    Answered,
    /// Best first by how well they match `looked_for`: what the venue matched the hits against,
    /// which is not always what was typed (Kraken's `XBTUSD` looks for `BTCUSD`).
    Ranked { looked_for: String },
}

impl Order {
    /// Best first by how well the hits match `looked_for`.
    pub fn ranked(looked_for: impl Into<String>) -> Self {
        Self::Ranked {
            looked_for: looked_for.into(),
        }
    }
}

/// Which of the ordered hits are shown.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cut {
    /// All of them.
    All,
    /// The first `n`.
    First(usize),
    /// The first `n` of the spot markets and the first `n` of the perpetuals, together.
    OfEachMarket(usize),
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

/// The symbols a person is shown, in order, when the app searches `venue` for `query`.
#[cfg(test)]
pub(in crate::service) fn shown(venue: &dyn SymbolSearch, query: &str) -> Vec<String> {
    crate::service::search_in(venue, query)
        .expect("hits")
        .into_iter()
        .map(|hit| hit.symbol)
        .collect()
}
