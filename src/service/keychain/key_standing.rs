//! What the app knows about a saved API key without asking the Keychain, readable from a frame.
//!
//! A key store answers "is a key saved?" from the Keychain item's attributes, which is a system
//! call that can block, behind a lock that a save or a prompting read holds across its own call. A
//! frame can do neither. So each store keeps its answer, and how many times the key changed, in one
//! atomic that the store updates whenever it learns something, and the frame reads that: no lock, no
//! Keychain. Until the store has looked, the answer is unknown; looking is for a worker (see
//! [`api_keys::sample_key`](super::api_keys::sample_key)).

use std::sync::atomic::{AtomicU64, Ordering};

/// How the key a source needs stands: whether it is saved, once the store has looked, and how many
/// times it was saved with another value or removed in this run, so what waits for a key can tell a
/// key that came, went or was replaced from the app starting.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyStamp {
    /// `None` until the store has looked at the Keychain or been written to.
    pub configured: Option<bool>,
    pub revision: u64,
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
                revision: 2
            }
        );
    }
}
