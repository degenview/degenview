//! The API key for each AI provider, kept in the Keychain beside the data providers' keys. A key
//! is read only when a request needs it, so a user who never opens the assistant is never
//! prompted. Under `DEGENVIEW_NO_KEYCHAIN` the keys live in memory for the session. On a platform
//! with no Keychain a save reports the failure, but the key is still kept for the session so the
//! assistant works until the app quits.

use crate::service::keychain::backend::{KeyBackend, Scope, SecretStoreError, default_backend};
use crate::service::keychain::cached_item::{CachedItems, Refusals, Refused};
use crate::service::keychain::environment::{Env, non_blank, process_env};
use crate::service::llm::ProviderKind;
use std::sync::{Arc, OnceLock};

const SERVICE: &str = "es.nico.degenview.ai";
const SCOPE: Scope = Scope {
    service: SERVICE,
    shared_group: false,
};

fn account(kind: ProviderKind) -> String {
    format!("{}-key-v1", kind.key())
}

/// A key that could not be saved still works until the app quits, and the error says so; one that
/// could not be removed is not used again in this run.
const REFUSALS: Refusals = Refusals {
    save: Refused::CountsForSession,
    removal: Refused::CountsForSession,
};

pub struct AiKeyStore {
    /// One item per provider.
    keys: CachedItems<String>,
}

impl AiKeyStore {
    pub fn with_backend(backend: Box<dyn KeyBackend>) -> Self {
        Self {
            keys: CachedItems::new(Arc::from(backend), SCOPE, REFUSALS),
        }
    }

    pub fn shared() -> &'static Self {
        static STORE: OnceLock<AiKeyStore> = OnceLock::new();
        STORE.get_or_init(|| Self::with_backend(default_backend()))
    }

    /// The saved key. The first read may prompt for Keychain access.
    pub fn key(&self, kind: ProviderKind) -> Option<String> {
        self.keys.item(account(kind)).secret()
    }

    /// Whether a key is saved, without reading it (so without a prompt).
    pub fn is_configured(&self, kind: ProviderKind) -> bool {
        self.keys.item(account(kind)).is_saved()
    }

    /// Saves the trimmed key; an empty one removes it. If the Keychain refuses (or there is none),
    /// the key is still kept for this session and the error says it was not saved for good.
    pub fn save(&self, kind: ProviderKind, key: &str) -> Result<(), SecretStoreError> {
        let value = key.trim();
        if value.is_empty() {
            self.remove(kind);
            return Ok(());
        }
        self.keys.item(account(kind)).save(value.to_owned())
    }

    pub fn remove(&self, kind: ProviderKind) {
        // Best effort: nothing on the AI keys page can show a failed removal yet. (Broker keys do.)
        let _ = self.keys.item(account(kind)).remove();
    }
}

/// The key to send for `kind`: the saved one, else the environment's.
pub fn key_with(store: &AiKeyStore, kind: ProviderKind, env: &Env<'_>) -> Option<String> {
    if store.is_configured(kind)
        && let Some(key) = non_blank(store.key(kind))
    {
        return Some(key);
    }
    non_blank(env(kind.env_var()))
}

pub fn key(kind: ProviderKind) -> Option<String> {
    key_with(AiKeyStore::shared(), kind, &process_env)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::keychain::backend::MemoryBackend;

    fn store() -> AiKeyStore {
        AiKeyStore::with_backend(Box::new(MemoryBackend::default()))
    }

    /// A backend with no Keychain behind it, as on Linux or Windows.
    struct Refusing;

    impl KeyBackend for Refusing {
        fn read(&self, _: Scope, _: &str) -> Option<String> {
            None
        }
        fn exists(&self, _: Scope, _: &str) -> bool {
            false
        }
        fn write(&self, _: Scope, _: &str, _: &str) -> Result<(), SecretStoreError> {
            Err(SecretStoreError("no Keychain on this platform".to_owned()))
        }
        fn delete(&self, _: Scope, _: &str) -> Result<(), SecretStoreError> {
            Ok(())
        }
    }

    #[test]
    fn each_provider_has_its_own_trimmed_key() {
        let store = store();
        store.save(ProviderKind::OpenAi, "  sk-a ").unwrap();
        store.save(ProviderKind::Anthropic, "sk-b").unwrap();
        assert_eq!(store.key(ProviderKind::OpenAi).as_deref(), Some("sk-a"));
        assert_eq!(store.key(ProviderKind::Anthropic).as_deref(), Some("sk-b"));
        assert!(store.is_configured(ProviderKind::OpenAi));
        assert!(!store.is_configured(ProviderKind::Compatible));
    }

    #[test]
    fn saving_nothing_removes_the_key() {
        let store = store();
        store.save(ProviderKind::OpenAi, "k").unwrap();
        store.save(ProviderKind::OpenAi, "  ").unwrap();
        assert!(!store.is_configured(ProviderKind::OpenAi));
        assert_eq!(store.key(ProviderKind::OpenAi), None);
    }

    #[test]
    fn a_key_the_keychain_refused_is_still_kept_for_the_session() {
        let store = AiKeyStore::with_backend(Box::new(Refusing));
        assert!(store.save(ProviderKind::Anthropic, "k").is_err());
        assert!(store.is_configured(ProviderKind::Anthropic));
        assert_eq!(store.key(ProviderKind::Anthropic).as_deref(), Some("k"));
    }

    #[test]
    fn the_environment_stands_in_only_when_nothing_is_saved() {
        let store = store();
        let kind = ProviderKind::OpenAi;
        let env = |name: &str| (name == kind.env_var()).then(|| " from-env ".to_owned());
        assert_eq!(key_with(&store, kind, &env).as_deref(), Some("from-env"));
        store.save(kind, "saved").unwrap();
        assert_eq!(key_with(&store, kind, &env).as_deref(), Some("saved"));
        store.remove(kind);
        assert_eq!(key_with(&store, kind, &env).as_deref(), Some("from-env"));
        assert_eq!(key_with(&store, kind, &|_| None), None);
        // The environment variable of one provider does not leak into another.
        assert_eq!(key_with(&store, ProviderKind::Anthropic, &env), None);
    }

    /// The AI page asks `is_configured` on every frame, for the provider shown and others: a key
    /// that waits on the Keychain must not stop it.
    #[test]
    fn asking_whether_a_key_is_saved_does_not_wait_for_another_keys_save() {
        use crate::service::keychain::gated_backend::gated;
        use std::sync::mpsc;
        let (backend, gate) = gated(false, true);
        let store = AiKeyStore::with_backend(Box::new(backend));
        for asked in [ProviderKind::OpenAi, ProviderKind::Anthropic] {
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    let _ = store.save(ProviderKind::Anthropic, "sk-held");
                });
                gate.wait_until_held();
                let (sender, answer) = mpsc::channel();
                let store = &store;
                scope.spawn(move || {
                    let _ = sender.send(store.is_configured(asked));
                });
                let answered = answer
                    .recv_timeout(crate::service::work_queue::JOB_DEADLINE)
                    .is_ok();
                gate.release();
                assert!(answered, "is_configured({asked:?}) waited for a save");
            });
        }
    }
}
