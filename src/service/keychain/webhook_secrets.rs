//! The secrets of webhook endpoints, one item per endpoint, behind the delivery's
//! `WebhookSecretStore`.
//!
//! The items are in the group the app shares with its alert helper, which delivers while the app is
//! closed. Each call asks the storage, and nothing is remembered: the app may have saved or removed
//! a secret since the helper last looked. Under `backend::is_disabled` they live in memory.

use crate::model::webhook::EndpointId;
use crate::service::keychain::backend::{KeyBackend, Scope, SecretStoreError, default_backend};
use crate::service::webhook::delivery::WebhookSecretStore;
use std::sync::Arc;

const WEBHOOKS: Scope = Scope {
    service: "es.nico.degenview.webhook",
    shared_group: true,
};

/// The account name for an endpoint.
fn account(endpoint: EndpointId) -> String {
    format!("endpoint-{endpoint}")
}

pub struct KeychainWebhookSecretStore {
    backend: Arc<dyn KeyBackend>,
}

impl KeychainWebhookSecretStore {
    fn over(backend: Arc<dyn KeyBackend>) -> Self {
        Self { backend }
    }
}

impl Default for KeychainWebhookSecretStore {
    fn default() -> Self {
        Self::over(Arc::from(default_backend()))
    }
}

impl WebhookSecretStore for KeychainWebhookSecretStore {
    fn secret(&self, endpoint: EndpointId) -> Option<String> {
        self.backend.read(WEBHOOKS, &account(endpoint))
    }

    fn has_secret(&self, endpoint: EndpointId) -> bool {
        self.backend.exists(WEBHOOKS, &account(endpoint))
    }

    fn set_secret(&self, endpoint: EndpointId, secret: &str) -> Result<(), SecretStoreError> {
        self.backend.write(WEBHOOKS, &account(endpoint), secret)
    }

    fn remove(&self, endpoint: EndpointId) {
        // Best effort: the webhook store has no way to report it; a leftover is ignored at use.
        let _ = self.backend.delete(WEBHOOKS, &account(endpoint));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_account_names_the_endpoint() {
        assert_eq!(account(42), "endpoint-42");
    }

    #[test]
    fn the_items_are_in_the_group_the_alert_helper_reads() {
        assert_eq!(
            WEBHOOKS,
            Scope {
                service: "es.nico.degenview.webhook",
                shared_group: true
            }
        );
    }

    #[test]
    fn under_test_the_keychain_is_off_and_values_stay_in_memory() {
        assert!(crate::service::keychain::backend::is_disabled());
        let store = KeychainWebhookSecretStore::default();
        assert_eq!(store.secret(1), None);
        assert!(!store.has_secret(1));
        store.set_secret(1, "token").unwrap();
        assert_eq!(store.secret(1).as_deref(), Some("token"));
        assert!(store.has_secret(1));
        store.remove(1);
        assert_eq!(store.secret(1), None);
    }

    /// The app and the alert helper each hold a store, and the one writes what the other reads.
    #[test]
    fn nothing_is_remembered_so_another_process_is_heard() {
        use crate::service::keychain::backend::MemoryBackend;
        let items: Arc<dyn KeyBackend> = Arc::new(MemoryBackend::default());
        let (app, helper) = (
            KeychainWebhookSecretStore::over(Arc::clone(&items)),
            KeychainWebhookSecretStore::over(Arc::clone(&items)),
        );
        assert!(!helper.has_secret(42) && helper.secret(42).is_none());
        app.set_secret(42, " as typed ").unwrap();
        assert!(helper.has_secret(42));
        assert_eq!(helper.secret(42).as_deref(), Some(" as typed "));
        assert_eq!(
            items.read(WEBHOOKS, "endpoint-42").as_deref(),
            Some(" as typed ")
        );
        app.remove(42);
        assert!(!helper.has_secret(42) && helper.secret(42).is_none());
    }
}
