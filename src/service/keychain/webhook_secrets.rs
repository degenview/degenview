//! The webhook endpoints' secrets: one item per endpoint, in the group the login-item alert agent
//! reads too.
//!
//! Under `is_disabled` (tests, `DEGENVIEW_NO_KEYCHAIN=1`) values stay in memory.

use crate::model::webhook::EndpointId;
use crate::service::keychain::backend::{Scope, SecretStoreError, is_disabled};
use crate::service::keychain::platform;
use crate::service::webhook::delivery::{InMemoryWebhookSecretStore, WebhookSecretStore};

const SERVICE: &str = "es.nico.degenview.webhook";

const WEBHOOKS: Scope = Scope {
    service: SERVICE,
    shared_group: true,
};

/// The Keychain account name for an endpoint.
pub fn account(endpoint: EndpointId) -> String {
    format!("endpoint-{endpoint}")
}

pub struct KeychainWebhookSecretStore {
    /// Used instead of the Keychain when it is disabled.
    memory: InMemoryWebhookSecretStore,
}

impl KeychainWebhookSecretStore {
    pub fn new() -> Self {
        Self {
            memory: InMemoryWebhookSecretStore::default(),
        }
    }
}

impl Default for KeychainWebhookSecretStore {
    fn default() -> Self {
        Self::new()
    }
}

impl WebhookSecretStore for KeychainWebhookSecretStore {
    fn secret(&self, endpoint: EndpointId) -> Option<String> {
        if is_disabled() {
            return self.memory.secret(endpoint);
        }
        platform::read(WEBHOOKS, &account(endpoint))
    }

    fn has_secret(&self, endpoint: EndpointId) -> bool {
        if is_disabled() {
            return self.memory.has_secret(endpoint);
        }
        platform::exists(WEBHOOKS, &account(endpoint))
    }

    fn set_secret(&self, endpoint: EndpointId, secret: &str) -> Result<(), SecretStoreError> {
        if is_disabled() {
            return self.memory.set_secret(endpoint, secret);
        }
        platform::write(WEBHOOKS, &account(endpoint), secret)
    }

    fn remove(&self, endpoint: EndpointId) {
        if is_disabled() {
            return self.memory.remove(endpoint);
        }
        // Best effort: the webhook store has no way to report it; a leftover is ignored at use.
        let _ = platform::delete(WEBHOOKS, &account(endpoint));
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
        assert!(is_disabled());
        let store = KeychainWebhookSecretStore::new();
        assert_eq!(store.secret(1), None);
        assert!(!store.has_secret(1));
        store.set_secret(1, "token").unwrap();
        assert_eq!(store.secret(1).as_deref(), Some("token"));
        assert!(store.has_secret(1));
        store.remove(1);
        assert_eq!(store.secret(1), None);
    }
}
