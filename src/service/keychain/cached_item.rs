//! One item in the secure storage, with what this process already learned of it. Every store that
//! remembers a secret keeps it in one of these, so a page asking every frame whether the secret is
//! saved, or a request reading it, reaches the Keychain (and its prompt) once, not every time.
//!
//! Nothing here calls the storage while holding the lock a page takes. A Keychain write or an
//! unlock prompt lasts as long as the user takes, and `is_saved` runs on every frame: it reads
//! `state` for an instant. Two other locks are held across the storage's answer, and no page
//! takes them to ask: `reading`, so two workers do not prompt at once, and `writing`, so changes
//! land in order. A save does not wait for a read: a page may save, and the read may be a prompt
//! nobody has answered. What was saved meanwhile stands over what such a read finds.
//!
//! What the stores do differently is said where they make their items, and is only this: what the
//! secret is and how it is written down ([`Secret`]), where it is kept ([`Place`]), and what
//! becomes of a change the system refuses ([`Refusals`]). The stores that remember nothing
//! (webhooks, data sources, the MCP seal) say why, and ask the backend themselves.

use crate::service::keychain::backend::{KeyBackend, Scope, SecretStoreError};
use crate::service::keychain::key_standing::{KeyStamp, KeyStanding};
use degenview_market_core::lock::lock;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// A secret as its store holds it, and the text the system keeps for it. The default is none.
pub trait Secret: Clone + Default + PartialEq {
    /// Whether there is a secret here at all. Saving what is none removes the item.
    fn is_present(&self) -> bool;
    fn to_item(&self) -> Result<String, SecretStoreError>;
    /// The secret an item holds; `None` if the text cannot be one, which counts as not saved.
    fn from_item(text: &str) -> Option<Self>;
}

/// A key or a password, kept as it is.
impl Secret for String {
    fn is_present(&self) -> bool {
        !self.is_empty()
    }

    fn to_item(&self) -> Result<String, SecretStoreError> {
        Ok(self.clone())
    }

    fn from_item(text: &str) -> Option<Self> {
        Some(text.to_owned())
    }
}

/// Where an item is kept.
pub(crate) struct Place {
    scope: Scope,
    account: String,
    /// Where older versions kept it under the same account. Found there, it is copied to `scope`
    /// when it is read, as it was written; removing it removes both.
    older: Option<Scope>,
}

impl Place {
    pub(crate) fn new(scope: Scope, account: impl Into<String>) -> Self {
        Self {
            scope,
            account: account.into(),
            older: None,
        }
    }

    pub(crate) fn formerly(self, older: Option<Scope>) -> Self {
        Self { older, ..self }
    }

    /// The secret that is kept, and its text if it was only in the older place.
    fn read<V: Secret>(&self, backend: &dyn KeyBackend) -> Option<(V, Option<String>)> {
        if let Some(text) = backend.read(self.scope, &self.account) {
            return Some((V::from_item(&text)?, None));
        }
        let text = backend.read(self.older?, &self.account)?;
        Some((V::from_item(&text)?, Some(text)))
    }

    fn exists(&self, backend: &dyn KeyBackend) -> bool {
        backend.exists(self.scope, &self.account)
            || self
                .older
                .is_some_and(|older| backend.exists(older, &self.account))
    }

    fn write(&self, backend: &dyn KeyBackend, text: &str) -> Result<(), SecretStoreError> {
        backend.write(self.scope, &self.account, text)
    }

    /// Both places are tried, whatever the first one answers.
    fn delete(&self, backend: &dyn KeyBackend) -> Result<(), SecretStoreError> {
        let current = backend.delete(self.scope, &self.account);
        let older = self
            .older
            .map_or(Ok(()), |older| backend.delete(older, &self.account));
        current.and(older)
    }
}

/// What a change the system refused means for the rest of this session. The caller is told of the
/// refusal either way.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Refused {
    /// The change counts until the app quits: a key that could not be saved is still used, one
    /// that could not be removed is not.
    CountsForSession,
    /// Nothing changed: what was known of the item before still is.
    ChangesNothing,
}

/// What each kind of refused change means to a store.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Refusals {
    pub save: Refused,
    pub removal: Refused,
}

