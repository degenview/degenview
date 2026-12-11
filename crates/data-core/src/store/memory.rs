//! Observations held in memory: for a host with nowhere to keep them, and for tests.

use super::{Change, Coverage, ObservationStore, Range, StoreError, WriteOutcome};
use crate::code::SymbolCode;
use crate::observation::{Observation, Scanned};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// `(available_ms, event_ms, key)`: an observation's identity, in reading order.
type Identity = (i64, i64, String);

#[derive(Default)]
struct Series {
    observations: BTreeMap<Identity, Observation>,
    /// The earliest time each revision touched, ascending by revision.
    changes: Vec<Change>,
    checkpoint: Option<i64>,
}

impl Series {
    fn revision(&self) -> u64 {
        self.changes.last().map_or(0, |change| change.revision)
    }

    fn changed(&mut self, from_ms: i64) {
        let revision = self.revision() + 1;
        self.changes.push(Change { revision, from_ms });
    }

    /// Stores `batch`, and says what that did and the earliest availability it touched.
    fn put(&mut self, batch: &[Observation]) -> (WriteOutcome, Option<i64>) {
        let mut outcome = WriteOutcome::default();
        let mut earliest: Option<i64> = None;
        for observation in batch {
            let identity = (
                observation.available_ms,
                observation.event_ms,
                observation.key.clone(),
            );
            match self.observations.get(&identity) {
                Some(held) if held.values == observation.values => {
                    outcome.unchanged += 1;
                    continue;
                }
                Some(_) => outcome.replaced += 1,
                None => outcome.inserted += 1,
            }
            earliest = Some(earliest.map_or(observation.available_ms, |ms| {
                ms.min(observation.available_ms)
            }));
            self.observations.insert(identity, observation.clone());
        }
        (outcome, earliest)
    }

    /// Removes what describes `[from_ms, until_ms)`, and says how many and the earliest
    /// availability among them.
    fn remove(&mut self, from_ms: i64, until_ms: i64) -> (usize, Option<i64>) {
        let doomed: Vec<Identity> = self
            .observations
            .keys()
            .filter(|(_, event, _)| (from_ms..until_ms).contains(event))
            .cloned()
            .collect();
        for identity in &doomed {
            self.observations.remove(identity);
        }
        let earliest = doomed.iter().map(|(available, _, _)| *available).min();
        (doomed.len(), earliest)
    }
}

#[derive(Default)]
pub struct MemoryStore {
    series: Mutex<HashMap<SymbolCode, Series>>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn series(&self) -> MutexGuard<'_, HashMap<SymbolCode, Series>> {
        self.series.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl ObservationStore for MemoryStore {
    fn write(&self, code: &SymbolCode, batch: &[Observation]) -> Result<WriteOutcome, StoreError> {
        let mut all = self.series();
        let series = all.entry(code.clone()).or_default();
        let (mut outcome, earliest) = series.put(batch);
        if let Some(from_ms) = earliest {
            series.changed(from_ms);
        }
        outcome.revision = series.revision();
        Ok(outcome)
    }

    fn replace(
        &self,
        code: &SymbolCode,
        from_ms: i64,
        until_ms: i64,
        batch: &[Observation],
    ) -> Result<WriteOutcome, StoreError> {
        let mut all = self.series();
        let series = all.entry(code.clone()).or_default();
        let (_, removed) = series.remove(from_ms, until_ms);
        let (mut outcome, written) = series.put(batch);
        if let Some(from_ms) = [removed, written].into_iter().flatten().min() {
            series.changed(from_ms);
        }
        outcome.revision = series.revision();
        Ok(outcome)
    }

    fn read(&self, code: &SymbolCode, range: Range) -> Result<Vec<Observation>, StoreError> {
        let all = self.series();
        let Some(series) = all.get(code) else {
            return Ok(Vec::new());
        };
        let mut found: Vec<Observation> = series
            .observations
            .values()
            .filter(|o| range.from_ms.is_none_or(|from| o.available_ms >= from))
            .filter(|o| range.until_ms.is_none_or(|until| o.available_ms < until))
            .cloned()
            .collect();
        if let Some(newest) = range.newest {
            found.drain(..found.len().saturating_sub(newest));
        }
        Ok(found)
    }

    fn scan(
        &self,
        code: &SymbolCode,
        from_ms: Option<i64>,
        until_ms: Option<i64>,
        see: &mut dyn FnMut(Scanned),
    ) -> Result<(), StoreError> {
        let all = self.series();
        let Some(series) = all.get(code) else {
            return Ok(());
        };
        let first = (from_ms.unwrap_or(i64::MIN), i64::MIN, String::new());
        series
            .observations
            .range(first..)
            .map(|(_, observation)| observation)
            .take_while(|o| until_ms.is_none_or(|until| o.available_ms < until))
            .for_each(|o| {
                see(Scanned {
                    event_ms: o.event_ms,
                    available_ms: o.available_ms,
                    ingested_ms: o.ingested_ms,
                    values: o.values.clone(),
                });
            });
        Ok(())
    }

    fn delete(&self, code: &SymbolCode, from_ms: i64, until_ms: i64) -> Result<usize, StoreError> {
        let mut all = self.series();
        let Some(series) = all.get_mut(code) else {
            return Ok(0);
        };
        let (removed, earliest) = series.remove(from_ms, until_ms);
        if let Some(earliest) = earliest {
            series.changed(earliest);
        }
        Ok(removed)
    }

    fn clear(&self, code: &SymbolCode) -> Result<(), StoreError> {
        let mut all = self.series();
        if let Some(series) = all.get_mut(code) {
            series.checkpoint = None;
            if !series.observations.is_empty() {
                series.observations.clear();
                series.changed(i64::MIN);
            }
        }
        Ok(())
    }

    fn checkpoint(&self, code: &SymbolCode) -> Result<Option<i64>, StoreError> {
        Ok(self.series().get(code).and_then(|series| series.checkpoint))
    }

    fn set_checkpoint(&self, code: &SymbolCode, event_ms: i64) -> Result<(), StoreError> {
        self.series().entry(code.clone()).or_default().checkpoint = Some(event_ms);
        Ok(())
    }

    fn coverage(&self, code: &SymbolCode) -> Result<Option<Coverage>, StoreError> {
        let all = self.series();
        Ok(all.get(code).and_then(|series| {
            let held = series.observations.values();
            Some(Coverage {
                first_event_ms: held.clone().map(|o| o.event_ms).min()?,
                last_event_ms: held.clone().map(|o| o.event_ms).max()?,
                count: series.observations.len() as u64,
                last_ingested_ms: held.map(|o| o.ingested_ms).max()?,
            })
        }))
    }

    fn revision(&self, code: &SymbolCode) -> Result<u64, StoreError> {
        Ok(self.series().get(code).map_or(0, Series::revision))
    }

    fn changed_since(
        &self,
        code: &SymbolCode,
        revision: u64,
    ) -> Result<Option<Change>, StoreError> {
        let all = self.series();
        let Some(series) = all.get(code) else {
            return Ok(None);
        };
        Ok(series
            .changes
            .iter()
            .filter(|change| change.revision > revision)
            .map(|change| change.from_ms)
            .min()
            .map(|from_ms| Change {
                revision: series.revision(),
                from_ms,
            }))
    }
}
