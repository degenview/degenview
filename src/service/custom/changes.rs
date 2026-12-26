//! Says which of the user's series changed, to whoever holds candles of them. Every write goes
//! through [`announcing`], so a reader of a file, a push or a clearing says the same thing.
//!
//! A change either adds to a series or rewrites what could already be read of it. Candles on
//! screen are read again for both; what was computed from the past (a script's earlier bars) only
//! has to be redone for the second.

use super::sweep::Sweeper;
use degenview_data_core::{
    Change, Coverage, Observation, ObservationStore, Range, Scanned, SeriesRef, StoreError,
    SymbolCode, WriteOutcome,
};
use degenview_market::ports::series::SeriesLibrary;
use degenview_market_core::DataSource;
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
static KNOWN: LazyLock<Mutex<HashMap<SymbolCode, Known>>> = LazyLock::new(Mutex::default);
/// How long an answer stands where values are held that become known later.
const LOOK_AGAIN_MS: i64 = 1_000;

#[derive(Clone, Copy)]
struct Known {
    at_ms: Option<i64>,
    /// When to read again, though nothing was written.
    until_ms: Option<i64>,
}
static WAKER: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// The version of the series `symbol` names, with or without a field.
pub fn version(symbol: &str) -> Version {
    let Ok(name) = SeriesRef::parse(symbol) else {
        return Version::default();
    };
    lock(&VERSIONS).get(&name.code).copied().unwrap_or_default()
}

/// The [`version`] of all the user's series the market `symbol` names reads, a formula's being
/// theirs together: it grows with a change to any of them. The default for a market that reads
/// none.
pub fn version_of(source: DataSource, symbol: &str) -> Version {
    // Another broker clock makes every bar read from MetaTrader wrong.
    if source == DataSource::MetaTrader {
        let epoch = degenview_market_core::market::metatrader::epoch();
        return Version {
            any: epoch,
            restated: epoch,
        };
    }
    source
        .own_series(symbol)
        .iter()
        .map(|series| version(series))
        .fold(Version::default(), |sum, version| Version {
            any: sum.any + version.any,
            restated: sum.restated + version.restated,
        })
}

