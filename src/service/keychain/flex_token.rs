//! The IBKR Flex Web Service token, in the operating system's secret store: the Keychain, the
//! Secret Service or Credential Manager, through the same backend as the API keys.
//!
//! The token reads the user's whole IBKR account history, so it is kept in the **app-only** group
//! (`shared_group: false`), never the one the background alert agent can read; it never goes to
//! SQLite, a file, iCloud Sync or a log, and nothing here prints it. It is read when a statement is
//! asked for, not at startup, so a user who never connects IBKR is never prompted.
//!
//! A Flex token belongs to one query and is not the login: the query id is stored beside it as a
//! plain setting, and both are needed before a statement can be asked for.

use crate::service::keychain::api_keys::{KeyBackend, default_backend};
use crate::service::keychain::webhook_secrets::Scope;
use crate::service::webhook::delivery::SecretStoreError;
use degenview_market_core::lock::lock;
use std::sync::{Mutex, OnceLock};

const SERVICE: &str = "es.nico.degenview.ibkr";
const ACCOUNT: &str = "flex-token-v1";
const SCOPE: Scope = Scope {
    service: SERVICE,
    shared_group: false,
};

#[derive(Default)]
struct Cache {
    /// Whether the item has been read (or written) this session; `None` is a confirmed absence.
    loaded: bool,
    token: Option<String>,
    /// Whether the item is there, when only its attributes were asked for.
    exists: Option<bool>,
}

pub struct FlexTokenStore {
    backend: Box<dyn KeyBackend>,
    cache: Mutex<Cache>,
}

impl FlexTokenStore {
    pub fn with_backend(backend: Box<dyn KeyBackend>) -> Self {
        Self {
            backend,
            cache: Mutex::new(Cache::default()),
        }
    }

    pub fn shared() -> &'static Self {
        static STORE: OnceLock<FlexTokenStore> = OnceLock::new();
        STORE.get_or_init(|| Self::with_backend(default_backend()))
    }

    /// The saved token. The first read may prompt for Keychain access.
    pub fn token(&self) -> Option<String> {
        let mut cache = lock(&self.cache);
        if !cache.loaded {
            cache.loaded = true;
            cache.token = self
                .backend
                .read(SCOPE, ACCOUNT)
                .map(|token| token.trim().to_owned())
                .filter(|token| !token.is_empty());
        }
        cache.token.clone()
    }

    /// Whether a token is saved, without reading it (so without a prompt).
    pub fn is_configured(&self) -> bool {
        let mut cache = lock(&self.cache);
        if cache.loaded {
            return cache.token.is_some();
        }
        if let Some(exists) = cache.exists {
            return exists;
        }
        let found = self.backend.exists(SCOPE, ACCOUNT);
        cache.exists = Some(found);
        found
    }

    /// Saves the trimmed token; an empty one removes it.
    pub fn save(&self, token: &str) -> Result<(), SecretStoreError> {
        let value = token.trim();
        self.replace((!value.is_empty()).then_some(value))
    }

    pub fn remove(&self) -> Result<(), SecretStoreError> {
        self.replace(None)
    }

    /// Makes `token` the saved one (none removes it).
    fn replace(&self, token: Option<&str>) -> Result<(), SecretStoreError> {
        let mut cache = lock(&self.cache);
        match token {
            Some(token) => self.backend.write(SCOPE, ACCOUNT, token)?,
            None => self.backend.delete(SCOPE, ACCOUNT)?,
        }
        *cache = Cache {
            loaded: true,
            token: token.map(str::to_owned),
            exists: None,
        };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::keychain::api_keys::MemoryBackend;

    fn store() -> FlexTokenStore {
        FlexTokenStore::with_backend(Box::new(MemoryBackend::default()))
    }

    #[test]
    fn a_saved_token_is_read_back_trimmed_and_a_blank_one_removes_it() {
        let store = store();
        assert!(!store.is_configured());
        store.save("  TOKEN123  ").unwrap();
        assert_eq!(store.token().as_deref(), Some("TOKEN123"));
        assert!(store.is_configured());
        store.save("   ").unwrap();
        assert_eq!(store.token(), None);
        assert!(!store.is_configured());
    }

    #[test]
    fn a_saved_token_outlives_the_read_that_checked_for_it() {
        let store = store();
        assert!(!store.is_configured());
        store.save("TOKEN123").unwrap();
        assert!(store.is_configured());
        assert_eq!(store.token().as_deref(), Some("TOKEN123"));
    }
}
