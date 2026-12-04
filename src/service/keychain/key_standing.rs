//! What the app knows about a saved API key without asking the Keychain, readable from a frame.
//!
//! A key store answers "is a key saved?" from the Keychain item's attributes, which is a system
//! call that can block, behind a lock that a save or a prompting read holds across its own call. A
//! frame can do neither. So each store keeps its answer, and how many times the key changed, in one
//! atomic that the store updates whenever it learns something, and the frame reads that: no lock, no
//! Keychain. Until the store has looked, the answer is unknown; looking is for a worker (see
//! [`api_keys::sample_key`](super::api_keys::sample_key)).

use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

/// How the key a source needs stands: whether it is saved, once the store has looked, and how many
/// times it was saved with another value or removed in this run, so what waits for a key can tell a
/// key that came, went or was replaced from the app starting.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyStamp {
    /// `None` until the store has looked at the Keychain or been written to.
    pub configured: Option<bool>,
    /// The run of the app that counted `revision`, see [`run`].
    pub run: u64,
    pub revision: u64,
}

/// Which run of the app this is, so what is written down about a key can say which run's count of
/// changes it holds: a count of one run is not one of another. A random number, chosen on first
/// use and never zero: a clock can repeat itself or be set back, and then two runs would count
/// as one.
pub fn run() -> u64 {
    static RUN: LazyLock<u64> = LazyLock::new(|| {
        let mut bytes = [0u8; 8];
        if getrandom::fill(&mut bytes).is_err() {
            // No OS randomness: the clock, rather than fail.
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_nanos() as u64);
            bytes = nanos.to_le_bytes();
        }
        u64::from_le_bytes(bytes).max(1)
    });
    *RUN
}

/// The state bits: 0 is unknown.
const ABSENT: u64 = 1;
const PRESENT: u64 = 2;
const CONFIGURED_BITS: u32 = 2;
const CONFIGURED_MASK: u64 = (1 << CONFIGURED_BITS) - 1;

/// A store's [`KeyStamp`], packed in one atomic so a read sees a state and the count that
/// belong together.
///
/// Only the store writes it, and only with its own lock held, so the read-then-write of an update
/// does not race another update; readers take no lock.
#[derive(Default)]
pub(super) struct KeyStanding(AtomicU64);

impl KeyStanding {
    pub fn stamp(&self) -> KeyStamp {
        let packed = self.0.load(Ordering::Acquire);
        KeyStamp {
            configured: match packed & CONFIGURED_MASK {
                ABSENT => Some(false),
                PRESENT => Some(true),
                _ => None,
            },
            run: run(),
            revision: packed >> CONFIGURED_BITS,
        }
    }

    /// The store looked at the Keychain and found the key `configured` or not. Not a change.
    pub fn observed(&self, configured: bool) {
        self.written(configured, false);
    }

    /// The store wrote the key, which is `configured` now; `changed` when that is not what was
    /// saved before.
    pub fn written(&self, configured: bool, changed: bool) {
        let revision = (self.0.load(Ordering::Acquire) >> CONFIGURED_BITS) + u64::from(changed);
        let state = if configured { PRESENT } else { ABSENT };
        self.0
            .store(revision << CONFIGURED_BITS | state, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_store_knows_nothing_until_it_has_looked() {
        let standing = KeyStanding::default();
        assert_eq!(
            standing.stamp(),
            KeyStamp {
                configured: None,
                run: run(),
                revision: 0
            }
        );
        standing.observed(true);
        assert_eq!(standing.stamp().configured, Some(true));
        assert_eq!(standing.stamp().revision, 0, "looking is not a change");
    }

    #[test]
    fn only_a_write_that_changed_the_key_is_counted() {
        let standing = KeyStanding::default();
        standing.written(true, true);
        standing.written(true, false);
        standing.written(false, true);
        assert_eq!(
            standing.stamp(),
            KeyStamp {
                configured: Some(false),
                run: run(),
                revision: 2
            }
        );
    }
}
