//! When the calendar is asked again: after a while, sooner while a release that is out still lacks
//! its figure, and after a failure soon, keeping the last good answer.

#[cfg(test)]
mod tests;

use crate::{EconomicEvent, Error};
use std::sync::Arc;

/// How long an answer is trusted: the calendar changes by the day.
pub const FRESH_MS: i64 = 15 * 60_000;
/// How often a release that is out, with its figure still missing, is asked about again.
pub const AWAITING_MS: i64 = 60_000;
/// How long after its time a release is still awaited.
pub const AWAITED_FOR_MS: i64 = 30 * 60_000;
/// After a fetch that failed.
pub const RETRY_MS: i64 = 60_000;
/// The list of economies all but never changes.
pub const COUNTRIES_FRESH_MS: i64 = 24 * 3_600_000;

/// What is held of one thing asked of the provider.
pub struct Held<T> {
    /// The last good answer.
    pub known: Arc<T>,
    /// Why the last fetch failed.
    pub error: Option<Error>,
    /// Whether an answer, good or bad, has come at all.
    pub answered: bool,
    /// When it is to be asked for again.
    pub due_ms: i64,
}

impl<T: Default> Default for Held<T> {
    fn default() -> Self {
        Self {
            known: Arc::default(),
            error: None,
            answered: false,
            due_ms: 0,
        }
    }
}

impl<T> Held<T> {
    /// Takes an answer that came at `now`; `next_due` says how long a good one lasts.
    pub fn take(&mut self, answer: Result<T, Error>, now: i64, next_due: fn(&T, i64) -> i64) {
        self.answered = true;
        match answer {
            Ok(known) => {
                self.due_ms = next_due(&known, now);
                self.known = Arc::new(known);
                self.error = None;
            }
            Err(error) => {
                self.due_ms = now + RETRY_MS;
                self.error = Some(error);
            }
        }
    }
}

impl Held<Vec<EconomicEvent>> {
    /// Takes an answer of releases, which lasts as [`next_due`] says.
    pub fn take_releases(&mut self, answer: Result<Vec<EconomicEvent>, Error>, now: i64) {
        self.take(answer, now, |events, now| next_due(events, now));
    }
}

/// When a list fetched at `now` is to be fetched again: sooner than [`FRESH_MS`] while a release
/// that is out still lacks its figure, and right after the next one comes out.
pub fn next_due(events: &[EconomicEvent], now: i64) -> i64 {
    // Only a release with a figure to expect is awaited: a speech never gets one.
    let numbered = |event: &&EconomicEvent| event.forecast.is_some() || event.prior.is_some();
    let awaiting = events.iter().filter(numbered).any(|event| {
        event.exact_time
            && event.actual.is_none()
            && event.at_ms <= now
            && now - event.at_ms < AWAITED_FOR_MS
    });
    if awaiting {
        return now + AWAITING_MS;
    }
    events
        .iter()
        .filter(numbered)
        .filter(|event| event.exact_time && event.at_ms > now)
        .map(|event| event.at_ms + AWAITING_MS / 2)
        .min()
        .map_or(now + FRESH_MS, |next| next.min(now + FRESH_MS))
}
