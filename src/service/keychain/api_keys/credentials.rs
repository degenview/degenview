//! The store of a login of several fields, saved together as one item: what a provider's file makes
//! its own store of by saying what the fields are ([`CredentialPair`]) and where they are kept.

use super::KeyHolder;
use crate::service::keychain::backend::{KeyBackend, Scope, SecretStoreError};
use crate::service::keychain::cached_item::{CachedItem, Place, Secret};
use crate::service::keychain::environment::Env;
use crate::service::keychain::key_standing::KeyStamp;
use serde::Serialize;
use std::sync::Arc;

/// Fields saved together as one Keychain item.
pub trait CredentialPair: Clone + Default + PartialEq {
    /// The item as stored, JSON in the Keychain: its shape belongs to the keychain, not to the
    /// type the rest of the app holds.
    type Record: Serialize + serde::de::DeserializeOwned;

    fn record(&self) -> Self::Record;
    fn from_record(record: Self::Record) -> Self;
    fn fields(&self) -> (&str, &str);
    fn trimmed(&self) -> Self;

    fn is_configured(&self) -> bool {
        let (first, second) = self.fields();
        !first.trim().is_empty() && !second.trim().is_empty()
    }

    /// The login the environment holds, all of it or nothing. None for one without variables.
    fn from_env(_env: &Env<'_>) -> Option<Self> {
        None
    }
}

impl<C: CredentialPair> Secret for C {
    fn is_present(&self) -> bool {
        self.is_configured()
    }

    fn to_item(&self) -> Result<String, SecretStoreError> {
        serde_json::to_string(&self.record()).map_err(|error| SecretStoreError(error.to_string()))
    }

    fn from_item(text: &str) -> Option<Self> {
        serde_json::from_str::<C::Record>(text)
            .ok()
            .map(C::from_record)
    }
}

pub struct CredentialsStore<C> {
    item: CachedItem<C>,
}

impl<C: CredentialPair> CredentialsStore<C> {
    /// `legacy` is where older versions kept the same account, if it was elsewhere.
    pub(super) fn new(
        backend: Box<dyn KeyBackend>,
        scope: Scope,
        account: &'static str,
        legacy: Option<Scope>,
    ) -> Self {
        let place = Place::new(scope, account).formerly(legacy);
        Self {
            item: CachedItem::new(Arc::from(backend), place, super::REFUSALS),
        }
    }

    /// Whether credentials are saved, if known, and how many times they changed in this run.
    /// Takes no lock and calls no backend, so a frame may ask; [`Self::is_configured`] is what
    /// finds out.
    pub fn stamp(&self) -> KeyStamp {
        self.item.stamp()
    }

    /// Reads the saved credentials once. The first read may prompt for Keychain access.
    pub fn credentials(&self) -> C {
        self.item.read()
    }

    /// Checks the item's attributes without prompting for Keychain access.
    pub fn is_configured(&self) -> bool {
        self.item.is_saved()
    }

    /// Saves trimmed credentials. Incomplete credentials remove the saved item. Saving what is
    /// saved already is not a change to the key.
    pub fn save(&self, credentials: &C) -> Result<(), SecretStoreError> {
        self.item.save(credentials.trimmed())
    }

    /// The login to send: what the user saved in Settings, else the environment's. Reads the saved
    /// secret only when one exists, so a user who never configured it is not prompted.
    pub(super) fn saved_or_env(&self, env: &Env<'_>) -> Option<C> {
        self.is_configured()
            .then(|| self.item.secret())
            .flatten()
            .or_else(|| C::from_env(env))
    }
}

impl<C: CredentialPair> KeyHolder for CredentialsStore<C> {
    fn stamp(&self) -> KeyStamp {
        CredentialsStore::stamp(self)
    }

    fn sample(&self) -> KeyStamp {
        self.is_configured();
        CredentialsStore::stamp(self)
    }

    fn is_in(&self, env: &Env<'_>) -> bool {
        C::from_env(env).is_some()
    }
}
