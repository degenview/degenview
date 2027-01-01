//! The secrets of the user's data sources: an API key, a token or a password, one item per source
//! in the system's secure storage and never in the database. An item is kept with the server it
//! was typed for and is given out for no other, so a source pointed somewhere else has to be given
//! its secret again.
//!
//! The items are in the group the app shares with its alert helper, which reads the sources that
//! feed alerts while the app is closed. Each call asks the storage, and nothing is remembered: the
//! app may have saved or removed a secret since the helper last looked. Under
//! `DEGENVIEW_NO_KEYCHAIN` they live in memory.

use crate::service::keychain::backend::{KeyBackend, Scope, SecretStoreError, default_backend};
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

const SCOPE: Scope = Scope {
    service: "es.nico.degenview.data",
    shared_group: true,
};

#[derive(Deserialize, Serialize)]
struct Item {
    origin: String,
    secret: String,
}

pub struct DataSecrets {
    backend: Box<dyn KeyBackend>,
}

impl DataSecrets {
    pub fn with_backend(backend: Box<dyn KeyBackend>) -> Self {
        Self { backend }
    }

    pub fn shared() -> &'static Self {
        static STORE: OnceLock<DataSecrets> = OnceLock::new();
        STORE.get_or_init(|| Self::with_backend(default_backend()))
    }

    fn item(&self, source: &str) -> Option<Item> {
        serde_json::from_str(&self.backend.read(SCOPE, source)?).ok()
    }

    /// The secret of `source`, to be sent to `origin`; none if it was typed for another server.
    pub fn read(&self, source: &str, origin: &str) -> Option<String> {
        let item = self.item(source)?;
        (item.origin == origin).then_some(item.secret)
    }

    pub fn save(&self, source: &str, origin: &str, secret: &str) -> Result<(), SecretStoreError> {
        let item = Item {
            origin: origin.to_owned(),
            secret: secret.to_owned(),
        };
        // Two strings cannot fail to serialize.
        let text = serde_json::to_string(&item).unwrap_or_default();
        self.backend.write(SCOPE, source, &text)
    }

    pub fn remove(&self, source: &str) -> Result<(), SecretStoreError> {
        self.backend.delete(SCOPE, source)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::keychain::backend::MemoryBackend;

    #[test]
    fn a_secret_is_given_out_only_for_the_server_it_was_typed_for() {
        let secrets = DataSecrets::with_backend(Box::new(MemoryBackend::default()));
        secrets
            .save("rest-1", "https://api.test", "s3cret")
            .unwrap();
        assert_eq!(
            secrets.read("rest-1", "https://api.test").as_deref(),
            Some("s3cret")
        );
        for other in [
            "http://api.test",
            "https://evil.test",
            "https://api.test:8443",
        ] {
            assert_eq!(secrets.read("rest-1", other), None, "{other}");
        }
        assert_eq!(secrets.read("rest-2", "https://api.test"), None);
        secrets.remove("rest-1").unwrap();
        assert_eq!(secrets.read("rest-1", "https://api.test"), None);
    }
}
