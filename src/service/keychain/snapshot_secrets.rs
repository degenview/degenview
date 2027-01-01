//! The secrets a snapshot provider asks for (an API key, an access token), kept in the system's
//! secure storage beside the data providers' keys. One store serves every provider: a secret is
//! addressed by the provider and the field, so a new provider needs nothing here.
//!
//! The window never waits for the secure storage. Whether a secret is saved is asked on a thread
//! of its own the first time (the answer is then cached, and the window is asked to repaint), so
//! the camera menu, which asks every frame, reads cached state; until the answer is in a secret is
//! [`SecretState::Checking`]. A secret's value is read only when an upload needs it, on the
//! upload's worker, so a user who never shares a snapshot is never prompted, and the cache is
//! never locked while the storage is. Under `DEGENVIEW_NO_KEYCHAIN` (and on platforms with no
//! secure storage) it lives in memory for the session; a field's environment variable stands in
//! when nothing is saved.

use crate::service::keychain::backend::{KeyBackend, Scope, SecretStoreError, default_backend};
use crate::service::keychain::cached_item::{CachedItem, CachedItems, Refusals, Refused, Secret};
use crate::service::keychain::environment::{non_blank, process_env};
use crate::service::snapshot::providers::{FieldSpec, SecretPresence, Secrets, SnapshotProvider};
use degenview_market_core::lock::lock;
use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};

const SERVICE: &str = "es.nico.degenview.snapshots";
const SCOPE: Scope = Scope {
    service: SERVICE,
    shared_group: false,
};

/// Where a secret stands.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SecretState {
    /// Saved in the secure storage.
    Saved,
    /// Not saved, but the field's environment variable gives one.
    FromEnvironment,
    Missing,
    /// The secure storage has not answered yet (it is being asked, off the window's thread).
    Checking,
}

impl SecretState {
    pub fn is_present(self) -> bool {
        matches!(self, Self::Saved | Self::FromEnvironment)
    }
}

/// A secret the storage would not take is not used: the card says it was not saved and keeps what
/// was typed. Removing one cannot report a refusal, so it is no longer used in this run.
const REFUSALS: Refusals = Refusals {
    save: Refused::ChangesNothing,
    removal: Refused::CountsForSession,
};

/// A secret without the blanks around it, whoever wrote the item.
#[derive(Clone, Default, PartialEq)]
struct Trimmed(String);

impl Secret for Trimmed {
    fn is_present(&self) -> bool {
        !self.0.is_empty()
    }

    fn to_item(&self) -> Result<String, SecretStoreError> {
        Ok(self.0.clone())
    }

    fn from_item(text: &str) -> Option<Self> {
        Some(Self(text.trim().to_owned()))
    }
}

type OnReady = Arc<dyn Fn() + Send + Sync>;

pub struct SnapshotSecrets {
    /// One item per provider and field.
    secrets: CachedItems<Trimmed>,
    env: Box<OwnedEnv>,
    /// Whether "is it saved" is asked on a thread of its own. The app's store does; a test's may
    /// answer on the spot.
    asynchronous: bool,
    /// The accounts a thread is asking the storage about.
    checking: Arc<Mutex<HashSet<String>>>,
    /// What to call when an answer arrives, so a window that showed "checking" is drawn again.
    on_ready: Arc<Mutex<Option<OnReady>>>,
}

type OwnedEnv = dyn Fn(&str) -> Option<String> + Send + Sync;

/// The account a field's secret is saved under.
fn account(provider: &str, field: &FieldSpec) -> String {
    field
        .account
        .map_or_else(|| format!("{provider}.{}-v1", field.key), str::to_owned)
}

impl SnapshotSecrets {
    /// The real thing: the storage is asked off the window's thread.
    pub fn with_backend(backend: Box<dyn KeyBackend>) -> Self {
        Self::build(backend, Box::new(process_env), true)
    }

    /// For a test: the storage and the environment it sees, answering on the spot.
    #[cfg(test)]
    pub fn with(backend: Box<dyn KeyBackend>, env: Box<OwnedEnv>) -> Self {
        Self::build(backend, env, false)
    }

    /// For a test of the thread: like [`Self::with`], but asked the way the app asks.
    #[cfg(test)]
    pub fn asynchronous(backend: Box<dyn KeyBackend>, env: Box<OwnedEnv>) -> Self {
        Self::build(backend, env, true)
    }

    fn build(backend: Box<dyn KeyBackend>, env: Box<OwnedEnv>, asynchronous: bool) -> Self {
        Self {
            secrets: CachedItems::new(Arc::from(backend), SCOPE, REFUSALS),
            env,
            asynchronous,
            checking: Arc::default(),
            on_ready: Arc::default(),
        }
    }

