//! The storage a host keeps observations in. An observation is identified by the time it
//! describes, the time it became known and its key: sending those again corrects it, and a new
//! publication time adds a version beside the old one.

mod memory;

pub use memory::MemoryStore;

use crate::code::SymbolCode;
use crate::observation::{Observation, Scanned};
use thiserror::Error;

/// The store could not be read or written: its file, its disk or its schema.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
#[error("{0}")]
pub struct StoreError(pub String);

/// Which observations to read, by the time they became known.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Range {
    /// From this time on; from the start when absent.
    pub from_ms: Option<i64>,
    /// Before this time; to the end when absent.
    pub until_ms: Option<i64>,
    /// Only the newest this many.
    pub newest: Option<usize>,
}

/// What a write did.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct WriteOutcome {
    pub inserted: usize,
    /// Observations whose values were corrected.
    pub replaced: usize,
    /// Observations sent again unchanged, which are left as they were.
    pub unchanged: usize,
    /// The series' revision after the write.
    pub revision: u64,
}

/// What changed in a series after a revision its reader holds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Change {
    pub revision: u64,
    /// The earliest time touched, by when it became known: what was read from before it still
    /// holds. `i64::MIN` where the store no longer knows.
    pub from_ms: i64,
}

/// What a series holds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Coverage {
    /// The earliest and latest times observations describe.
    pub first_event_ms: i64,
    pub last_event_ms: i64,
    pub count: u64,
    pub last_ingested_ms: i64,
}

pub trait ObservationStore: Send + Sync {
    /// Stores `batch` as one change: all of it or none.
    fn write(&self, code: &SymbolCode, batch: &[Observation]) -> Result<WriteOutcome, StoreError>;

    /// The observations in `range`, ascending by when they became known, then by the time they
    /// describe and key.
    fn read(&self, code: &SymbolCode, range: Range) -> Result<Vec<Observation>, StoreError>;

    /// Shows what became known in `[from_ms, until_ms)`, one observation at a time in the order
    /// [`Self::read`] gives them: a series of any length is folded in little memory. `see` must
    /// not call the store.
    fn scan(
        &self,
        code: &SymbolCode,
        from_ms: Option<i64>,
        until_ms: Option<i64>,
        see: &mut dyn FnMut(Scanned),
    ) -> Result<(), StoreError>;

    /// Removes what describes `[from_ms, until_ms)` and stores `batch` in its place, as one
    /// change: a failure leaves the series as it was.
    fn replace(
        &self,
        code: &SymbolCode,
        from_ms: i64,
        until_ms: i64,
        batch: &[Observation],
    ) -> Result<WriteOutcome, StoreError>;

    /// Removes every version of the observations that describe `[from_ms, until_ms)`, and says
    /// how many.
    fn delete(&self, code: &SymbolCode, from_ms: i64, until_ms: i64) -> Result<usize, StoreError>;

    /// Removes what has grown older than the series keeps: everything that describes a time
    /// before `before_ms`. Unlike [`Self::delete`] it takes nothing back that was said.
    fn trim(&self, code: &SymbolCode, before_ms: i64) -> Result<usize, StoreError> {
        self.delete(code, i64::MIN, before_ms)
    }

    /// Removes everything held of the series, its checkpoint included. It takes no longer for a
    /// long series than for a short one, since a window may be waiting: a store that needs time
    /// for that leaves the work to [`Self::sweep`].
    fn clear(&self, code: &SymbolCode) -> Result<(), StoreError>;

    /// Does a little of the work that [`Self::clear`] left behind, and says whether to call
    /// again. Nothing a reader sees depends on it.
    fn sweep(&self) -> Result<bool, StoreError> {
        Ok(false)
    }

    /// How far whoever fetches the series has brought it without a gap, in the time observations
    /// describe: where the next fetch starts. Newer observations may be held than this.
    fn checkpoint(&self, code: &SymbolCode) -> Result<Option<i64>, StoreError>;

    fn set_checkpoint(&self, code: &SymbolCode, event_ms: i64) -> Result<(), StoreError>;

    fn coverage(&self, code: &SymbolCode) -> Result<Option<Coverage>, StoreError>;

    /// A number that grows with every change to the series; 0 for one never written.
    fn revision(&self, code: &SymbolCode) -> Result<u64, StoreError>;

    /// What changed after `revision`; `None` when nothing did.
    fn changed_since(&self, code: &SymbolCode, revision: u64)
    -> Result<Option<Change>, StoreError>;
}
