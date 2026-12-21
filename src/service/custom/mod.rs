//! The user's own series in the running app: their descriptions, which the settings database keeps
//! and `load` reads, and their observations in `custom-data.sqlite` beside it, opened on first use.
//! The `custom` venue reads both through [`degenview_market::ports::series`]. [`catalog`] changes
//! what there is, [`supervisor`] reads the sources' data in, [`import`] one file at a time,
//! [`web`], [`stream`] and [`database`] what a server answers or sends or a database holds, [`metatrader`] a MetaTrader 5 terminal, [`changes`] says what is new, and [`away`] reads for alerts while the app is closed.
//! docs/custom-data.md.

pub mod away;
pub mod catalog;
pub mod changes;
pub mod database;
pub mod import;
pub mod metatrader;
pub mod stream;
mod supervisor;
pub mod web;

use degenview_data_core::{ObservationStore, StoreError, SymbolDefinition};
use degenview_market::ports::series::SeriesLibrary;
use degenview_market_core::lock::lock;
use degenview_market_core::market::custom;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, RwLock};
#[cfg(test)]
pub(crate) use supervisor::Supervisor;
pub use supervisor::{Gaps, HistoryFailure, Refusal, Standing, supervisor};

pub struct Library {
    definitions: Mutex<Arc<[SymbolDefinition]>>,
    observations: Mutex<Option<Arc<dyn ObservationStore>>>,
}

/// The app's one library.
pub fn library() -> Arc<Library> {
    static LIBRARY: LazyLock<Arc<Library>> = LazyLock::new(|| {
        Arc::new(Library {
            definitions: Mutex::new(Arc::new([])),
            observations: Mutex::default(),
        })
    });
    LIBRARY.clone()
}

/// Read-locked by whoever writes observations on a request from outside while it does, so that a
/// series is not removed from under it: [`catalog::Changed::activate`] waits for them.
pub fn push_writes() -> &'static RwLock<()> {
    static WRITES: RwLock<()> = RwLock::new(());
    &WRITES
}

/// Takes `definitions` as the series there are, here and in what the app asks about a market
/// ([`custom::publish`]). Called with what the settings database holds when the app and its alert
/// service start, and again after each change to it.
pub fn set_definitions(definitions: Vec<SymbolDefinition>) {
    custom::publish(
        definitions
            .iter()
            .map(|definition| (definition.code.to_string(), definition.market())),
    );
    let library = library();
    let previous = std::mem::replace(&mut *lock(&library.definitions), definitions.into());
    // A series described another way reads another way.
    let current = lock(&library.definitions).clone();
    let mut before: HashMap<_, _> = previous.iter().map(|held| (&held.code, held)).collect();
    for definition in current.iter() {
        if before.remove(&definition.code) != Some(definition) {
            changes::note(&definition.code, true);
        }
    }
    for gone in before.into_keys() {
        changes::note(gone, true);
    }
}

/// What a change to one store comes to in the list every test of the process shares: its series
/// are added or replaced, and those it dropped are taken away.
#[cfg(test)]
pub fn change_for_test(series: Vec<SymbolDefinition>, dropped: &[degenview_data_core::SymbolCode]) {
    series.into_iter().for_each(add_for_test);
    let library = library();
    let mut definitions = lock(&library.definitions);
    let mut all = definitions.to_vec();
    all.retain(|held| !dropped.contains(&held.code));
    *definitions = all.into();
}

/// One more series, for a test: the list is shared by every test of the process, so a test adds
/// codes of its own and replaces nothing.
#[cfg(test)]
pub fn add_for_test(definition: SymbolDefinition) {
    custom::set(definition.code.as_str(), definition.market());
    let library = library();
    let mut definitions = lock(&library.definitions);
    let mut all = definitions.to_vec();
    all.retain(|held| held.code != definition.code);
    all.push(definition);
    *definitions = all.into();
}

impl SeriesLibrary for Library {
    fn definitions(&self) -> Arc<[SymbolDefinition]> {
        lock(&self.definitions).clone()
    }

    fn observations(&self) -> Result<Arc<dyn ObservationStore>, StoreError> {
        let mut observations = lock(&self.observations);
        if let Some(open) = &*observations {
            return Ok(open.clone());
        }
        // A file that cannot be opened is tried again on the next use.
        let opened = changes::announcing(open()?);
        *observations = Some(opened.clone());
        Ok(opened)
    }
}

#[cfg(not(test))]
fn open() -> Result<Arc<dyn ObservationStore>, StoreError> {
    let dir = crate::paths::data_dir()
        .ok_or_else(|| StoreError("cannot locate the application data directory".to_owned()))?;
    std::fs::create_dir_all(&dir).map_err(|error| StoreError(error.to_string()))?;
    let store = degenview_data_sqlite::SqliteStore::open(&dir.join("custom-data.sqlite"))?;
    Ok(Arc::new(store))
}

/// Tests keep observations in memory, so they never touch a person's data.
#[cfg(test)]
fn open() -> Result<Arc<dyn ObservationStore>, StoreError> {
    Ok(Arc::new(degenview_data_core::MemoryStore::new()))
}

#[cfg(test)]
pub(crate) mod tests;
