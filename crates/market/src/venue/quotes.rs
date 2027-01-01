//! A venue's prices for a watchlist: one batched request per round.

use crate::error::{ErrorKind, ProviderError};
use degenview_market_core::VenueSymbol;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::quote::SourceQuote;
use std::collections::{HashMap, HashSet};

/// One market to price. `symbol` is the id the venue's quote call takes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QuoteRequest {
    pub symbol: VenueSymbol,
    /// The network of a DEX pair; other venues leave it `None`.
    pub chain: Option<String>,
}

/// Work a venue leaves for after a round: it refreshes what the next round reads from memory
/// (a price a day ago, which takes a request of its own), so one slow request cannot hold the round
/// back. The app runs it on the venue's own lane (`service::work_queue`); the venue only says what.
pub struct Background(Vec<Box<dyn FnOnce() + Send>>);

impl Background {
    pub fn new(job: impl FnOnce() + Send + 'static) -> Self {
        Self(vec![Box::new(job)])
    }

    /// Independent lookups can be queued separately so one job never owns a whole page.
    pub(crate) fn batch(jobs: impl Iterator<Item = impl FnOnce() + Send + 'static>) -> Self {
        Self(
            jobs.map(|job| Box::new(job) as Box<dyn FnOnce() + Send>)
                .collect(),
        )
    }

    pub fn into_jobs(self) -> impl Iterator<Item = Box<dyn FnOnce() + Send>> {
        self.0.into_iter()
    }

    pub fn run(self) {
        for job in self.into_jobs() {
            job();
        }
    }
}

impl std::fmt::Debug for Background {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Background")
    }
}

/// What a fetch brought back: prices, the symbols the venue refused by name, and the requests that
/// failed for a reason that is not a symbol's fault (with the symbols they carried). A batch can
/// hold all three, so one bad page never costs the good ones. The engine merges these pages, which
/// is why the work a venue leaves for later is not part of one ([`Fetched`]).
#[derive(Debug, Default)]
pub struct Outcome {
    /// Keyed by the id of `QuoteRequest::symbol`; a symbol the venue did not answer is omitted.
    pub quotes: HashMap<String, SourceQuote>,
    pub rejected: HashSet<String>,
    pub failed: Vec<(Vec<String>, ProviderError)>,
    /// The refusals are the venue's own word about those symbols (a list of everything it has, or
    /// a symbol asked for by name), so they hold even when no neighbour of them was asked for.
    pub complete: bool,
    /// The prices are those last kept, answered without asking: the caller asks again at its
    /// next round instead of after the venue's interval.
    pub provisional: bool,
}

/// One request round's answer: what the engine merges, and the work the venue wants run once the
/// round is in. The two travel apart so that merging pages can neither drop nor duplicate the work.
#[derive(Debug, Default)]
pub struct Fetched {
    pub outcome: Outcome,
    pub background: Option<Background>,
}

impl Fetched {
    pub fn from_quotes(quotes: HashMap<String, SourceQuote>) -> Self {
        Outcome::from_quotes(quotes).into()
    }
}

impl From<Outcome> for Fetched {
    fn from(outcome: Outcome) -> Self {
        Self {
            outcome,
            background: None,
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
impl QuoteRequest {
    /// A request for the market `symbol` names on `source`, on no chain.
    pub fn plain(source: degenview_market_core::DataSource, symbol: &str) -> Self {
        Self {
            symbol: VenueSymbol::new(source, symbol),
            chain: None,
        }
    }
}

impl Outcome {
    pub fn from_quotes(quotes: HashMap<String, SourceQuote>) -> Self {
        Self {
            quotes,
            ..Self::default()
        }
    }

    pub fn failing(symbols: Vec<String>, failure: ProviderError) -> Self {
        Self {
            failed: vec![(symbols, failure)],
            ..Self::default()
        }
    }

    pub fn absorb(&mut self, part: Outcome) {
        for (symbol, quote) in part.quotes {
            self.quotes.entry(symbol).or_insert(quote);
        }
        self.rejected.extend(part.rejected);
        self.failed.extend(part.failed);
        self.complete |= part.complete;
        self.provisional |= part.provisional;
    }

    /// The failure that decides the venue's backoff: a rate limit outranks a plain failure, which
    /// outranks a missing key.
    pub fn worst_failure(&self) -> Option<&ProviderError> {
        self.failed
            .iter()
            .map(|(_, failure)| failure)
            .max_by_key(|failure| match failure.kind {
                ErrorKind::RateLimited => 3,
                ErrorKind::MissingKey => 1,
                _ => 2,
            })
    }
}

/// A venue whose markets are pools on many networks, which a saved pool may not name.
pub trait PoolChains: Send + Sync {
    /// The network of the pool whose address is `address`; `None` when the venue cannot say.
    fn resolve_chain(&self, address: &str) -> Option<String>;
}

pub trait QuoteSource: Send + Sync {
    /// The most markets one request carries, on `market`.
    fn batch_size(&self, market: Market) -> usize;

    /// Whether a glance (the symbol picker's preview) may ask for `symbol`'s price: not where
    /// asking leaves something behind, as MetaTrader's does in its Market Watch.
    fn glances(&self, _symbol: &str) -> bool {
        true
    }

    /// The prices of `requests`, which are all of `market`'s markets. A venue that makes several
    /// requests reports the ones that failed in the `Outcome` and keeps the rest; `Err` is for a
    /// call that failed as a whole.
    fn fetch_quotes(
        &self,
        market: Market,
        requests: &[QuoteRequest],
    ) -> Result<Fetched, ProviderError>;
}
