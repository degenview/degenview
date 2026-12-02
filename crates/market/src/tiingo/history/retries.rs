//! What is remembered of downloads that were tried, so none is tried again too soon: a failure
//! that is Tiingo's as a whole pauses every download, and each pair keeps how its own last attempts
//! ended, who is downloading it and whether a quote round has already handed it back.

use crate::error::{ErrorKind, ProviderError};
use degenview_market_core::lock::lock;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How long a failure that is Tiingo's as a whole pauses every download.
pub(in crate::tiingo) const SOURCE_RETRY: Duration = Duration::from_secs(5 * 60);

#[derive(Default)]
pub(super) struct Retries {
    /// The last failure that was Tiingo's as a whole, and when: every download waits it out.
    paused: Mutex<Option<Attempt>>,
    pairs: Mutex<HashMap<String, Pair>>,
}

/// A download attempt: when, and the failure it ended in, if it did.
#[derive(Clone)]
pub(super) struct Attempt {
    at_ms: i64,
    pub(super) failure: Option<ProviderError>,
}

impl Attempt {
    fn within(&self, now_ms: i64, wait: Duration) -> bool {
        now_ms - self.at_ms < wait.as_millis() as i64
    }
}

#[derive(Default)]
struct Pair {
    /// The last attempt to bring the pair up to date.
    newest: Option<Attempt>,
    /// The last failure of its own that its older history ended in.
    older: Option<Attempt>,
    /// Whether a download a quote round handed back is bringing it up to date.
    claimed: bool,
    /// Held while the pair is downloaded.
    turn: Arc<Mutex<()>>,
}

/// The pairs a handed-back download claimed; dropping it, run or not, lets a round claim them
/// again.
pub(in crate::tiingo) struct Claim {
    retries: Arc<Retries>,
    pub(in crate::tiingo) symbols: Vec<String>,
}

impl Drop for Claim {
    fn drop(&mut self) {
        let mut pairs = lock(&self.retries.pairs);
        for symbol in &self.symbols {
            if let Some(pair) = pairs.get_mut(symbol) {
                pair.claimed = false;
            }
        }
    }
}

impl Retries {
    fn pair<T>(&self, symbol: &str, work: impl FnOnce(&mut Pair) -> T) -> T {
        work(lock(&self.pairs).entry(symbol.to_owned()).or_default())
    }

    /// Why every download waits at `now_ms`, if it does.
    pub(super) fn pause(&self, now_ms: i64) -> Option<ProviderError> {
        lock(&self.paused)
            .as_ref()
            .filter(|paused| paused.within(now_ms, SOURCE_RETRY))
            .and_then(|paused| paused.failure.clone())
    }

    /// Pauses every download for [`SOURCE_RETRY`] after `failure`, which is Tiingo's as a whole.
    pub(super) fn pause_for(&self, failure: &ProviderError, now_ms: i64) {
        *lock(&self.paused) = Some(Attempt {
            at_ms: now_ms,
            failure: Some(failure.clone()),
        });
    }

    pub(super) fn resume(&self) {
        *lock(&self.paused) = None;
    }

    /// Forgets how each pair's attempts ended; who is downloading or claimed one stays.
    pub(super) fn forget_attempts(&self) {
        for pair in lock(&self.pairs).values_mut() {
            pair.newest = None;
            pair.older = None;
        }
    }

    /// The lock held while `symbol` is downloaded.
    pub(super) fn turn(&self, symbol: &str) -> Arc<Mutex<()>> {
        self.pair(symbol, |pair| pair.turn.clone())
    }

    /// The attempt to bring `symbol` up to date made within `wait` of `now_ms`, if any.
    pub(super) fn recent(&self, symbol: &str, now_ms: i64, wait: Duration) -> Option<Attempt> {
        self.pair(symbol, |pair| {
            pair.newest
                .clone()
                .filter(|attempt| attempt.within(now_ms, wait))
        })
    }

    /// Remembers that `symbol` is being brought up to date from `now_ms`.
    pub(super) fn began(&self, symbol: &str, now_ms: i64) {
        self.pair(symbol, |pair| {
            pair.newest = Some(Attempt {
                at_ms: now_ms,
                failure: None,
            });
        });
    }

    /// Remembers how bringing `symbol` up to date failed. A failure that is not the pair's own
    /// leaves no attempt: the pair is asked again as soon as Tiingo may be.
    pub(super) fn failed(&self, symbol: &str, failure: &ProviderError) {
        self.pair(symbol, |pair| {
            if !is_the_pairs_own(failure) {
                pair.newest = None;
            } else if let Some(attempt) = &mut pair.newest {
                attempt.failure = Some(failure.clone());
            }
        });
    }

    /// The failure of its own that `symbol`'s older history ended in within `wait` of `now_ms`.
    pub(super) fn older_failure(
        &self,
        symbol: &str,
        now_ms: i64,
        wait: Duration,
    ) -> Option<ProviderError> {
        self.pair(symbol, |pair| {
            pair.older
                .as_ref()
                .filter(|attempt| attempt.within(now_ms, wait))
                .and_then(|attempt| attempt.failure.clone())
        })
    }

    pub(super) fn older_failed(&self, symbol: &str, now_ms: i64, failure: &ProviderError) {
        self.pair(symbol, |pair| {
            pair.older = Some(Attempt {
                at_ms: now_ms,
                failure: Some(failure.clone()),
            });
        });
    }

    /// Claims those of `symbols` no handed-back download is already bringing up to date.
    pub(super) fn claim(self: &Arc<Self>, symbols: Vec<String>) -> Option<Claim> {
        let symbols: Vec<String> = symbols
            .into_iter()
            .filter(|symbol| self.pair(symbol, |pair| !std::mem::replace(&mut pair.claimed, true)))
            .collect();
        (!symbols.is_empty()).then(|| Claim {
            retries: Arc::clone(self),
            symbols,
        })
    }
}

/// Whether a failed download says something about the pair alone (an answer that could not be
/// read), not about Tiingo, the key, the network, the budget or the archive.
pub(super) fn is_the_pairs_own(error: &ProviderError) -> bool {
    !error.is_rate_limited()
        && !error.is_transient()
        && !matches!(
            error.kind,
            ErrorKind::Unauthorized
                | ErrorKind::MissingKey
                | ErrorKind::Blocked
                | ErrorKind::Archive(_)
                | ErrorKind::Transport(_)
        )
}
