//! The store of a provider's one API key, saved as it is. A provider's file says which item it is
//! and which environment variable stands in for it ([`ApiKeyItem`]).

use super::KeyHolder;
use crate::service::keychain::backend::{KeyBackend, Scope, SecretStoreError};
use crate::service::keychain::cached_item::{CachedItem, Place};
use crate::service::keychain::environment::{Env, non_blank};
use crate::service::keychain::key_standing::KeyStamp;
use std::sync::Arc;

/// The account every single-key item is saved under.
pub(super) const API_KEY_ACCOUNT: &str = "api-key-v1";

/// The Keychain item a provider's one key is saved in, and the environment variable that is used
/// when nothing is saved.
#[derive(Clone, Copy, Debug)]
pub struct ApiKeyItem {
    pub(super) scope: Scope,
    env: &'static str,
}

impl ApiKeyItem {
    pub(super) const fn new(service: &'static str, env: &'static str) -> Self {
        Self {
            scope: Scope {
                service,
                shared_group: false,
            },
            env,
        }
    }
}

/// A provider's one API key (CoinMarketCap, Tiingo, Bitpanda, Twelve Data).
pub struct ApiKeyStore {
    item: CachedItem<String>,
    env: &'static str,
}

impl ApiKeyStore {
    pub fn with_backend(item: ApiKeyItem, backend: Box<dyn KeyBackend>) -> Self {
        let place = Place::new(item.scope, API_KEY_ACCOUNT);
        Self {
            item: CachedItem::new(Arc::from(backend), place, super::REFUSALS),
            env: item.env,
        }
    }

    /// Whether the key is saved, if known, and how many times it changed in this run. Takes no
    /// lock and calls no backend, so a frame may ask; [`Self::is_configured`] is what finds out.
    pub fn stamp(&self) -> KeyStamp {
        self.item.stamp()
    }

    /// The saved key. The first read may prompt for Keychain access.
    pub fn api_key(&self) -> Option<String> {
        self.item.secret()
    }

    /// Whether a key is saved, without reading it (so without a prompt).
    pub fn is_configured(&self) -> bool {
        self.item.is_saved()
    }

    /// Saves the trimmed key; an empty one removes it. Saving what is saved already is not a
    /// change to the key.
    pub fn save(&self, key: &str) -> Result<(), SecretStoreError> {
        self.item.save(key.trim().to_owned())
    }

    pub fn remove(&self) -> Result<(), SecretStoreError> {
        self.item.remove()
    }

    /// The key to send: the saved one, else the environment's.
    pub fn saved_or_env(&self, env: &Env<'_>) -> Option<String> {
        if self.is_configured()
            && let Some(key) = non_blank(self.api_key())
        {
            return Some(key);
        }
        non_blank(env(self.env))
    }
}

impl KeyHolder for ApiKeyStore {
    fn stamp(&self) -> KeyStamp {
        ApiKeyStore::stamp(self)
    }

    fn sample(&self) -> KeyStamp {
        self.is_configured();
        ApiKeyStore::stamp(self)
    }

    fn is_in(&self, env: &Env<'_>) -> bool {
        non_blank(env(self.env)).is_some()
    }
}
