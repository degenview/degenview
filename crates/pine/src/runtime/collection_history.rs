//! What `name[n]` reads of an array, a map or a matrix.
//!
//! The rules are TradingView's, measured 2026-12-02, but for how far back a list is kept
//! ([`LONGEST`], [`MOST_ELEMENTS`]) and what a function reads that runs again on one bar
//! (`Session::past_collection`). `a[n]` holds what `a` held as that bar ended:
//! later changes do not reach it. It cannot be written to on the bar that reads it, not through a
//! slice of it either, while a `copy()` of it can, and so can a variable that kept it once the bar is
//! past; the history stays as it was then too. `a[0]` is the collection itself, and an object is
//! never held as it was: `o[1]` is the same object, and so are the objects in `a[1]`.
//!
//! So a confirmed bar puts a snapshot in the history of every series the program reads back
//! (`Session::commit_histories`), and a read gives out a copy of it. The copy is what a variable can
//! keep and write to later. Neither copies any elements until something writes to the collection
//! (`runtime::shared`), but for a slice, whose elements are another array's; so a list that changes on
//! every bar is copied once a bar. A bar that reads one entry twice gets one copy.

use super::arrays::Array;
use super::containers::{Map, Matrix};
use super::fast_hash::{FastMap, FastSet};
use super::state::RuntimeState;
use super::value::{RefKind, RuntimeValue};

/// How many bars back a collection is kept: TradingView's longest history buffer. Unlike a number,
/// each bar's can be large, and a computed offset would keep them all.
pub(crate) const LONGEST: usize = 5_000;

/// The most elements the histories' snapshots hold together, a few hundred MB of numbers. An array
/// that grows on every bar and is read any number of bars back would otherwise take gigabytes. The
/// collections a bar snapshots share it evenly, and each history forgets its oldest first
/// ([`FORGOTTEN`]). A history that stopped changing keeps what it had, and every `request.security`
/// series has a budget of its own.
pub(crate) const MOST_ELEMENTS: usize = 8_000_000;

/// What an entry of a map counts for among [`MOST_ELEMENTS`]: its key is kept twice, and a table is
/// never full.
const MAP_ENTRY: usize = 4;

/// The handle a history has in place of a snapshot that was forgotten. No collection has it, and
/// reading it stops the script: `na` would say that there was none.
const FORGOTTEN: usize = 0;

/// TradingView's text (RE10051) for a write to an array or a matrix read from a history.
pub(crate) const HISTORICAL_ELEMENTS: &str =
    "Cannot modify the elements of a historical array or any slices of that array.";

/// The collections the running bar has read from a history.
#[derive(Clone, Debug, Default)]
pub struct HistoricalReads {
    /// The copy given out, by the snapshot and how many bars back it was read: one snapshot stands
    /// for every bar on which nothing changed, and those are different collections to the script.
    copies: FastMap<(usize, usize), usize>,
    /// Those copies, which nothing may write to while the bar runs.
    given_out: FastSet<usize>,
    /// Set while the debugger works out an expression.
    inspecting: bool,
}

impl HistoricalReads {
    /// For the debugger's expressions, which can neither write to a collection nor keep one: a read
    /// gives the snapshot itself, so nothing is made that the script could come across.
    pub(crate) fn inspecting() -> Self {
        Self {
            inspecting: true,
            ..Self::default()
        }
    }

    pub(crate) fn is_inspecting(&self) -> bool {
        self.inspecting
    }

    /// Whether the collection `id` was read from a history on this bar.
    pub(crate) fn contains(&self, id: usize) -> bool {
        !self.given_out.is_empty() && self.given_out.contains(&id)
    }

    /// The snapshot the collection `copy` was read from, if this bar read it from a history.
    pub(crate) fn source_of(&self, copy: usize) -> Option<usize> {
        self.copies
            .iter()
            .find(|(_, given)| **given == copy)
            .map(|((snapshot, _), _)| *snapshot)
    }

    /// Marks `id` as read from a history on this bar: a `varip` kept it across a tick's rollback.
    pub(crate) fn hold(&mut self, id: usize) {
        self.given_out.insert(id);
    }