    /// The store every window shares.
    pub fn shared() -> Arc<Self> {
        static STORE: OnceLock<Arc<SnapshotSecrets>> = OnceLock::new();
        STORE
            .get_or_init(|| Arc::new(Self::with_backend(default_backend())))
            .clone()
    }

    /// Calls `ready` whenever an answer from the storage arrives (from the thread that asked).
    pub fn set_on_ready(&self, ready: OnReady) {
        *lock(&self.on_ready) = Some(ready);
    }

    fn item(&self, provider: &str, field: &FieldSpec) -> Arc<CachedItem<Trimmed>> {
        self.secrets.item(account(provider, field))
    }

    fn environment(&self, field: &FieldSpec) -> Option<String> {
        non_blank(field.env.and_then(|name| (self.env)(name)))
    }

    /// The saved secret, else the environment's. The first read may prompt for access, which no
    /// window asking whether the secret is saved waits for. Call it on a worker.
    pub fn value(&self, provider: &str, field: &FieldSpec) -> Option<String> {
        self.item(provider, field)
            .secret()
            .map(|secret| secret.0)
            .or_else(|| self.environment(field))
    }

    /// Whether a secret is saved, without reading it (so without a prompt), if that is known. The
    /// first time it is not: the storage is asked on a thread of its own, and the answer is there
    /// on a later frame.
    fn is_saved(&self, provider: &str, field: &FieldSpec) -> Option<bool> {
        let item = self.item(provider, field);
        if let Some(known) = item.known_saved() {
            return Some(known);
        }
        if !self.asynchronous {
            return Some(item.is_saved());
        }
        let account = account(provider, field);
        if !lock(&self.checking).insert(account.clone()) {
            return None;
        }
        let (checking, on_ready) = (Arc::clone(&self.checking), Arc::clone(&self.on_ready));
        std::thread::spawn(move || {
            item.is_saved();
            lock(&checking).remove(&account);
            let ready = lock(&on_ready).clone();
            if let Some(ready) = ready {
                ready();
            }
        });
        None
    }

    pub fn state(&self, provider: &str, field: &FieldSpec) -> SecretState {
        let environment = self.environment(field).is_some();
        match self.is_saved(provider, field) {
            Some(true) => SecretState::Saved,
            Some(false) if environment => SecretState::FromEnvironment,
            Some(false) => SecretState::Missing,
            None if environment => SecretState::FromEnvironment,
            None => SecretState::Checking,
        }
    }

    /// Which of a provider's secrets have a value, and whether any is still being asked after.
    /// Never prompts and never waits.
    pub fn presence(&self, provider: &dyn SnapshotProvider) -> SecretPresence {
        let descriptor = provider.descriptor();
        let mut present = SecretPresence::default();
        for field in descriptor.secret_fields() {
            match self.state(descriptor.id, field) {
                SecretState::Checking => present.mark_pending(),
                state if state.is_present() => present.insert(field.key),
                _ => {}
            }
        }
        present
    }

    /// Every secret a provider has, for one upload. Called on a worker: it may prompt.
    pub fn read_all(&self, provider: &dyn SnapshotProvider) -> Secrets {
        let descriptor = provider.descriptor();
        let mut secrets = Secrets::default();
        for field in descriptor.secret_fields() {
            if let Some(value) = self.value(descriptor.id, field) {
                secrets.insert(field.key, value);
            }
        }
        secrets
    }

    /// Saves the trimmed secret; an empty one removes it.
    pub fn save(
        &self,
        provider: &str,
        field: &FieldSpec,
        value: &str,
    ) -> Result<(), SecretStoreError> {
        let value = value.trim();
        if value.is_empty() {
            self.remove(provider, field);
            return Ok(());
        }
        self.item(provider, field).save(Trimmed(value.to_owned()))
    }

    pub fn remove(&self, provider: &str, field: &FieldSpec) {
        // Best effort: the secret is also forgotten here, and a new one replaces it on the next share.
        let _ = self.item(provider, field).remove();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::chart::snapshot::SELF_HOSTED;
    use crate::service::keychain::backend::MemoryBackend;
    use crate::service::snapshot::providers::{imgbb, self_hosted};
    use crate::service::work_queue::JOB_DEADLINE;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::mpsc::{Receiver, RecvTimeoutError};
    use std::thread::ThreadId;

    fn store_with_env(env: &'static [(&'static str, &'static str)]) -> SnapshotSecrets {
        SnapshotSecrets::with(
            Box::new(MemoryBackend::default()),
            Box::new(move |name| {
                env.iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| (*value).to_owned())
            }),
        )
    }

    fn store() -> SnapshotSecrets {
        store_with_env(&[])
    }

