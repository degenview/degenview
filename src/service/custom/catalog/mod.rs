//! Adding, changing and removing a data source together with the series it feeds. A change is kept
//! first and then taken into use ([`Changed::activate`]).

use crate::service::keychain::data_secrets::DataSecrets;
use crate::service::webhook::delivery::SecretStoreError;
use crate::store::Store;
use degenview_data::source::{Connector, SourceDefinition};
use degenview_data_core::{DefinitionError, StoreError, SymbolCode, SymbolDefinition};
use degenview_market::ports::series::SeriesLibrary;
use std::collections::BTreeSet;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CatalogError {
    #[error("another source already has the series {0}")]
    CodeTaken(SymbolCode),
    #[error("the source feeds no series")]
    NoSeries,
    #[error(transparent)]
    Definition(#[from] DefinitionError),
    #[error(transparent)]
    Settings(#[from] rusqlite::Error),
    #[error(transparent)]
    Observations(#[from] StoreError),
    /// The source stays, so that its secret is not left behind with nothing naming it.
    #[error("could not remove the stored secret: {0}")]
    Secret(#[from] SecretStoreError),
}

/// A change that is kept but not yet in use.
#[derive(Debug)]
#[must_use = "call `activate`, or the app goes on with what there was"]
pub struct Changed {
    pub sources: Vec<SourceDefinition>,
    pub series: Vec<SymbolDefinition>,
    /// Series no longer there, whose observations are to go.
    pub dropped: Vec<SymbolCode>,
    /// The source that was saved, to be read afresh.
    saved: Option<String>,
}

impl Changed {
    /// Makes the app's charts and its reading of sources follow the change.
    pub fn activate(self) -> Result<(), CatalogError> {
        // Those are the process's. Under test one process runs every test, each with a store of
        // its own, so taking one's catalogue into use would take away the series another test is
        // reading, and start reading its sources. A test adds what it reads with `add_for_test`.
        if cfg!(test) {
            return Ok(());
        }
        let _no_writes = super::push_writes()
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // First, so that nothing is still writing a series about to be cleared.
        #[cfg(not(test))]
        {
            match &self.saved {
                Some(saved) => super::supervisor().apply_saved(saved, &self.sources, &self.series),
                None => super::supervisor().apply(&self.sources, &self.series),
            }
            super::set_definitions(self.series);
        }
        // The supervisor and the list of series are one for the process, while every test has a
        // store of its own: replacing them would take away the other tests' series. A test adds
        // its series and takes away those it dropped, and nothing is connected.
        #[cfg(test)]
        {
            let _ = (&self.saved, &self.sources);
            super::change_for_test(self.series, &self.dropped);
        }
        if !self.dropped.is_empty() {
            let observations = super::library().observations()?;
            for code in &self.dropped {
                observations.clear(code)?;
            }
        }
        Ok(())
    }
}

/// Keeps `source`, new or changed, as the one that feeds `series`. A series it fed before and no
/// longer does is removed with its observations.
pub fn save(
    store: &Store,
    source: SourceDefinition,
    mut series: Vec<SymbolDefinition>,
) -> Result<Changed, CatalogError> {
    // A push source starts with none: what sends to it registers them.
    if series.is_empty() && !matches!(source.connector, Connector::Push { .. }) {
        return Err(CatalogError::NoSeries);
    }
    let mut all_series = store.data_series();
    let mut codes = BTreeSet::new();
    for definition in &mut series {
        definition.source.clone_from(&source.id);
        if let Some(problem) = definition.problems().into_iter().next() {
            return Err(problem.into());
        }
        let elsewhere = all_series
            .iter()
            .any(|held| held.code == definition.code && held.source != source.id);
        if elsewhere || !codes.insert(definition.code.clone()) {
            return Err(CatalogError::CodeTaken(definition.code.clone()));
        }
    }
    let dropped: Vec<SymbolCode> = all_series
        .iter()
        .filter(|held| held.source == source.id)
        .filter(|held| series.iter().all(|kept| kept.code != held.code))
        .map(|held| held.code.clone())
        .collect();
    all_series.retain(|held| held.source != source.id);
    all_series.append(&mut series);
    let saved = Some(source.id.clone());
    let mut sources = store.data_sources();
    match sources.iter_mut().find(|held| held.id == source.id) {
        Some(held) => *held = source,
        None => sources.push(source),
    }
    let mut changed = keep(store, sources, all_series, dropped)?;
    changed.saved = saved;
    Ok(changed)
}

/// Removes the source, its secret, its series and everything they hold.
pub fn remove(store: &Store, id: &str) -> Result<Changed, CatalogError> {
    let mut sources = store.data_sources();
    let secret = sources
        .iter()
        .any(|source| source.id == id && source.connector.needs_secret());
    if secret {
        DataSecrets::shared().remove(id)?;
    }
    sources.retain(|source| source.id != id);
    let (dropped, kept): (Vec<_>, Vec<_>) = store
        .data_series()
        .into_iter()
        .partition(|series| series.source == id);
    let dropped: Vec<SymbolCode> = dropped.into_iter().map(|series| series.code).collect();
    keep(store, sources, kept, dropped)
}

fn keep(
    store: &Store,
    sources: Vec<SourceDefinition>,
    series: Vec<SymbolDefinition>,
    dropped: Vec<SymbolCode>,
) -> Result<Changed, CatalogError> {
    store.save_data_catalog(&sources, &series)?;
    Ok(Changed {
        sources,
        series,
        dropped,
        saved: None,
    })
}

#[cfg(test)]
mod tests;
