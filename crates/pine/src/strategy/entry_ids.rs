//! The order in which TradingView goes through the entries of a strategy.
//!
//! A `strategy.exit` without `from_entry` closes each open entry with an order of its own. Which of
//! them fills first shows in the list of trades, as each closes the oldest contracts. It is neither
//! the order the entries were made in nor that of their names, but the one in which a hash table
//! keyed by the entry's id is read. This one was worked out from 202 groups of entries on
//! TradingView and repeats them all; 178 are in `tests/exit_legs.rs`.

use std::sync::Arc;

const FIRST_BUCKETS: usize = 16;

/// The ids that have opened a trade since the strategy began. None is ever taken out, so what was
/// closed long ago still has a say in the size of the table.
#[derive(Clone, Debug)]
pub(super) struct EntryIds {
    /// Shared with the copies made for a rollback: a strategy may name every entry differently.
    buckets: Arc<Vec<Vec<String>>>,
    count: usize,
}

impl Default for EntryIds {
    fn default() -> Self {
        Self {
            buckets: Arc::new(vec![Vec::new(); FIRST_BUCKETS]),
            count: 0,
        }
    }
}

impl EntryIds {
    /// Adds `id`, ahead of the others in its bucket. One that is there keeps its place.
    pub(super) fn add(&mut self, id: &str) {
        let bucket = bucket(id, self.buckets.len());
        if self.buckets[bucket].iter().any(|other| other == id) {
            return;
        }
        let buckets = Arc::make_mut(&mut self.buckets);
        buckets[bucket].insert(0, id.to_owned());
        self.count += 1;
        // Three quarters full, it doubles. The ids of a bucket keep their order.
        if self.count * 4 > buckets.len() * 3 {
            let doubled = buckets.len() * 2;
            let ids = std::mem::replace(buckets, vec![Vec::new(); doubled]);
            for id in ids.into_iter().flatten() {
                buckets[self::bucket(&id, doubled)].push(id);
            }
        }
    }

    /// Where `id` comes when the table is read: its bucket, and its place there.
    pub(super) fn place(&self, id: &str) -> (usize, usize) {
        let bucket = bucket(id, self.buckets.len());
        let ids = &self.buckets[bucket];
        let place = ids.iter().position(|other| other == id);
        (bucket, place.unwrap_or(ids.len()))
    }
}

/// The bucket of `id` among `buckets`, a power of two.
fn bucket(id: &str, buckets: usize) -> usize {
    let hash = id.encode_utf16().fold(0_u32, |hash, unit| {
        hash.wrapping_mul(31).wrapping_add(u32::from(unit))
    });
    (hash ^ (hash >> 16)) as usize & (buckets - 1)
}