    /// The bar is over: what it kept of a history is its own from here on.
    pub(crate) fn clear(&mut self) {
        self.copies.clear();
        self.given_out.clear();
    }
}

/// Whether `value` is an array, a map or a matrix.
pub(crate) fn is_collection(value: &RuntimeValue) -> bool {
    matches!(
        value,
        RuntimeValue::Ref(RefKind::Array | RefKind::Map | RefKind::Matrix, _)
    )
}

/// The snapshots one bar takes, by the collection, so two names of one share it.
#[derive(Default)]
pub(crate) struct Snapshots(FastMap<usize, RuntimeValue>);

impl Snapshots {
    /// How many collections the bar took a snapshot of.
    pub(crate) fn collections(&self) -> usize {
        self.0.len()
    }
}

impl RuntimeState {
    /// What the history of a series that ends the bar with `value` keeps of it. `earlier` is that
    /// history's entry before this one, kept again where nothing changed: a list a script fills once
    /// is stored once. None for a value that is no collection, which is kept as it is.
    pub(crate) fn snapshot(
        &mut self,
        value: &RuntimeValue,
        earlier: Option<&RuntimeValue>,
        taken: &mut Snapshots,
    ) -> Option<RuntimeValue> {
        let &RuntimeValue::Ref(kind, id) = value else {
            return None;
        };
        if !is_collection(value) {
            return None;
        }
        if let Some(snapshot) = taken.0.get(&id) {
            return Some(snapshot.clone());
        }
        let snapshot = match earlier {
            Some(earlier) if self.is_unchanged(kind, id, earlier) => earlier.clone(),
            _ => self.copy_collection(kind, id)?,
        };
        taken.0.insert(id, snapshot.clone());
        Some(snapshot)
    }

    /// What reading `snapshot` out of a history, `back` bars back, gives the script; an error's text
    /// where it was too long ago to be kept.
    pub(crate) fn read_snapshot(
        &mut self,
        snapshot: &RuntimeValue,
        back: usize,
    ) -> Result<RuntimeValue, String> {
        let &RuntimeValue::Ref(kind, id) = snapshot else {
            return Ok(RuntimeValue::Na);
        };
        if back > LONGEST {
            return Err(format!(
                "The requested historical offset ({back}) is beyond the {LONGEST} bars that arrays, maps and matrices are kept for."
            ));
        }
        if id == FORGOTTEN {
            return Err(format!(
                "What the collection held {back} bars ago is no longer kept: its history is too large."
            ));
        }
        if self.historical.inspecting {
            return Ok(snapshot.clone());
        }
        if let Some(&copy) = self.historical.copies.get(&(id, back)) {
            return Ok(RuntimeValue::Ref(kind, copy));
        }
        let Some(value) = self.copy_collection(kind, id) else {
            return Ok(RuntimeValue::Na);
        };
        if let RuntimeValue::Ref(_, copy) = value {
            self.historical.copies.insert((id, back), copy);
            self.historical.given_out.insert(copy);
        }
        Ok(value)
    }

    /// Called before a function runs on the collection `id`. False where it `writes` and may not,
    /// as the running bar read the collection from a history. Where the write copies the elements
    /// first, that is the moment there is more to free, and it is weighed.
    pub(crate) fn may_run(
        &mut self,
        kind: RefKind,
        id: usize,
        writes: impl FnOnce() -> bool,
    ) -> bool {
        // A read is the common case, and looks nothing up.
        if !writes() {
            return true;
        }
        let past = self.historical.contains(id);
        let shared = || match kind {
            RefKind::Array => {
                matches!(self.arrays.get(&id), Some(Array::Own(items)) if items.is_shared())
            }
            RefKind::Map => self.maps.get(&id).is_some_and(Map::is_shared),
            RefKind::Matrix => self.matrices.get(&id).is_some_and(Matrix::is_shared),
            _ => false,
        };
        if !past && shared() {
            self.sweep
                .copied(self.elements(&RuntimeValue::Ref(kind, id)));
        }
        !past
    }

