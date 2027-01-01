//! Bitpanda Fusion: one key, for its market data.

use super::single_key::{ApiKeyItem, ApiKeyStore};
use crate::service::keychain::backend::default_backend;
use crate::service::keychain::environment::process_env;
use std::sync::OnceLock;

pub const BITPANDA_API_KEY_ENV: &str = "DEGENVIEW_BITPANDA_API_KEY";

/// Bitpanda Fusion's key for market data, apart from the one a broker connection trades with.
pub const BITPANDA_KEY: ApiKeyItem =
    ApiKeyItem::new("es.nico.degenview.bitpanda-data", BITPANDA_API_KEY_ENV);

impl ApiKeyStore {
    /// Bitpanda's key, as the app saves it.
    pub fn bitpanda() -> &'static Self {
        static STORE: OnceLock<ApiKeyStore> = OnceLock::new();
        STORE.get_or_init(|| Self::with_backend(BITPANDA_KEY, default_backend()))
    }
}

/// The Bitpanda key to send: the saved one, else the environment.
pub fn bitpanda_api_key() -> Option<String> {
    ApiKeyStore::bitpanda().saved_or_env(&process_env)
}
