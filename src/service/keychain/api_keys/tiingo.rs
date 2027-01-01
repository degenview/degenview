//! Tiingo: one token.

use super::from_environment;
use super::single_key::{ApiKeyItem, ApiKeyStore};
use crate::service::keychain::backend::default_backend;
use crate::service::keychain::environment::process_env;
use degenview_market_core::DataSource;
use std::sync::OnceLock;

pub const TIINGO_API_KEY_ENV: &str = "DEGENVIEW_TIINGO_API_KEY";

/// Tiingo's API token.
pub const TIINGO_KEY: ApiKeyItem = ApiKeyItem::new("es.nico.degenview.tiingo", TIINGO_API_KEY_ENV);

impl ApiKeyStore {
    /// Tiingo's token, as the app saves it.
    pub fn tiingo() -> &'static Self {
        static STORE: OnceLock<ApiKeyStore> = OnceLock::new();
        STORE.get_or_init(|| Self::with_backend(TIINGO_KEY, default_backend()))
    }
}

/// The Tiingo token to send: the saved one, else the environment.
pub fn tiingo_api_key() -> Option<String> {
    ApiKeyStore::tiingo().saved_or_env(&process_env)
}

/// Whether a Tiingo token is saved or in the environment, without reading the saved one.
pub fn tiingo_configured() -> bool {
    ApiKeyStore::tiingo().is_configured() || from_environment(DataSource::Tiingo)
}
