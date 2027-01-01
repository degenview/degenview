//! When a source is asked again: its round's interval, and the pauses after a failure.

use super::Config;
use crate::i18n::tr;
use crate::model::watchlist::quote::refresh_interval_secs;
use crate::service::provider_message::quote_message;
use degenview_market::error::{ErrorKind, ProviderError};
use degenview_market_core::DataSource;

/// How long a source with no key waits. It does not lengthen the pauses after real failures.
const MISSING_KEY_PAUSE_MS: i64 = 60_000;

/// How long a formula's request may be out before it is taken for lost: its lane may be waiting
/// on slow providers.
const FORMULA_CLAIM_MS: i64 = 600_000;

/// The pauses after one failure and the next: each twice as long, up to a cap.
#[derive(Clone, Copy, Default)]
struct Backoff {
    secs: f64,
}

impl Backoff {
    /// How long to wait after `failure`.
    fn pause_ms(&mut self, failure: &ProviderError, config: &Config) -> i64 {
        if failure.kind == ErrorKind::MissingKey {
            return MISSING_KEY_PAUSE_MS;
        }
        let (low, high) = if failure.is_rate_limited() {
            config.rate_limit_backoff
        } else {
            config.failure_backoff
        };
        self.secs = (self.secs * 2.0).max(low).min(high);
        (self.secs * 1_000.0) as i64
    }

    fn reset(&mut self) {
        self.secs = 0.0;
    }
}

/// How often a source's prices are asked for, with a second of slack: rounds drift a little late.
fn interval_ms(source: DataSource) -> i64 {
    refresh_interval_secs(source) as i64 * 1_000 - 1_000
}

/// When one of a source's markets is asked, and how it fares. A listing has its own, as a
/// source's markets are separate APIs, which fail and back off on their own.
pub struct ListingPace {
    backoff: Backoff,
    next_allowed_ms: i64,
    last_poll_ms: i64,
    last_successful_quote_ms: Option<i64>,
    last_error: Option<String>,
}

impl Default for ListingPace {
    fn default() -> Self {
        Self {
            backoff: Backoff::default(),
            next_allowed_ms: i64::MIN,
            last_poll_ms: i64::MIN / 2,
            last_successful_quote_ms: None,
            last_error: None,
        }
    }
}

impl ListingPace {
    /// Whether it may be asked now: not while it backs off from a failure.
    pub fn is_allowed(&self, now: i64) -> bool {
        now >= self.next_allowed_ms
    }

    /// Whether the round of `source` is due.
    pub fn is_due(&self, source: DataSource, now: i64) -> bool {
        self.is_allowed(now) && now - self.last_poll_ms >= interval_ms(source)
    }

    /// When it is asked again, once a failure has made it wait.
    pub fn retry_at_ms(&self) -> Option<i64> {
        (self.next_allowed_ms > 0).then_some(self.next_allowed_ms)
    }

    pub fn last_successful_quote_ms(&self) -> Option<i64> {
        self.last_successful_quote_ms
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn round_began(&mut self, now: i64) {
        self.last_poll_ms = now;
    }

    /// The round's prices were those last kept: the next is due at once.
    pub fn round_was_provisional(&mut self) {
        self.last_poll_ms = i64::MIN / 2;
    }

    pub fn priced(&mut self, now: i64) {
        self.last_successful_quote_ms = Some(now);
    }

    /// A round came back without a failure. `answered` is false when it brought nothing at all: a
    /// symbol is only called bad when its neighbours answered; if nothing did, the source is down.
    pub fn round_succeeded(&mut self, answered: bool) {
        self.backoff.reset();
        self.next_allowed_ms = i64::MIN;
        self.last_error = (!answered).then(|| tr!("The provider returned no quote").to_owned());
    }

    pub fn round_failed(&mut self, failure: &ProviderError, config: &Config, now: i64) {
        self.next_allowed_ms = now + self.backoff.pause_ms(failure, config);
        self.note(failure);
    }

    /// Says what failed without waiting for it: one formula's failing market says nothing of the
    /// others', which ask other hosts, and each waits by its own [`FormulaTurn`].
    pub fn note(&mut self, failure: &ProviderError) {
        self.last_error = Some(quote_message(failure));
    }

    /// The source's socket sent a price: it is up, whatever its last round said.
    pub fn ticked(&mut self, now: i64) {
        self.priced(now);
        self.last_error = None;
        self.next_allowed_ms = i64::MIN;
    }
}

/// When a formula is next asked. A formula's markets are other providers', so it is asked outside
/// the round and backs off on its own.
#[derive(Clone, Copy, Default)]
pub struct FormulaTurn {
    /// When the request now out was handed out.
    asked_ms: Option<i64>,
    next_ms: i64,
    backoff: Backoff,
}

impl FormulaTurn {
    /// Whether its request is out and not yet taken for lost.
    pub fn is_out(&self, now: i64) -> bool {
        self.asked_ms.is_some_and(|at| now - at < FORMULA_CLAIM_MS)
    }

    /// Takes the turn if it is due.
    pub fn claim(&mut self, now: i64) -> bool {
        if self.is_out(now) || now < self.next_ms {
            return false;
        }
        self.asked_ms = Some(now);
        self.next_ms = now + interval_ms(DataSource::Formula);
        true
    }

    /// Its request came back, `failure` being why it has no price.
    pub fn answered(&mut self, failure: Option<&ProviderError>, config: &Config, now: i64) {
        self.asked_ms = None;
        match failure {
            None => self.backoff.reset(),
            // Never sooner than a formula that answered.
            Some(failure) => {
                let pause = self.backoff.pause_ms(failure, config);
                self.next_ms = self.next_ms.max(now + pause);
            }
        }
    }
}