/// When the newest value of the series `symbol` names became known, of those known by `now_ms`.
/// Kept until the series changes, or a value held for later may have come due.
pub fn known_ms(symbol: &str, now_ms: i64) -> Option<i64> {
    let code = SeriesRef::parse(symbol).ok()?.code;
    if let Some(held) = lock(&KNOWN).get(&code)
        && held.until_ms.is_none_or(|until| now_ms < until)
    {
        return held.at_ms;
    }
    let newest = Range {
        from_ms: None,
        until_ms: Some(now_ms.saturating_add(1)),
        newest: Some(1),
    };
    let store = super::library().observations().ok()?;
    let found = store.read(&code, newest).ok()?;
    let at_ms = found.last().map(|observation| observation.available_ms);
    let newest_held = Range {
        from_ms: None,
        until_ms: None,
        newest: Some(1),
    };
    let due_later = store
        .read(&code, newest_held)
        .ok()?
        .last()
        .is_some_and(|observation| observation.available_ms > now_ms);
    let until_ms = due_later.then(|| now_ms.saturating_add(LOOK_AGAIN_MS));
    lock(&KNOWN).insert(code, Known { at_ms, until_ms });
    at_ms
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

/// `store`, saying what is changed through it, and swept of what was cleared, now and before.
pub(super) fn announcing(store: Arc<dyn ObservationStore>) -> Arc<dyn ObservationStore> {
    let sweeper = Arc::<Sweeper>::default();
    sweeper.start(&store);
    Arc::new(Announcing { store, sweeper })
}

struct Announcing {
    store: Arc<dyn ObservationStore>,
    sweeper: Arc<Sweeper>,
}

impl ObservationStore for Announcing {
    fn write(&self, code: &SymbolCode, batch: &[Observation]) -> Result<WriteOutcome, StoreError> {
        // Read first: the newest that could be read before this write. A failure here only makes
        // the change a rewrite.
        let known_now = Range {
            from_ms: None,
            until_ms: Some(crate::clock::now_ms().saturating_add(1)),
            newest: Some(1),
        };
        let newest = self
            .store
            .read(code, known_now)
            .ok()
            .and_then(|found| found.last().map(|observation| observation.available_ms));
        let revision = self.store.revision(code).ok();
        let outcome = self.store.write(code, batch)?;
        if outcome.inserted + outcome.replaced > 0 {
            let from_ms = revision
                .and_then(|revision| self.store.changed_since(code, revision).ok().flatten())
                .map_or(i64::MIN, |change| change.from_ms);
            // Adding after the newest, or changing the newest itself (a candle still forming, a
            // second trade of the same moment), leaves the past as it was read.
            let appended = newest.is_some_and(|newest| from_ms >= newest);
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
        let outcome = self.store.replace(code, from_ms, until_ms, batch)?;
        note(code, true);
        Ok(outcome)
    }

    fn read(&self, code: &SymbolCode, range: Range) -> Result<Vec<Observation>, StoreError> {
        self.store.read(code, range)
    }

    fn scan(
        &self,
        code: &SymbolCode,
        from_ms: Option<i64>,
        until_ms: Option<i64>,
        see: &mut dyn FnMut(Scanned),
    ) -> Result<(), StoreError> {
        self.store.scan(code, from_ms, until_ms, see)
    }

    fn delete(&self, code: &SymbolCode, from_ms: i64, until_ms: i64) -> Result<usize, StoreError> {
        let removed = self.store.delete(code, from_ms, until_ms)?;
        if removed > 0 {
            note(code, true);
        }
        Ok(removed)
    }

    fn trim(&self, code: &SymbolCode, before_ms: i64) -> Result<usize, StoreError> {
        let removed = self.store.trim(code, before_ms)?;
        if removed > 0 {
            note(code, false);
        }
        Ok(removed)
    }

    fn clear(&self, code: &SymbolCode) -> Result<(), StoreError> {
        self.store.clear(code)?;
        note(code, true);
        self.sweeper.start(&self.store);
        Ok(())
    }

    fn sweep(&self) -> Result<bool, StoreError> {
        self.store.sweep()
    }

    fn checkpoint(&self, code: &SymbolCode) -> Result<Option<i64>, StoreError> {
        self.store.checkpoint(code)
    }

    // Says nothing of the data, so it is not announced.
    fn set_checkpoint(&self, code: &SymbolCode, event_ms: i64) -> Result<(), StoreError> {
        self.store.set_checkpoint(code, event_ms)
    }

    fn coverage(&self, code: &SymbolCode) -> Result<Option<Coverage>, StoreError> {
        self.store.coverage(code)
    }

    fn revision(&self, code: &SymbolCode) -> Result<u64, StoreError> {
        self.store.revision(code)
    }

    fn changed_since(
        &self,
        code: &SymbolCode,
        revision: u64,
    ) -> Result<Option<Change>, StoreError> {
        self.store.changed_since(code, revision)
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
        // The newest changing in place, as a forming candle does, leaves the past as it was.
        store.write(&code, &[tick(20, 3.0)]).unwrap();
        after(1, 0);
        // So does another trade of the same moment.
        let second = Observation {
            key: "2".to_owned(),
            ..tick(20, 4.0)
        };
        store.write(&code, &[second]).unwrap();
        after(1, 0);
        store.write(&code, &[tick(10, 5.0)]).unwrap();
        after(1, 1);
        store.write(&code, &[tick(5, 1.0)]).unwrap();
        after(1, 1);
        // Growing too old to be kept takes nothing back; being removed does.
        store.trim(&code, 6).unwrap();
        after(1, 0);
        store.delete(&code, 6, 11).unwrap();
        after(1, 1);
        store.clear(&code).unwrap();
        after(1, 1);
    }

    #[test]
    fn a_figure_filled_in_late_rewrites_what_was_read() {
        let store = announcing(Arc::new(MemoryStore::new()));
        let code = SymbolCode::parse("CHANGES_LATE").unwrap();
        let published = |period, known| Observation {
            available_ms: known,
            ..Observation::at(period, Values::Tick { price: 1.0 })
        };
        store
            .write(&code, &[published(10, 40), published(30, 60)])
            .unwrap();
        let before = version("CHANGES_LATE").restated;
        // Known after the last period began, but before the last figure was known.
        store.write(&code, &[published(20, 50)]).unwrap();
        assert_eq!(version("CHANGES_LATE").restated, before + 1);
    }

    #[test]
    fn a_value_held_for_later_is_seen_when_it_comes_due() {
        use degenview_market::ports::series::SeriesLibrary;
        let code = SymbolCode::parse("CHANGES_DUE").unwrap();
        let store = crate::service::custom::library().observations().unwrap();
        let later = Observation {
            available_ms: 5_000,
            ..Observation::at(1_000, Values::Tick { price: 1.0 })
        };
        store.write(&code, &[later]).unwrap();
        assert_eq!(known_ms("CHANGES_DUE", 2_000), None);
        // Nothing was written meanwhile.
        assert_eq!(known_ms("CHANGES_DUE", 6_000), Some(5_000));
    }
}