struct State<V> {
    /// The value read or saved this session; one that is not present is a confirmed absence.
    value: Option<V>,
    /// Whether one is saved, asked without reading it. Ignored once `value` is known.
    exists: Option<bool>,
    /// How often this process saved or removed it, for a read to see that one did meanwhile.
    writes: u64,
}

impl<V: Secret> State<V> {
    fn is_saved(&self) -> Option<bool> {
        self.value.as_ref().map(V::is_present).or(self.exists)
    }

    /// What is saved, if that is known to be this value, another or none.
    fn saved(&self) -> Option<Option<&V>> {
        match (&self.value, self.exists) {
            (Some(known), _) => Some(present(known)),
            (None, Some(false)) => Some(None),
            (None, Some(true) | None) => None,
        }
    }
}

fn present<V: Secret>(value: &V) -> Option<&V> {
    value.is_present().then_some(value)
}

pub(crate) struct CachedItem<V> {
    backend: Arc<dyn KeyBackend>,
    place: Place,
    refusals: Refusals,
    /// Held only for a moment, never across a call to the storage.
    state: Mutex<State<V>>,
    /// Held across a read of the storage.
    reading: Mutex<()>,
    /// Held across a change to the storage, and only then or after `reading`.
    writing: Mutex<()>,
    /// Whether one is saved and how often it changed, for a frame to read without a lock. Written
    /// with `state` locked.
    standing: KeyStanding,
}

impl<V: Secret> CachedItem<V> {
    pub(crate) fn new(backend: Arc<dyn KeyBackend>, place: Place, refusals: Refusals) -> Self {
        Self {
            backend,
            place,
            refusals,
            state: Mutex::new(State {
                value: None,
                exists: None,
                writes: 0,
            }),
            reading: Mutex::new(()),
            writing: Mutex::new(()),
            standing: KeyStanding::default(),
        }
    }

    /// Whether one is saved, if known, and how many times it changed in this run. Takes no lock
    /// and asks the storage nothing.
    pub(crate) fn stamp(&self) -> KeyStamp {
        self.standing.stamp()
    }

    fn known(&self) -> Option<V> {
        lock(&self.state).value.clone()
    }

    /// Asks the storage. Call it with `reading` locked.
    fn read_backend(&self) -> V {
        let writes = lock(&self.state).writes;
        let (found, older): (V, _) = self.place.read(&*self.backend).unwrap_or_default();
        if let Some(text) = older {
            let _writing = lock(&self.writing);
            // Not over a key that was saved, or back from a removal, since the read began.
            if lock(&self.state).writes == writes {
                let _ = self.place.write(&*self.backend, &text);
            }
        }
        let mut state = lock(&self.state);
        if state.writes != writes
            && let Some(saved) = &state.value
        {
            return saved.clone();
        }
        self.standing.observed(found.is_present());
        state.value = Some(found.clone());
        found
    }

    /// The item as it was last read or saved, the default if there is none. It may be incomplete:
    /// [`Self::secret`] gives out only what is a secret. The first read may prompt for Keychain
    /// access.
    pub(crate) fn read(&self) -> V {
        if let Some(value) = self.known() {
            return value;
        }
        let _reading = lock(&self.reading);
        // Another worker may have read it while this one waited for its turn.
        if let Some(value) = self.known() {
            return value;
        }
        self.read_backend()
    }

    /// The saved secret. Reads like [`Self::read`].
    pub(crate) fn secret(&self) -> Option<V> {
        Some(self.read()).filter(V::is_present)
    }

    /// The saved secret, asked of the storage again: another process may have changed it since
    /// this one read it.
    pub(crate) fn secret_fresh(&self) -> Option<V> {
        let _reading = lock(&self.reading);
        Some(self.read_backend()).filter(V::is_present)
    }

    /// Whether one is saved as far as this process knows, asking the storage nothing.
    pub(crate) fn known_saved(&self) -> Option<bool> {
        lock(&self.state).is_saved()
    }

    /// Whether one is saved. Asked of the storage once, without reading the value (so without a
    /// prompt), and without waiting for a read or a save that is under way.
    pub(crate) fn is_saved(&self) -> bool {
        if let Some(known) = self.known_saved() {
            return known;
        }
        let found = self.place.exists(&*self.backend);
        let mut state = lock(&self.state);
        // A read or a save that finished meanwhile knows better than this answer does.
        if let Some(known) = state.is_saved() {
            return known;
        }
        state.exists = Some(found);
        self.standing.observed(found);
        found
    }

