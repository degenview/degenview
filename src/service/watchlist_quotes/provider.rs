//! Where the quote engine gets prices from: the venues, one batched call per source. Tests
//! substitute a recorder for the live provider.

use crate::model::Listing;
use crate::service::market::venue::quotes::{Outcome, QuoteRequest};
use crate::service::{ProviderError, for_source, venues, work_queue};

/// What the engine asks for prices of: a source's markets in one round, answered by `Outcome`.
pub trait QuoteProvider: Send + Sync {
    /// `requests` are all of `listing`'s markets.
    fn quotes(&self, listing: Listing, requests: &[QuoteRequest])
    -> Result<Outcome, ProviderError>;

    /// The network of a DEX pair saved without one, from its address.
    fn resolve_chain(&self, address: &str) -> Option<String>;
}

/// The prices the app's venues give.
pub struct LiveProvider;

impl QuoteProvider for LiveProvider {
    fn quotes(
        &self,
        listing: Listing,
        requests: &[QuoteRequest],
    ) -> Result<Outcome, ProviderError> {
        if requests.is_empty() {
            return Ok(Outcome::default());
        }
        let Some(venue) = for_source(listing.source).quotes() else {
            return Ok(Outcome::default());
        };
        let mut outcome = venue.fetch_quotes(listing.market, requests)?;
        // What the venue left for after the round runs on its lane, so a slow look-up (Oanda's
        // prices a day ago) cannot hold this round's prices back.
        for job in std::mem::take(&mut outcome.background) {
            work_queue::submit_for(listing.source, move || job.run());
        }
        Ok(outcome)
    }

    fn resolve_chain(&self, address: &str) -> Option<String> {
        venues().find_map(|venue| venue.pool_chains()?.resolve_chain(address))
    }
}