    fn imgbb_key() -> &'static FieldSpec {
        imgbb::IMGBB
            .descriptor()
            .field("key")
            .expect("the key field")
    }

    fn host_token() -> &'static FieldSpec {
        self_hosted::SELF_HOSTED_PROVIDER
            .descriptor()
            .field("token")
            .expect("the token field")
    }

    #[test]
    fn a_saved_secret_is_trimmed_and_read_back() {
        let (store, key) = (store(), imgbb_key());
        assert_eq!(store.state("imgbb", key), SecretState::Missing);
        store.save("imgbb", key, "  abc123  ").unwrap();
        assert_eq!(store.state("imgbb", key), SecretState::Saved);
        assert_eq!(store.value("imgbb", key).as_deref(), Some("abc123"));
    }

    #[test]
    fn saving_nothing_removes_it() {
        let (store, key) = (store(), imgbb_key());
        store.save("imgbb", key, "abc").unwrap();
        store.save("imgbb", key, "   ").unwrap();
        assert_eq!(store.state("imgbb", key), SecretState::Missing);
        assert_eq!(store.value("imgbb", key), None);
    }

    #[test]
    fn the_environment_stands_in_only_when_nothing_is_saved() {
        let store = store_with_env(&[(imgbb::KEY_ENV, " from-env ")]);
        let key = imgbb_key();
        assert_eq!(store.state("imgbb", key), SecretState::FromEnvironment);
        assert_eq!(store.value("imgbb", key).as_deref(), Some("from-env"));
        store.save("imgbb", key, "saved").unwrap();
        assert_eq!(store.state("imgbb", key), SecretState::Saved);
        assert_eq!(store.value("imgbb", key).as_deref(), Some("saved"));
        store.remove("imgbb", key);
        assert_eq!(store.value("imgbb", key).as_deref(), Some("from-env"));
        assert_eq!(store_with_env(&[]).value("imgbb", key), None);
    }

    #[test]
    fn providers_do_not_share_secrets() {
        let (store, key, token) = (store(), imgbb_key(), host_token());
        store.save("imgbb", key, "imgbb-secret").unwrap();
        assert_eq!(store.state(SELF_HOSTED, token), SecretState::Missing);
        store.save(SELF_HOSTED, token, "host-token").unwrap();
        assert_eq!(store.value("imgbb", key).as_deref(), Some("imgbb-secret"));
        assert_eq!(
            store.value(SELF_HOSTED, token).as_deref(),
            Some("host-token")
        );
    }

    #[test]
    fn a_field_keeps_the_account_it_was_saved_under() {
        assert_eq!(
            account(SELF_HOSTED, host_token()),
            "host-token-v1",
            "a token saved before providers is still found"
        );
        assert_eq!(account("imgbb", imgbb_key()), "imgbb.key-v1");
    }

    #[test]
    fn presence_and_every_secret_are_read_per_provider() {
        let store = store();
        assert!(!store.presence(&imgbb::IMGBB).has("key"));
        store.save("imgbb", imgbb_key(), "abc").unwrap();
        assert!(store.presence(&imgbb::IMGBB).has("key"));
        assert_eq!(store.read_all(&imgbb::IMGBB).get("key"), Some("abc"));
        assert!(
            !store
                .presence(&self_hosted::SELF_HOSTED_PROVIDER)
                .has("token")
        );
    }

    /// A secure storage whose `exists` (not only its read) waits to be let go, and counts asks.
    /// The thread that makes it is the window's, which may not ask it anything.
    struct Slow {
        window: ThreadId,
        release: Mutex<std::sync::mpsc::Receiver<()>>,
        asked: Arc<AtomicUsize>,
        /// Set when nobody let it go in time: whoever was to do that was waiting for the answer.
        gave_up: Arc<AtomicBool>,
    }

    impl Slow {
        fn new(release: Receiver<()>) -> Self {
            Self {
                window: std::thread::current().id(),
                release: Mutex::new(release),
                asked: Arc::default(),
                gave_up: Arc::default(),
            }
        }

        fn keep_off_the_window_thread(&self) {
            assert_ne!(
                std::thread::current().id(),
                self.window,
                "the window's thread asked the storage"
            );
        }
    }

    impl KeyBackend for Slow {
        fn read(&self, _: Scope, _: &str) -> Option<String> {
            self.keep_off_the_window_thread();
            Some("secret".to_owned())
        }
        fn exists(&self, _: Scope, _: &str) -> bool {
            self.keep_off_the_window_thread();
            self.asked.fetch_add(1, Ordering::SeqCst);
            if self.release.lock().unwrap().recv_timeout(JOB_DEADLINE)
                == Err(RecvTimeoutError::Timeout)
            {
                self.gave_up.store(true, Ordering::SeqCst);
            }
            true
        }
        fn write(&self, _: Scope, _: &str, _: &str) -> Result<(), SecretStoreError> {
            Ok(())
        }
        fn delete(&self, _: Scope, _: &str) -> Result<(), SecretStoreError> {
            Ok(())
        }
    }

    #[test]
    fn asking_whether_a_secret_is_saved_never_makes_the_window_wait() {
        // A secure storage that is slow to answer (a keyring service starting up) is asked on a
        // thread of its own; the window, which asks every frame, gets "checking". It does not
        // answer until this test lets it, so every call before that returned without it.
        let (release, released) = std::sync::mpsc::channel();
        let slow = Slow::new(released);
        let (asked, gave_up) = (Arc::clone(&slow.asked), Arc::clone(&slow.gave_up));
        let store = SnapshotSecrets::asynchronous(Box::new(slow), Box::new(|_| None));
        let (ready, answered) = std::sync::mpsc::channel();
        store.set_on_ready(Arc::new(move || {
            let _ = ready.send(());
        }));
        let key = imgbb_key();
        for _ in 0..50 {
            let state = store.state("imgbb", key);
            assert!(
                !gave_up.load(Ordering::SeqCst),
                "the window waited for the storage"
            );
            assert_eq!(state, SecretState::Checking);
        }
        let presence = store.presence(&imgbb::IMGBB);
        assert!(presence.is_pending() && !presence.has("key"));
        // The answer arrives: the window is told to draw again, and then it reads the answer.
        release.send(()).unwrap();
        answered
            .recv_timeout(JOB_DEADLINE)
            .expect("told when the answer arrived");
        assert_eq!(store.state("imgbb", key), SecretState::Saved);
        let presence = store.presence(&imgbb::IMGBB);
        assert!(!presence.is_pending() && presence.has("key"));
        assert_eq!(
            asked.load(Ordering::SeqCst),
            1,
            "asked once, however many frames asked meanwhile"
        );
    }

    #[test]
    fn an_environment_variable_needs_no_answer_from_the_storage() {
        let (_release, released) = std::sync::mpsc::channel();
        let store = SnapshotSecrets::asynchronous(
            Box::new(Slow::new(released)),
            Box::new(|name| (name == imgbb::KEY_ENV).then(|| "from-env".to_owned())),
        );
        assert_eq!(
            store.state("imgbb", imgbb_key()),
            SecretState::FromEnvironment,
            "known at once, though the storage has not answered"
        );
    }

    /// A secure storage whose first read waits for the user (a Keychain prompt).
    struct Prompting {
        release: Mutex<std::sync::mpsc::Receiver<()>>,
        asked: std::sync::mpsc::SyncSender<()>,
    }

    impl KeyBackend for Prompting {
        fn read(&self, _: Scope, _: &str) -> Option<String> {
            let _ = self.asked.send(());
            let _ = self.release.lock().unwrap().recv();
            Some("secret".to_owned())
        }
        fn exists(&self, _: Scope, _: &str) -> bool {
            true
        }
        fn write(&self, _: Scope, _: &str, _: &str) -> Result<(), SecretStoreError> {
            Ok(())
        }
        fn delete(&self, _: Scope, _: &str) -> Result<(), SecretStoreError> {
            Ok(())
        }
    }

    #[test]
    fn the_window_is_not_kept_waiting_while_a_prompt_is_open_on_the_upload_thread() {
        // The camera menu asks which secrets exist on every frame, on the UI thread; an upload
        // reads one on a worker, and the secure storage may be showing a prompt for it. The
        // window must not wait for the user to answer.
        let (release, released) = std::sync::mpsc::channel();
        let (asked, was_asked) = std::sync::mpsc::sync_channel(1);
        let store = Arc::new(SnapshotSecrets::with(
            Box::new(Prompting {
                release: Mutex::new(released),
                asked,
            }),
            Box::new(|_| None),
        ));
        let worker = {
            let store = Arc::clone(&store);
            std::thread::spawn(move || store.value("imgbb", imgbb_key()))
        };
        was_asked
            .recv_timeout(crate::service::work_queue::JOB_DEADLINE)
            .expect("the worker reached the prompt");
        let (done, finished) = std::sync::mpsc::channel();
        let ui = {
            let store = Arc::clone(&store);
            std::thread::spawn(move || {
                let state = store.state("imgbb", imgbb_key());
                let presence = store.presence(&imgbb::IMGBB).has("key");
                let _ = done.send((state, presence));
            })
        };
        let answered = finished.recv_timeout(crate::service::work_queue::JOB_DEADLINE);
        release.send(()).unwrap();
        assert_eq!(worker.join().unwrap().as_deref(), Some("secret"));
        ui.join().unwrap();
        assert!(
            answered.is_ok(),
            "the UI thread waited for a secure-storage prompt it has nothing to do with"
        );
    }
}
