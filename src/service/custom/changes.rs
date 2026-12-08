//! Says which of the user's series changed, to whoever holds candles of them. Every write goes
//! through [`announcing`], so a reader of a file, a push or a clearing says the same thing.
//!
//! A change either adds to a series or rewrites what could already be read of it. Candles on
//! screen are read again for both; what was computed from the past (a script's earlier bars) only
//! has to be redone for the second.

use degenview_data_core::{
    Change, Coverage, Observation, ObservationStore, Range, Scanned, SeriesRef, StoreError,
    SymbolCode, WriteOutcome,
};
use degenview_market::ports::series::SeriesLibrary;
use degenview_market_core::lock::lock;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

/// How often a series has changed since the app started.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Version {
    /// Grows with every change.
    pub any: u64,
    /// Grows when what had been read of the past no longer holds.
    pub restated: u64,
}

static VERSIONS: LazyLock<Mutex<HashMap<SymbolCode, Version>>> = LazyLock::new(Mutex::default);
/// When the newest value of a series became known, as last read.
static KNOWN: LazyLock<Mutex<HashMap<SymbolCode, Option<i64>>>> = LazyLock::new(Mutex::default);
static WAKER: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// The version of the series `symbol` names, with or without a field.
pub fn version(symbol: &str) -> Version {
    let Ok(name) = SeriesRef::parse(symbol) else {
        return Version::default();
    };
    lock(&VERSIONS).get(&name.code).copied().unwrap_or_default()
}

/// When the newest value of the series `symbol` names became known, of those known by `now_ms`.
/// Read once and kept until the series changes.
pub fn known_ms(symbol: &str, now_ms: i64) -> Option<i64> {
    let code = SeriesRef::parse(symbol).ok()?.code;
    if let Some(held) = lock(&KNOWN).get(&code) {
        return *held;
    }
    let newest = Range {
        from_ms: None,
        until_ms: Some(now_ms.saturating_add(1)),
        newest: Some(1),
    };
    let store = super::library().observations().ok()?;
    let found = store.read(&code, newest).ok()?;
    let known = found.last().map(|observation| observation.available_ms);
    lock(&KNOWN).insert(code, known);
    known
}

/// What to call when a series changes, so that an idle window draws again.
pub fn set_waker(waker: impl Fn() + Send + Sync + 'static) {
    let _ = WAKER.set(Box::new(waker));
}

pub(super) fn note(code: &SymbolCode, restated: bool) {
    {
        let mut versions = lock(&VERSIONS);
        let version = versions.entry(code.clone()).or_default();
        version.any += 1;
        version.restated += u64::from(restated);
    }
    lock(&KNOWN).remove(code);
    if let Some(wake) = WAKER.get() {
        wake();
    }
}

#[cfg(test)]
pub(crate) fn note_for_test(code: &SymbolCode, restated: bool) {
    note(code, restated);
}

/// `store`, saying what is changed through it.
pub(super) fn announcing(store: Arc<dyn ObservationStore>) -> Arc<dyn ObservationStore> {
    Arc::new(Announcing(store))
}

struct Announcing(Arc<dyn ObservationStore>);

impl ObservationStore for Announcing {
    fn write(&self, code: &SymbolCode, batch: &[Observation]) -> Result<WriteOutcome, StoreError> {
        // Read first: what the write adds to. A failure here only makes the change a rewrite.
        let before = self.0.coverage(code).ok().flatten();
        let revision = self.0.revision(code).ok();
        let outcome = self.0.write(code, batch)?;
        if outcome.inserted + outcome.replaced > 0 {
            let from_ms = revision
                .and_then(|revision| self.0.changed_since(code, revision).ok().flatten())
                .map_or(i64::MIN, |change| change.from_ms);
            let appended =
                outcome.replaced == 0 && before.is_some_and(|held| from_ms > held.last_event_ms);
            note(code, !appended);
        }
        Ok(outcome)
    }

    fn replace(
        &self,
        code: &SymbolCode,
        from_ms: i64,
        until_ms: i64,
        batch: &[Observation],
    ) -> Result<WriteOutcome, StoreError> {
        let outcome = self.0.replace(code, from_ms, until_ms, batch)?;
        note(code, true);
        Ok(outcome)
    }

    fn read(&self, code: &SymbolCode, range: Range) -> Result<Vec<Observation>, StoreError> {
        self.0.read(code, range)
    }

    fn scan(
        &self,
        code: &SymbolCode,
        from_ms: Option<i64>,
        until_ms: Option<i64>,
        see: &mut dyn FnMut(Scanned),
    ) -> Result<(), StoreError> {
        self.0.scan(code, from_ms, until_ms, see)
    }

    fn delete(&self, code: &SymbolCode, from_ms: i64, until_ms: i64) -> Result<usize, StoreError> {
        let removed = self.0.delete(code, from_ms, until_ms)?;
        if removed > 0 {
            note(code, true);
        }
        Ok(removed)
    }

    fn clear(&self, code: &SymbolCode) -> Result<(), StoreError> {
        self.0.clear(code)?;
        note(code, true);
        Ok(())
    }

    fn checkpoint(&self, code: &SymbolCode) -> Result<Option<i64>, StoreError> {
        self.0.checkpoint(code)
    }

    // Says nothing of the data, so it is not announced.
    fn set_checkpoint(&self, code: &SymbolCode, event_ms: i64) -> Result<(), StoreError> {
        self.0.set_checkpoint(code, event_ms)
    }

    fn coverage(&self, code: &SymbolCode) -> Result<Option<Coverage>, StoreError> {
        self.0.coverage(code)
    }

    fn revision(&self, code: &SymbolCode) -> Result<u64, StoreError> {
        self.0.revision(code)
    }

    fn changed_since(
        &self,
        code: &SymbolCode,
        revision: u64,
    ) -> Result<Option<Change>, StoreError> {
        self.0.changed_since(code, revision)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_data_core::{MemoryStore, Values};

    #[test]
    fn appending_is_told_from_rewriting_the_past() {
        let store = announcing(Arc::new(MemoryStore::new()));
        let code = SymbolCode::parse("CHANGES_KINDS").unwrap();
        let tick = |at, price| Observation::at(at, Values::Tick { price });
        let mut expected = Version::default();
        let mut after = |any, restated| {
            expected.any += any;
            expected.restated += restated;
            assert_eq!(version("CHANGES_KINDS"), expected);
        };

        store.write(&code, &[tick(10, 1.0)]).unwrap();
        after(1, 1);
        store.write(&code, &[tick(20, 2.0)]).unwrap();
        after(1, 0);
        // Sent again unchanged: nothing happened.
        store.write(&code, &[tick(10, 1.0), tick(20, 2.0)]).unwrap();
        after(0, 0);
        store.write(&code, &[tick(20, 3.0)]).unwrap();
        after(1, 1);
        store.write(&code, &[tick(5, 1.0)]).unwrap();
        after(1, 1);
        store.delete(&code, 0, 6).unwrap();
        after(1, 1);
        store.clear(&code).unwrap();
        after(1, 1);
    }
}