    /// How many elements the collection `value` holds.
    fn elements(&self, value: &RuntimeValue) -> usize {
        match value {
            RuntimeValue::Ref(RefKind::Array, id) => {
                self.arrays.get(id).map_or(0, |array| array.own().len())
            }
            RuntimeValue::Ref(RefKind::Map, id) => self.maps.get(id).map_or(0, Map::count),
            RuntimeValue::Ref(RefKind::Matrix, id) => {
                self.matrices.get(id).map_or(0, Matrix::count)
            }
            _ => 0,
        }
    }

    /// Forgets the oldest snapshots of the history `series` where those the program can still read,
    /// up to `depth` bars back, hold more than `most` elements together. The newest always stays.
    pub(crate) fn forget_oldest_snapshots(&mut self, series: &str, depth: usize, most: usize) {
        let Some(history) = self.histories.get(series) else {
            return;
        };
        let depth = depth.min(LONGEST);
        let weight = |value: &RuntimeValue| {
            self.elements(value)
                * match value {
                    RuntimeValue::Ref(RefKind::Map, _) => MAP_ENTRY,
                    _ => 1,
                }
        };
        // Nearly every history: even if each bar's were as large as this one, they would fit.
        let newest = history.last().map_or(0, weight);
        if newest.saturating_mul(depth) <= most {
            return;
        }
        let end = history.len();
        let oldest = end.saturating_sub(depth);
        let mut held = 0;
        let mut kept_from = end;
        for (index, value) in history.iter().enumerate().skip(oldest).rev() {
            // A run of one snapshot is one collection.
            if history.get(index + 1) != Some(value) {
                held += weight(value);
            }
            if held > most && index + 1 < end {
                break;
            }
            kept_from = index;
        }
        let Some(history) = self.histories.get_mut(series) else {
            return;
        };
        // From the newest: those before one that is forgotten are too.
        for index in (oldest..kept_from).rev() {
            match history[index] {
                RuntimeValue::Ref(_, FORGOTTEN) => break,
                RuntimeValue::Ref(kind, _) if is_collection(&history[index]) => {
                    history.replace(index, RuntimeValue::Ref(kind, FORGOTTEN));
                }
                _ => {}
            }
        }
    }

    /// Whether the collection `id` is as it was when `snapshot` was taken of it.
    fn is_unchanged(&self, kind: RefKind, id: usize, snapshot: &RuntimeValue) -> bool {
        let &RuntimeValue::Ref(snapshot_kind, snapshot) = snapshot else {
            return false;
        };
        if kind != snapshot_kind {
            return false;
        }
        match kind {
            RefKind::Array => match (self.arrays.get(&id), self.arrays.get(&snapshot)) {
                (Some(Array::Own(items)), Some(Array::Own(kept))) => items.is_shared_with(kept),
                // A slice has no storage of its own to compare.
                (Some(_), Some(Array::Own(kept))) => self.arrays.items(id) == Some(kept.as_slice()),
                _ => false,
            },
            RefKind::Map => match (self.maps.get(&id), self.maps.get(&snapshot)) {
                (Some(map), Some(kept)) => map.is_shared_with(kept),
                _ => false,
            },
            RefKind::Matrix => match (self.matrices.get(&id), self.matrices.get(&snapshot)) {
                (Some(matrix), Some(kept)) => matrix.is_shared_with(kept),
                _ => false,
            },
            _ => false,
        }
    }

    /// A new collection holding what `id` holds, a slice's elements as an array of their own.
    fn copy_collection(&mut self, kind: RefKind, id: usize) -> Option<RuntimeValue> {
        let copy = self.next_reference + 1;
        let mut shares = true;
        match kind {
            RefKind::Array => {
                let array = match self.arrays.get(&id)? {
                    Array::Own(items) => Array::Own(items.clone()),
                    Array::Window(_) => {
                        shares = false;
                        Array::from(self.arrays.items(id)?.to_vec())
                    }
                };
                self.arrays.insert(copy, array);
            }
            RefKind::Map => {
                let map = self.maps.get(&id)?.clone();
                self.maps.insert(copy, map);
            }
            RefKind::Matrix => {
                let matrix = self.matrices.get(&id)?.clone();
                self.matrices.insert(copy, matrix);
            }
            _ => return None,
        }
        self.next_reference = copy;
        let copy = RuntimeValue::Ref(kind, copy);
        if shares {
            self.sweep.lend(self.elements(&copy));
        }
        Some(copy)
    }
}
