//! A book numbered by a nonce that goes up by one with every change (Bitvavo): a REST snapshot
//! carries one, and each diff the one it brings the book to. The exchange's engine restarting
//! starts the numbering again while the socket stays connected, so a lower number is not always
//! old news. The socket's own sequence says which it is: each diff follows the one before it, and
//! one that does not, whether it skips ahead or falls back, means the book must be rebuilt.

use super::{BookSync, Verdict};
use crate::depth::BookEvent;

/// How far behind a snapshot the first diff off a socket may be. The ones waiting while the
/// snapshot was fetched are a few hundred behind at most; further than this, the numbering has
/// started again since the snapshot was made, with no earlier diff to show it.
const BUFFERED_AT_MOST: u64 = 100_000;

/// A snapshot fetched over REST, then diffs numbered one after the other.
#[derive(Debug, Default)]
pub struct NonceStream {
    /// The nonce the book holds; none while it waits for a snapshot.
    book: Option<u64>,
    /// The last diff the socket sent, whether the book took it or not.
    socket: Option<u64>,
}

impl BookSync for NonceStream {
    fn judge(&mut self, event: &BookEvent) -> Verdict {
        let nonce = match event {
            BookEvent::Snapshot(snapshot) => {
                self.book = Some(snapshot.id);
                return Verdict::Replace;
            }
            BookEvent::Delta(delta) => delta.last,
        };
        let previous = self.socket.replace(nonce);
        let broken = match (previous, self.book) {
            (Some(previous), _) => nonce != previous + 1,
            (None, Some(book)) => nonce.saturating_add(BUFFERED_AT_MOST) < book,
            (None, None) => false,
        };
        let Some(book) = self.book.filter(|_| !broken) else {
            self.book = None;
            return Verdict::Gap;
        };
        if nonce <= book {
            return Verdict::Stale;
        }
        if nonce > book + 1 {
            self.book = None;
            return Verdict::Gap;
        }
        self.book = Some(nonce);
        Verdict::Apply
    }

    fn needs_snapshot(&self) -> bool {
        self.book.is_none()
    }

    fn is_synced(&self) -> bool {
        !self.needs_snapshot()
    }

    fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::depth::{Delta, Levels, Snapshot};

    fn snapshot(id: u64) -> BookEvent {
        BookEvent::Snapshot(Snapshot {
            id,
            levels: Levels::default(),
        })
    }

    fn diff(nonce: u64) -> BookEvent {
        BookEvent::Delta(Delta {
            previous: None,
            first: nonce,
            last: nonce,
            levels: Levels::default(),
        })
    }

    fn judged(sync: &mut NonceStream, nonces: &[u64]) -> Vec<Verdict> {
        nonces
            .iter()
            .map(|nonce| sync.judge(&diff(*nonce)))
            .collect()
    }

    const AT: u64 = 472_449_000;

    #[test]
    fn diffs_buffered_before_the_snapshot_are_dropped_and_the_next_ones_applied() {
        let mut sync = NonceStream::default();
        assert!(sync.needs_snapshot());
        sync.judge(&snapshot(AT));
        use Verdict::{Apply, Stale};
        assert_eq!(
            judged(&mut sync, &[AT - 1, AT, AT + 1, AT + 2]),
            [Stale, Stale, Apply, Apply]
        );
    }

    #[test]
    fn a_skipped_diff_asks_for_another_snapshot_which_the_sequence_then_follows() {
        let mut sync = NonceStream::default();
        sync.judge(&snapshot(AT));
        judged(&mut sync, &[AT + 1]);
        assert_eq!(sync.judge(&diff(AT + 3)), Verdict::Gap);
        assert!(sync.needs_snapshot());
        sync.judge(&snapshot(AT + 4));
        use Verdict::{Apply, Stale};
        assert_eq!(judged(&mut sync, &[AT + 4, AT + 5]), [Stale, Apply]);
    }

    #[test]
    fn numbering_started_again_rebuilds_the_book() {
        let mut sync = NonceStream::default();
        sync.judge(&snapshot(AT));
        judged(&mut sync, &[AT + 1, AT + 2]);
        assert_eq!(sync.judge(&diff(1)), Verdict::Gap);
        assert!(!sync.is_synced());
        sync.judge(&snapshot(2));
        use Verdict::{Apply, Stale};
        assert_eq!(judged(&mut sync, &[2, 3, 4]), [Stale, Apply, Apply]);
    }

    #[test]
    fn numbering_started_again_before_any_diff_is_seen_by_how_far_back_it_falls() {
        let mut sync = NonceStream::default();
        sync.judge(&snapshot(AT));
        assert_eq!(sync.judge(&diff(7)), Verdict::Gap);
        assert!(sync.needs_snapshot());
    }

    #[test]
    fn a_dropped_connection_forgets_both_sequences() {
        let mut sync = NonceStream::default();
        sync.judge(&snapshot(AT));
        judged(&mut sync, &[AT + 1]);
        sync.reset();
        assert!(sync.needs_snapshot());
        sync.judge(&snapshot(5));
        assert_eq!(sync.judge(&diff(6)), Verdict::Apply);
    }
}