    /// Saves `value` as it is; one that is no secret removes the item. What a refusal means is the
    /// store's to say ([`Refusals`]). Saving what is saved already is not a change.
    pub(crate) fn save(&self, value: V) -> Result<(), SecretStoreError> {
        let text = present(&value).map(V::to_item).transpose()?;
        let _writing = lock(&self.writing);
        // Asked before the storage changes: after it, a page may already have seen the change.
        let changed = lock(&self.state).saved() != Some(present(&value));
        let (answer, refused) = match text {
            Some(text) => (self.place.write(&*self.backend, &text), self.refusals.save),
            None => (self.place.delete(&*self.backend), self.refusals.removal),
        };
        if answer.is_ok() || refused == Refused::CountsForSession {
            let mut state = lock(&self.state);
            self.standing.written(value.is_present(), changed);
            *state = State {
                value: Some(value),
                exists: None,
                writes: state.writes + 1,
            };
        }
        answer
    }

    /// Removes the item. Not finding it is no error.
    pub(crate) fn remove(&self) -> Result<(), SecretStoreError> {
        self.save(V::default())
    }
}

/// The items of a store that keeps several under one service, told apart by account. The map is
/// locked only to find or add an item; the calls to the storage happen on the item, after the map
/// is let go, so one secret's prompt holds up no other.
pub(crate) struct CachedItems<V> {
    backend: Arc<dyn KeyBackend>,
    scope: Scope,
    refusals: Refusals,
    items: Mutex<HashMap<String, Arc<CachedItem<V>>>>,
}

impl<V: Secret> CachedItems<V> {
    pub(crate) fn new(backend: Arc<dyn KeyBackend>, scope: Scope, refusals: Refusals) -> Self {
        Self {
            backend,
            scope,
            refusals,
            items: Mutex::new(HashMap::new()),
        }
    }

