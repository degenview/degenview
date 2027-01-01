//! Twelve Data: one key.

use super::from_environment;
use super::single_key::{ApiKeyItem, ApiKeyStore};
use crate::service::keychain::backend::default_backend;
use crate::service::keychain::environment::process_env;
use degenview_market_core::DataSource;
use std::sync::OnceLock;

pub const TWELVEDATA_API_KEY_ENV: &str = "DEGENVIEW_TWELVEDATA_API_KEY";

/// Twelve Data's API key.
pub const TWELVEDATA_KEY: ApiKeyItem =
    ApiKeyItem::new("es.nico.degenview.twelvedata", TWELVEDATA_API_KEY_ENV);

impl ApiKeyStore {
    /// Twelve Data's key, as the app saves it.
    pub fn twelvedata() -> &'static Self {
        static STORE: OnceLock<ApiKeyStore> = OnceLock::new();
        STORE.get_or_init(|| Self::with_backend(TWELVEDATA_KEY, default_backend()))
    }
}

/// The Twelve Data key to send: the saved one, else the environment.
pub fn twelvedata_api_key() -> Option<String> {
    ApiKeyStore::twelvedata().saved_or_env(&process_env)
}

/// Whether a Twelve Data key is saved or in the environment, without reading the saved one.
pub fn twelvedata_configured() -> bool {
    ApiKeyStore::twelvedata().is_configured() || from_environment(DataSource::TwelveData)
}
