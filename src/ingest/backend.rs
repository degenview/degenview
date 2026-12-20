//! What the server asks of the app: who may send, what series there are, where observations go
//! and how a series is added or removed. Done on the server's own threads, so that a program can
//! send while no window is drawing.

use super::token;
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

impl Access {
    /// What the token this request came with may do among `sources`, as they are now. A request
    /// waits for its body and its turn, and meanwhile its source can be switched off, given
    /// another token or allowed less: asked again where the change is made.
    pub fn still(&self, sources: impl IntoIterator<Item = Access>) -> Result<Access, ApiError> {
        let now = sources
            .into_iter()
            .find(|now| now.id == self.id && token::matches(&self.token_sha256, &now.token_sha256))
            .ok_or_else(|| ApiError::new(401, "unauthorized", "this token no longer works"))?;
        if !now.enabled {
            return Err(disabled());
        }
        Ok(now)
    }
}

pub(super) fn disabled() -> ApiError {
    ApiError::new(
        403,
        "source_disabled",
        "this source is switched off in DegenView",
    )
}

pub trait Backend: Send + Sync {
    fn sources(&self) -> Vec<Access>;
    /// Every series there is.
    fn series(&self) -> Arc<[SymbolDefinition]>;
    fn observations(&self) -> Result<Arc<dyn ObservationStore>, StoreError>;
    /// Runs `work` while no series is being removed.
    fn undisturbed(&self, work: &mut dyn FnMut());
    /// Keeps `definition` as one of the series of `access`'s source, new or changed, if it still
    /// may register.
    fn register(&self, access: &Access, definition: SymbolDefinition) -> Result<(), ApiError>;
    /// Removes the series and its data, if `access` still may remove.
    fn unregister(&self, access: &Access, code: &SymbolCode) -> Result<(), ApiError>;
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

/// Whether what the settings database now holds still lets `access` do what `may` asks of it.
pub(super) fn still_allowed(
    store: &Store,
    access: &Access,
    may: fn(Permissions) -> bool,
) -> Result<(), ApiError> {
    let held = store
        .data_sources()
        .iter()
        .find(|source| source.id == access.id)
        .and_then(Access::of);
    if may(access.still(held)?.permissions) {
        return Ok(());
    }
    Err(ApiError::new(
        403,
        "forbidden",
        "this source is no longer allowed to do that",
    ))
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
        access: &Access,
        may: fn(Permissions) -> bool,
        change: impl FnOnce(&mut Vec<SymbolDefinition>),
    ) -> Result<(), ApiError> {
        // Held until the change is in use, so that changes are taken up in the order kept, and
        // so that what allows this one cannot be taken away in between.
        let store = lock(&self.store);
        still_allowed(&store, access, may)?;
        keep(&store, &access.id, change)?
            .activate()
            .map_err(refused)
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

    fn register(&self, access: &Access, definition: SymbolDefinition) -> Result<(), ApiError> {
        self.change(access, |may| may.register, registered(definition))
    }

    fn unregister(&self, access: &Access, code: &SymbolCode) -> Result<(), ApiError> {
        self.change(
            access,
            |may| may.delete,
            |series| series.retain(|held| held.code != *code),
        )
    }
}
