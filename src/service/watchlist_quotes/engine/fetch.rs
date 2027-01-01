//! Asking the venues: a round's batches in pages, and what a refused page holds. No lock on the
//! engine is ever held across a request.

use super::super::provider::QuoteProvider;
use super::{Engine, Planned};
use degenview_market::error::{ErrorKind, ProviderError, Scope};
use degenview_market::venue::quotes::{Outcome, QuoteRequest};
use degenview_market_core::lock::lock;
use degenview_market_core::{InstrumentId, Listing};
use std::sync::Mutex;

/// The most requests one source may spend in a round looking for the symbols a provider
/// refuses: enough for several delisted markets in a full batch, far below one request per
/// symbol. What it cannot isolate is reported as failed, not retried.
pub(super) const ISOLATION_BUDGET: usize = 64;

/// Fetches a batch in provider-sized pages. When the provider rejects a page outright,
/// halves it until the bad symbols are found, so one delisted market does not blank the
/// list. A rate limit stops the round's remaining requests at once.
fn fetch(provider: &dyn QuoteProvider, listing: Listing, requests: &[QuoteRequest]) -> Outcome {
    let mut budget = ISOLATION_BUDGET;
    let mut merged = Outcome::default();
    let mut limited: Option<ProviderError> = None;
    for page in requests.chunks(provider.batch_size(listing).max(1)) {
        if let Some(failure) = &limited {
            merged.absorb(Outcome::failing(symbols(page), failure.clone()));
            continue;
        }
        let part = fetch_page(provider, listing, page, &mut budget);
        if part
            .failed
            .iter()
            .any(|(_, failure)| failure.is_rate_limited())
        {
            limited = Some(ProviderError::new(listing, ErrorKind::RateLimited));
        }
        merged.absorb(part);
    }
    merged
}

fn symbols(requests: &[QuoteRequest]) -> Vec<String> {
    requests
        .iter()
        .map(|request| request.symbol.as_str().to_owned())
        .collect()
}

/// One page: asks the provider; on a rejection, isolates the refused symbols.
fn fetch_page(
    provider: &dyn QuoteProvider,
    listing: Listing,
    requests: &[QuoteRequest],
    budget: &mut usize,
) -> Outcome {
    let outcome = bisect(provider, listing, requests, budget);
    // Every symbol of a page refused one by one is the page's fault, not theirs: a request
    // the provider will not take (a revoked key, a region, a changed endpoint) must back
    // the source off, not mark a whole library as unknown markets. Refusals that are the
    // provider's own word (`Outcome::complete`) stand.
    if requests.len() > 1
        && !outcome.complete
        && outcome.quotes.is_empty()
        && outcome.failed.is_empty()
        && outcome.rejected.len() == requests.len()
    {
        return Outcome::failing(
            symbols(requests),
            ProviderError::new(listing, ErrorKind::Unisolated),
        );
    }
    outcome
}

fn bisect(
    provider: &dyn QuoteProvider,
    listing: Listing,
    requests: &[QuoteRequest],
    budget: &mut usize,
) -> Outcome {
    match provider.quotes(listing, requests) {
        Ok(outcome) => outcome,
        Err(failure) if failure.kind.scope() == Scope::Symbol => {
            if requests.len() <= 1 {
                return Outcome {
                    rejected: requests
                        .iter()
                        .map(|request| request.symbol.as_str().to_owned())
                        .collect(),
                    ..Outcome::default()
                };
            }
            if *budget < 2 {
                return Outcome::failing(
                    symbols(requests),
                    ProviderError::new(listing, ErrorKind::Unisolated),
                );
            }
            *budget -= 2;
            let (first, second) = requests.split_at(requests.len() / 2);
            let mut merged = bisect(provider, listing, first, budget);
            // A rate limit in one half means the other half would meet it too.
            if merged
                .failed
                .iter()
                .any(|(_, failure)| failure.is_rate_limited())
            {
                merged.absorb(Outcome::failing(
                    symbols(second),
                    ProviderError::new(listing, ErrorKind::RateLimited),
                ));
            } else {
                merged.absorb(bisect(provider, listing, second, budget));
            }
            merged
        }
        Err(failure) => Outcome::failing(symbols(requests), failure),
    }
}

/// Asks a batch [`Engine::claim_formulas`] handed out and takes in the answer. The engine lock
/// is not held across the requests.
pub fn fetch_claimed(
    engine: &Mutex<Engine>,
    provider: &dyn QuoteProvider,
    planned: &Planned,
    now: &dyn Fn() -> i64,
) {
    let requests: Vec<QuoteRequest> = planned
        .requests
        .iter()
        .map(|(_, request)| request.clone())
        .collect();
    let outcome = fetch(provider, planned.listing, &requests);
    lock(engine).apply(planned, &outcome, now());
}

/// One full round against a shared engine: look up missing DEX networks, plan, fetch every
/// due source in parallel, apply. The engine lock is never held across network calls.
pub fn poll(engine: &Mutex<Engine>, provider: &dyn QuoteProvider, now: &dyn Fn() -> i64) {
    let missing = lock(engine).missing_chains();
    for instrument in missing {
        let chain = provider.resolve_chain(instrument.source, &instrument.symbol);
        lock(engine).set_chain(&instrument, chain, now());
    }

    fetch_round(engine, provider, now);
}

/// The prices of every source that is due, fetched in parallel and applied.
fn fetch_round(engine: &Mutex<Engine>, provider: &dyn QuoteProvider, now: &dyn Fn() -> i64) {
    let plan = lock(engine).plan(now());
    if plan.is_empty() {
        return;
    }
    let outcomes: Vec<Outcome> = std::thread::scope(|scope| {
        let handles: Vec<_> = plan
            .iter()
            .map(|planned| {
                let requests: Vec<QuoteRequest> = planned
                    .requests
                    .iter()
                    .map(|(_, request)| request.clone())
                    .collect();
                scope.spawn(move || fetch(provider, planned.listing, &requests))
            })
            .collect();
        handles
            .into_iter()
            .zip(&plan)
            .map(|(handle, planned)| {
                handle.join().unwrap_or_else(|_| {
                    Outcome::failing(
                        planned
                            .requests
                            .iter()
                            .map(|(_, request)| request.symbol.as_str().to_owned())
                            .collect(),
                        ProviderError::interrupted(planned.listing),
                    )
                })
            })
            .collect()
    });

    let received_at = now();
    let mut guard = lock(engine);
    for (planned, outcome) in plan.iter().zip(&outcomes) {
        guard.apply(planned, outcome, received_at);
    }
}

/// One look-up of a market's previous daily close, as the coordinator runs it on the source's own
/// lane: the candles are read with no lock held, so a slow endpoint holds nothing else back. A
/// look-up that fails is recorded as none and asked again after `Config::reference_retry_ms`.
pub fn look_up_reference(
    engine: &Mutex<Engine>,
    provider: &dyn QuoteProvider,
    instrument: &InstrumentId,
    asked_at: i64,
) {
    let price = provider.day_reference(instrument, asked_at).ok().flatten();
    lock(engine).set_reference(instrument, price, asked_at);
}
