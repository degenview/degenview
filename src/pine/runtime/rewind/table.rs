//! Objects by handle, whose changes since a checkpoint can be taken back.

use std::ops::{Deref, DerefMut};

use crate::pine::runtime::fast_hash::FastMap;

/// An entry out of its table (`Table::lend`), or a value that stands in for one (`Lent::copy`).
#[derive(Debug)]
pub struct Lent<V> {
    value: V,
    /// The value as it was lent, kept from the first mutable borrow on.
    before: Option<V>,
    wanted: bool,
}

impl<V> Lent<V> {
    /// A copy to work on while the entry stays in the table; put it back with `Table::insert`.
    pub fn copy(value: V) -> Self {
        Self {
            value,
            before: None,
            wanted: false,
        }
    }

    pub fn into_inner(self) -> V {
        self.value
    }
}

impl<V> Deref for Lent<V> {
    type Target = V;

    fn deref(&self) -> &V {
        &self.value
    }
}

impl<V: Clone> DerefMut for Lent<V> {
    fn deref_mut(&mut self) -> &mut V {
        if self.wanted && self.before.is_none() {
            self.before = Some(self.value.clone());
        }
        &mut self.value
    }
}

/// A map read as a `FastMap` and changed through its own methods. A checkpoint costs nothing
/// however many entries there are: an entry is copied the first time it changes after one.
#[derive(Clone, Debug)]
pub struct Table<V> {
    entries: FastMap<usize, V>,
    /// Per checkpoint, what the keys changed since then held at it (`None`: nothing).
    marks: Vec<FastMap<usize, Option<V>>>,
}

impl<V: Clone> Table<V> {
    pub fn insert(&mut self, key: usize, value: V) -> Option<V> {
        self.preserve(key);
        self.entries.insert(key, value)
    }

    pub fn remove(&mut self, key: &usize) -> Option<V> {
        self.preserve(*key);
        self.entries.remove(key)
    }

    pub fn get_mut(&mut self, key: &usize) -> Option<&mut V> {
        self.preserve(*key);
        self.entries.get_mut(key)
    }

    /// Takes `key`'s entry out, to work on while the rest of the state is borrowed. It copies
    /// itself the first time it is borrowed mutably, if a checkpoint still needs it as it was, so
    /// reading it costs nothing. `give_back` returns it.
    pub fn lend(&mut self, key: &usize) -> Option<Lent<V>> {
        let wanted = self.marks.iter().any(|mark| !mark.contains_key(key));
        self.entries.remove(key).map(|value| Lent {
            value,
            before: None,
            wanted,
        })
    }

    /// Returns an entry `lend` took out.
    pub fn give_back(&mut self, key: usize, lent: Lent<V>) {
        if let Some(before) = lent.before {
            let mut needing = self
                .marks
                .iter_mut()
                .filter(|mark| !mark.contains_key(&key));
            // The newest mark takes the copy itself; older ones, if any, copies of it.
            if let Some(newest) = needing.next_back() {
                for mark in needing {
                    mark.insert(key, Some(before.clone()));
                }
                newest.insert(key, Some(before));
            }
        }
        self.entries.insert(key, lent.value);
    }

    /// Whether a `rewind` would put `key` back: it was written since a checkpoint still there.
    pub fn changed(&self, key: usize) -> bool {
        self.marks.iter().any(|mark| mark.contains_key(&key))
    }

    /// Drops the entries `keep` refuses.
    pub fn retain(&mut self, keep: impl Fn(&usize, &V) -> bool) {
        if self.marks.is_empty() {
            self.entries.retain(|key, value| keep(key, value));
            return;
        }
        let dropped: Vec<usize> = self
            .entries
            .iter()
            .filter(|(key, value)| !keep(key, value))
            .map(|(key, _)| *key)
            .collect();
        for key in dropped {
            self.remove(&key);
        }
    }

    pub fn checkpoint(&mut self) {
        self.marks.push(FastMap::default());
    }

    /// Keeps what changed since the newest checkpoint and forgets it.
    pub fn release(&mut self) {
        self.marks.pop();
    }

    /// Goes back to the newest checkpoint; false when there is none.
    pub fn rewind(&mut self) -> bool {
        let Some(mark) = self.marks.pop() else {
            return false;
        };
        for (key, value) in mark {
            match value {
                Some(value) => self.entries.insert(key, value),
                None => self.entries.remove(&key),
            };
        }
        true
    }

    /// Called before `key` changes. Every write to a collection asks, and outside a request's
    /// throw-away evaluations there is nothing to record: the answer to that stays inline.
    #[inline]
    fn preserve(&mut self, key: usize) {
        if !self.marks.is_empty() {
            self.record(key);
        }
    }

    #[inline(never)]
    fn record(&mut self, key: usize) {
        for mark in &mut self.marks {
            mark.entry(key)
                .or_insert_with(|| self.entries.get(&key).cloned());
        }
    }
}

impl<V> Deref for Table<V> {
    type Target = FastMap<usize, V>;

    fn deref(&self) -> &FastMap<usize, V> {
        &self.entries
    }
}

impl<V> Default for Table<V> {
    fn default() -> Self {
        Self {
            entries: FastMap::default(),
            marks: Vec::new(),
        }
    }
}

/// Two tables are equal when they read the same, whatever could still be taken back.
impl<V: PartialEq> PartialEq for Table<V> {
    fn eq(&self, other: &Self) -> bool {
        self.entries == other.entries
    }
}

impl<'a, V> IntoIterator for &'a Table<V> {
    type Item = (&'a usize, &'a V);
    type IntoIter = std::collections::hash_map::Iter<'a, usize, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.iter()
    }
}
