//! The secure storage as every store of this directory reaches it: a [`KeyBackend`], which is the
//! system's own ([`KeychainBackend`], over `platform`) in the app and memory in a test. A store is
//! handed its backend, and never names the platform.
//!
//! Under [`is_disabled`] (tests, `DEGENVIEW_NO_KEYCHAIN=1`) values stay in memory: a
//! rebuilt, re-signed binary would otherwise block on a Keychain access prompt.

use crate::service::keychain::platform;
use std::collections::HashMap;
use std::sync::Mutex;

/// Which items a call addresses: a service name, and whether the item lives in the
/// shared access group (when this process is entitled to it) or in the process's own default.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Scope {
    pub service: &'static str,
    pub shared_group: bool,
}

/// Why a secret could not be saved. Carries the platform's code, never the secret.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("Couldn't save the secret: {0}")]
pub struct SecretStoreError(pub String);

/// Whether the Keychain is off-limits to this process.
pub fn is_disabled() -> bool {
    cfg!(test) || std::env::var_os("DEGENVIEW_NO_KEYCHAIN").is_some()
}

/// Where the items actually live. The Keychain in the app; memory in tests.
pub trait KeyBackend: Send + Sync {
    fn read(&self, scope: Scope, account: &str) -> Option<String>;
    fn exists(&self, scope: Scope, account: &str) -> bool;
    fn write(&self, scope: Scope, account: &str, value: &str) -> Result<(), SecretStoreError>;
    /// Removes the item. An item that is not there counts as removed; any other failure is an error:
    /// a secret that could not be removed is still stored.
    fn delete(&self, scope: Scope, account: &str) -> Result<(), SecretStoreError>;
}

pub struct KeychainBackend;

impl KeyBackend for KeychainBackend {
    fn read(&self, scope: Scope, account: &str) -> Option<String> {
        platform::read(scope, account)
    }
    fn exists(&self, scope: Scope, account: &str) -> bool {
        platform::exists(scope, account)
    }
    fn write(&self, scope: Scope, account: &str, value: &str) -> Result<(), SecretStoreError> {
        platform::write(scope, account, value)
    }
    fn delete(&self, scope: Scope, account: &str) -> Result<(), SecretStoreError> {
        platform::delete(scope, account)
    }
}

#[derive(Default)]
pub struct MemoryBackend {
    items: Mutex<HashMap<(String, bool, String), String>>,
}

impl MemoryBackend {
    fn key(scope: Scope, account: &str) -> (String, bool, String) {
        (
            scope.service.to_owned(),
            scope.shared_group,
            account.to_owned(),
        )
    }
}

impl KeyBackend for MemoryBackend {
    fn read(&self, scope: Scope, account: &str) -> Option<String> {
        self.items
            .lock()
            .ok()?
            .get(&Self::key(scope, account))
            .cloned()
    }
    fn exists(&self, scope: Scope, account: &str) -> bool {
        self.read(scope, account).is_some()
    }
    fn write(&self, scope: Scope, account: &str, value: &str) -> Result<(), SecretStoreError> {
        if let Ok(mut items) = self.items.lock() {
            items.insert(Self::key(scope, account), value.to_owned());
        }
        Ok(())
    }
    fn delete(&self, scope: Scope, account: &str) -> Result<(), SecretStoreError> {
        if let Ok(mut items) = self.items.lock() {
            items.remove(&Self::key(scope, account));
        }
        Ok(())
    }
}

pub(crate) fn default_backend() -> Box<dyn KeyBackend> {
    if is_disabled() {
        Box::new(MemoryBackend::default())
    } else {
        Box::new(KeychainBackend)
    }
}
