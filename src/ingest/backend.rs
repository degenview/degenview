//! What the server asks of the app: who may send, what series there are, where observations go
//! and how a series is added or removed. Done on the server's own threads, so that a program can
//! send while no window is drawing.

use crate::service::custom::{catalog, library, push_writes, supervisor};
use crate::store::{SharedStore, Store};
use degenview_data::push::{ApiError, Permissions};
use degenview_data::source::{Connector, SourceDefinition};
use degenview_data_core::{ObservationStore, StoreError, SymbolCode, SymbolDefinition};
use degenview_market::ports::series::SeriesLibrary;
use degenview_market_core::lock::lock;
use std::sync::Arc;

/// A push source as the server sees it.
#[derive(Clone, Debug)]
pub struct Access {
    pub id: String,
    pub token_sha256: String,
    pub enabled: bool,
    pub permissions: Permissions,
}

impl Access {
    pub fn of(source: &SourceDefinition) -> Option<Self> {
        match &source.connector {
            Connector::Push {
                token_sha256,
                register,
                delete,
            } => Some(Self {
                id: source.id.clone(),
                token_sha256: token_sha256.clone(),
                enabled: source.enabled,
                permissions: Permissions {
                    register: *register,
                    delete: *delete,
                },
            }),
            _ => None,
        }
    }
}

pub trait Backend: Send + Sync {
    fn sources(&self) -> Vec<Access>;
    /// Every series there is.
    fn series(&self) -> Arc<[SymbolDefinition]>;
    fn observations(&self) -> Result<Arc<dyn ObservationStore>, StoreError>;
    /// Runs `work` while no series is being removed.
    fn undisturbed(&self, work: &mut dyn FnMut());
    /// Keeps `definition` as one of the source's series, new or changed.
    fn register(&self, source: &str, definition: SymbolDefinition) -> Result<(), ApiError>;
    /// Removes the series and its data.
    fn unregister(&self, source: &str, code: &SymbolCode) -> Result<(), ApiError>;
}

/// The running app's.
pub struct AppBackend {
    pub store: SharedStore,
}

/// Keeps the series `change` makes of what the source has, still to be taken into use.
pub(super) fn keep(
    store: &Store,
    id: &str,
    change: impl FnOnce(&mut Vec<SymbolDefinition>),
) -> Result<catalog::Changed, ApiError> {
    let source = store
        .data_sources()
        .into_iter()
        .find(|source| source.id == id)
        .ok_or_else(|| ApiError::new(401, "unauthorized", "this source was removed"))?;
    let mut series: Vec<SymbolDefinition> = store
        .data_series()
        .into_iter()
        .filter(|series| series.source == id)
        .collect();
    change(&mut series);
    catalog::save(store, source, series).map_err(refused)
}

pub(super) fn refused(error: catalog::CatalogError) -> ApiError {
    let (status, code) = match error {
        catalog::CatalogError::CodeTaken(_) => (409, "symbol_taken"),
        catalog::CatalogError::Definition(_) => (400, "invalid_symbol"),
        _ => (503, "store_unavailable"),
    };
    ApiError::new(status, code, error.to_string())
}

pub(super) fn registered(definition: SymbolDefinition) -> impl FnOnce(&mut Vec<SymbolDefinition>) {
    |series| match series.iter_mut().find(|held| held.code == definition.code) {
        Some(held) => *held = definition,
        None => series.push(definition),
    }
}

impl AppBackend {
    fn change(
        &self,
        id: &str,
        change: impl FnOnce(&mut Vec<SymbolDefinition>),
    ) -> Result<(), ApiError> {
        // Held until the change is in use, so that changes are taken up in the order kept.
        let store = lock(&self.store);
        keep(&store, id, change)?.activate().map_err(refused)
    }
}

impl Backend for AppBackend {
    fn sources(&self) -> Vec<Access> {
        supervisor()
            .sources()
            .iter()
            .filter_map(Access::of)
            .collect()
    }

    fn series(&self) -> Arc<[SymbolDefinition]> {
        library().definitions()
    }

    fn observations(&self) -> Result<Arc<dyn ObservationStore>, StoreError> {
        library().observations()
    }

    fn undisturbed(&self, work: &mut dyn FnMut()) {
        let _writing = push_writes()
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        work();
    }

    fn register(&self, source: &str, definition: SymbolDefinition) -> Result<(), ApiError> {
        self.change(source, registered(definition))
    }

    fn unregister(&self, source: &str, code: &SymbolCode) -> Result<(), ApiError> {
        self.change(source, |series| series.retain(|held| held.code != *code))
    }
}