    pub(crate) fn item(&self, account: String) -> Arc<CachedItem<V>> {
        let mut items = lock(&self.items);
        if let Some(item) = items.get(&account) {
            return Arc::clone(item);
        }
        let place = Place::new(self.scope, account.as_str());
        let item = Arc::new(CachedItem::new(
            Arc::clone(&self.backend),
            place,
            self.refusals,
        ));
        items.insert(account, Arc::clone(&item));
        item
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::keychain::backend::MemoryBackend;
    use crate::service::keychain::gated_backend::gated;
    use crate::service::work_queue::JOB_DEADLINE;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    const SCOPE: Scope = Scope {
        service: "es.nico.degenview.test",
        shared_group: false,
    };
    const KEPT: Refusals = Refusals {
        save: Refused::CountsForSession,
        removal: Refused::CountsForSession,
    };

    fn item(backend: impl KeyBackend + 'static) -> CachedItem<String> {
        CachedItem::new(Arc::new(backend), Place::new(SCOPE, "item"), KEPT)
    }

    /// Two workers reading an item nobody has read yet prompt once, not twice.
    #[test]
    fn two_first_reads_ask_the_storage_once() {
        let (backend, gate) = gated(true, false);
        backend.write(SCOPE, "item", "secret").unwrap();
        let secret = item(backend);
        let (first, second) = std::thread::scope(|scope| {
            let first = scope.spawn(|| secret.secret());
            gate.wait_until_held();
            let second = scope.spawn(|| secret.secret());
            // The second has had every chance to reach the storage.
            std::thread::sleep(Duration::from_millis(100));
            gate.release();
            (first.join().unwrap(), second.join().unwrap())
        });
        assert_eq!(
            (first.as_deref(), second.as_deref()),
            (Some("secret"), Some("secret"))
        );
        assert_eq!(gate.reads.load(Ordering::SeqCst), 1);
    }

    /// A change made while a slow read is under way does not wait for it, and is not overwritten
    /// by what that read finds.
    #[test]
    fn a_change_during_a_slow_read_does_not_wait_and_stays() {
        for change in ["new", ""] {
            let (backend, gate) = gated(true, false);
            backend.write(SCOPE, "item", "old").unwrap();
            let secret = item(backend);
            let slow = std::thread::scope(|scope| {
                let slow = scope.spawn(|| secret.read());
                gate.wait_until_held();
                let (sender, answer) = std::sync::mpsc::channel();
                let secret = &secret;
                scope.spawn(move || {
                    let _ = sender.send(secret.save(change.to_owned()));
                });
                let saved = answer.recv_timeout(JOB_DEADLINE);
                gate.release();
                assert_eq!(saved, Ok(Ok(())), "the save waited for the read");
                slow.join().unwrap()
            });
            assert_eq!(slow, change);
            assert_eq!(secret.read(), change);
            assert_eq!(secret.stamp().configured, Some(!change.is_empty()));
            assert_eq!(secret.stamp().revision, 1);
        }
    }

    /// An item found in its older place is copied to the new one, but not over a key that was
    /// saved, nor back after a removal, while it was being read.
    #[test]
    fn an_older_item_is_not_copied_over_a_change() {
        const OLDER: Scope = Scope {
            service: "es.nico.degenview.test.older",
            shared_group: false,
        };
        for (change, kept) in [
            (None, Some("old")),
            (Some("new"), Some("new")),
            (Some(""), None),
        ] {
            let (backend, gate) = gated(true, false);
            backend.write(OLDER, "item", "old").unwrap();
            let backend: Arc<dyn KeyBackend> = Arc::new(backend);
            let place = Place::new(SCOPE, "item").formerly(Some(OLDER));
            let secret = CachedItem::<String>::new(Arc::clone(&backend), place, KEPT);
            std::thread::scope(|scope| {
                scope.spawn(|| secret.read());
                gate.wait_until_held();
                gate.release();
                // Held again in the older place, with the new one already found empty.
                gate.wait_until_held();
                if let Some(change) = change {
                    secret.save(change.to_owned()).unwrap();
                }
                gate.release();
            });
            // One more read, let go in advance.
            gate.release();
            assert_eq!(backend.read(SCOPE, "item").as_deref(), kept);
        }
    }

    /// An answer to "is one saved?" that arrives after a save does not undo it.
    #[test]
    fn a_stale_exists_answer_does_not_hide_a_save() {
        let secret = item(MemoryBackend::default());
        assert!(!secret.is_saved());
        secret.save("v".to_owned()).unwrap();
        assert!(secret.is_saved());
        secret.remove().unwrap();
        assert!(!secret.is_saved());
    }

    /// The stamp is read without any lock of the item's, even the one held for a moment.
    #[test]
    fn a_stamp_takes_no_lock() {
        let secret = item(MemoryBackend::default());
        let held = (
            lock(&secret.reading),
            lock(&secret.writing),
            lock(&secret.state),
        );
        std::thread::scope(|scope| {
            let (sender, answer) = std::sync::mpsc::channel();
            let secret = &secret;
            scope.spawn(move || sender.send(secret.stamp().configured));
            let answered = answer.recv_timeout(JOB_DEADLINE);
            drop(held);
            assert_eq!(answered, Ok(None));
        });
    }

    /// Whether one is saved, and its stamp, are asked on a frame, for any store: neither waits for
    /// a call the storage has not answered.
    #[test]
    fn a_frame_waits_for_no_call_to_the_storage() {
        for (hold_reads, hold_writes) in [(true, false), (false, true)] {
            let (backend, gate) = gated(hold_reads, hold_writes);
            let secret = item(backend);
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    if hold_reads {
                        secret.read();
                    } else {
                        let _ = secret.save("v".to_owned());
                    }
                });
                gate.wait_until_held();
                let (sender, answer) = std::sync::mpsc::channel();
                let secret = &secret;
                scope.spawn(move || {
                    let _ = sender.send((secret.is_saved(), secret.stamp().configured));
                });
                let answered = answer.recv_timeout(JOB_DEADLINE).ok();
                gate.release();
                assert_eq!(answered, Some((false, Some(false))));
            });
        }
    }

    #[test]
    fn the_items_of_a_store_are_apart_and_each_is_remembered() {
        let store = CachedItems::<String>::new(Arc::new(MemoryBackend::default()), SCOPE, KEPT);
        store.item("a".to_owned()).save("one".to_owned()).unwrap();
        assert_eq!(store.item("a".to_owned()).known_saved(), Some(true));
        assert_eq!(store.item("b".to_owned()).known_saved(), None);
        assert_eq!(store.item("b".to_owned()).secret(), None);
    }
}
