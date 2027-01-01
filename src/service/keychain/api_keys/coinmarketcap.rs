//! CoinMarketCap: one key, which raises its rate limits.

use super::single_key::{ApiKeyItem, ApiKeyStore};
use crate::service::keychain::backend::default_backend;
use std::sync::OnceLock;

pub const CMC_API_KEY_ENV: &str = "DEGENVIEW_CMC_API_KEY";

/// CoinMarketCap's API key.
pub const CMC_KEY: ApiKeyItem = ApiKeyItem::new("es.nico.degenview.coinmarketcap", CMC_API_KEY_ENV);

impl ApiKeyStore {
    /// CoinMarketCap's key, as the app saves it.
    pub fn cmc() -> &'static Self {
        static STORE: OnceLock<ApiKeyStore> = OnceLock::new();
        STORE.get_or_init(|| Self::with_backend(CMC_KEY, default_backend()))
    }
}
