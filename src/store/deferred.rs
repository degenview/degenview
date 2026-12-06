//! Settings saved without making the window wait for the database.
//!
//! Another connection (the alert service, a second process) can hold the write lock, and a write
//! waits up to the busy timeout for it. A deferred setting takes effect in memory at once and is
//! written on a thread with a connection of its own, so neither the lock nor the shared store's
//! mutex is held by anything the window waits for.

use super::Store;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The values chosen and not yet in the database, as their stored JSON.
#[derive(Clone, Default)]
pub(super) struct Deferred {
    pending: Arc<Mutex<HashMap<&'static str, String>>>,
    /// One writer at a time.
    writing: Arc<Mutex<()>>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Store {
    /// The chosen value of `key` while it is still on its way to the database.
    pub(super) fn pending_setting<T: serde::de::DeserializeOwned>(&self, key: &str) -> Option<T> {
        let pending = locked(&self.deferred.pending);
        serde_json::from_str(pending.get(key)?).ok()
    }

    /// Sets `key` to `value`: [`Self::pending_setting`] answers with it from now on, and the
    /// database follows. A write that fails is reported on stderr and the choice holds until the
    /// app quits.
    pub(super) fn set_setting_deferred<T: serde::Serialize>(
        &self,
        key: &'static str,
        value: &T,
    ) -> rusqlite::Result<()> {
        // A database in memory has no other connection to wait for, or to be opened by.
        let Some(path) = self.path() else {
            return self.set_setting(key, value);
        };
        let payload = serde_json::to_string(value)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        locked(&self.deferred.pending).insert(key, payload);
        let deferred = self.deferred.clone();
        std::thread::Builder::new()
            .name("save-setting".into())
            .spawn(move || deferred.write(&path, key))
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        Ok(())
    }

    fn path(&self) -> Option<PathBuf> {
        self.connection
            .path()
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
    }
}

impl Deferred {
    /// Writes what `key` is chosen to be *now*, so quick changes cannot land out of order.
    fn write(&self, path: &std::path::Path, key: &'static str) {
        let _turn = locked(&self.writing);
        let Some(payload) = locked(&self.pending).get(key).cloned() else {
            return;
        };
        match Store::open(path).and_then(|store| store.write_setting(key, Some(&payload))) {
            Ok(()) => {
                let mut pending = locked(&self.pending);
                if pending.get(key) == Some(&payload) {
                    pending.remove(key);
                }
            }
            Err(error) => eprintln!("DegenView: could not save the setting {key}: {error}"),
        }
    }
}
