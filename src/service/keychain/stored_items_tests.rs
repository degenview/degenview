//! What every store asks of the secure storage, and when: a changed name, group or format loses the
//! keys people saved, and a read where there was none can raise a permission dialog.
//!
//! Each store runs over a backend in memory that writes down every call. What it saw is compared
//! with the committed `stored_items.txt`. A new provider adds lines there; a line that *changes* is
//! an item people already have and the app no longer finds, or a call it did not make before.

use crate::service::keychain::ai_keys::AiKeyStore;
use crate::service::keychain::api_keys::{
    AlpacaCredentials, AlpacaCredentialsStore, AlpacaSignIn, AlpacaSignInStore, ApiKeyStore,
    BITPANDA_KEY, CMC_KEY, CredentialPair, CredentialsStore, KeyBackend, MemoryBackend,
    OandaCredentialsStore, TIINGO_KEY, TWELVEDATA_KEY,
};
use crate::service::keychain::broker_secrets::BrokerSecrets;
use crate::service::keychain::data_secrets::DataSecrets;
use crate::service::keychain::key_standing::KeyStamp;
use crate::service::keychain::mcp_seal::{KeyState, SealKeyStore};
use crate::service::keychain::proxy_password::ProxyPasswordStore;
use crate::service::keychain::snapshot_secrets::SnapshotSecrets;
use crate::service::keychain::webhook_secrets::Scope;
use crate::service::llm::ProviderKind;
use crate::service::snapshot::providers;
use crate::service::webhook::delivery::SecretStoreError;
use degenview_brokers::{BrokerId, Credentials, SecretStore};
use degenview_market_core::lock::lock;
use degenview_market_core::market::oanda::{OandaCredentials, OandaEnvironment};
use std::fmt::Debug;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

// MARK: The storage that writes down what it is asked

#[derive(Default)]
struct Storage {
    items: MemoryBackend,
    calls: Mutex<Vec<String>>,
    refuse_writes: AtomicBool,
    refuse_deletes: AtomicBool,
}

impl Storage {
    fn note(&self, call: &str, scope: Scope, account: &str, rest: &str) {
        let group = if scope.shared_group { "shared" } else { "own" };
        lock(&self.calls).push(format!("{call} {group} {}/{account}{rest}", scope.service));
    }

    fn take_calls(&self) -> Vec<String> {
        std::mem::take(&mut *lock(&self.calls))
    }

    fn refuse(&self, writes: bool, deletes: bool) {
        self.refuse_writes.store(writes, Ordering::SeqCst);
        self.refuse_deletes.store(deletes, Ordering::SeqCst);
    }

    fn answer(refused: &AtomicBool) -> Result<(), SecretStoreError> {
        if refused.load(Ordering::SeqCst) {
            return Err(SecretStoreError("refused".to_owned()));
        }
        Ok(())
    }
}

impl KeyBackend for Arc<Storage> {
    fn read(&self, scope: Scope, account: &str) -> Option<String> {
        self.note("read", scope, account, "");
        self.items.read(scope, account)
    }
    fn exists(&self, scope: Scope, account: &str) -> bool {
        self.note("exists", scope, account, "");
        self.items.exists(scope, account)
    }
    fn write(&self, scope: Scope, account: &str, value: &str) -> Result<(), SecretStoreError> {
        self.note("write", scope, account, &format!(" = {value:?}"));
        Storage::answer(&self.refuse_writes)?;
        self.items.write(scope, account, value)
    }
    fn delete(&self, scope: Scope, account: &str) -> Result<(), SecretStoreError> {
        self.note("delete", scope, account, "");
        Storage::answer(&self.refuse_deletes)?;
        self.items.delete(scope, account)
    }
}

// MARK: Any store, asked the same questions

/// One secret of one store, over a storage of its own. `T` is what a caller saves and reads.
struct Subject<S> {
    name: &'static str,
    make: fn(Arc<Storage>) -> S,
    /// Where the secret is, for a test that puts one there behind the store's back.
    place: (Scope, String),
    /// What an earlier run of the app left there, and what is no secret of this kind.
    stored: &'static str,
    unreadable: &'static [&'static str],
    save: fn(&S, Typed) -> String,
    remove: fn(&S) -> String,
    read: fn(&S) -> String,
    is_saved: fn(&S) -> String,
    stamp: Option<fn(&S) -> KeyStamp>,
}

/// What is typed into the field: two secrets, one typed untidily, one half or blank.
#[derive(Clone, Copy, Debug)]
enum Typed {
    First,
    FirstUntidy,
    Second,
    Incomplete,
}

fn said<T: Debug, E: Debug>(result: Result<T, E>) -> String {
    format!("{result:?}")
}

/// A run over one store: every step with its answer, and the calls it made under it.
struct Run<'a, S> {
    subject: &'a Subject<S>,
    storage: Arc<Storage>,
    store: S,
    lines: Vec<String>,
}

impl<'a, S> Run<'a, S> {
    fn new(subject: &'a Subject<S>, what: &str, before: &[(Scope, &str)]) -> Self {
        let storage = Arc::new(Storage::default());
        for (scope, value) in before {
            storage
                .items
                .write(*scope, &subject.place.1, value)
                .expect("memory");
        }
        let store = (subject.make)(Arc::clone(&storage));
        let mut run = Self {
            subject,
            storage,
            store,
            lines: vec![format!("## {}: {what}", subject.name)],
        };
        run.step("made", String::new());
        run
    }

    fn step(&mut self, step: &str, answer: String) {
        let stamp = self.subject.stamp.map_or_else(String::new, |stamp| {
            let KeyStamp {
                configured,
                revision,
                ..
            } = stamp(&self.store);
            format!("  [{configured:?} #{revision}]")
        });
        self.lines.push(format!("{step}: {answer}{stamp}"));
        let calls = self.storage.take_calls();
        self.lines
            .extend(calls.into_iter().map(|call| format!("    {call}")));
    }

    fn save(&mut self, typed: Typed) -> &mut Self {
        let answer = (self.subject.save)(&self.store, typed);
        self.step(&format!("save {typed:?}"), answer);
        self
    }

    fn remove(&mut self) -> &mut Self {
        let answer = (self.subject.remove)(&self.store);
        self.step("remove", answer);
        self
    }

    fn read(&mut self) -> &mut Self {
        let answer = (self.subject.read)(&self.store);
        self.step("read", answer);
        self
    }

    fn is_saved(&mut self) -> &mut Self {
        let answer = (self.subject.is_saved)(&self.store);
        self.step("is saved", answer);
        self
    }

    fn refuse(&mut self, writes: bool, deletes: bool) -> &mut Self {
        self.storage.refuse(writes, deletes);
        self.lines
            .push(format!("refusing writes {writes}, removals {deletes}"));
        self
    }
}

fn runs<S>(subject: &Subject<S>, found: &mut Vec<String>) {
    let scope = subject.place.0;
    let mut add = |run: &mut Run<'_, S>| found.append(&mut run.lines);

    add(Run::new(subject, "nothing stored", &[])
        .is_saved()
        .is_saved()
        .read()
        .read()
        .is_saved());
    add(Run::new(subject, "removing nothing", &[])
        .is_saved()
        .remove()
        .is_saved()
        .read());
    let stored = [(scope, subject.stored)];
    add(Run::new(subject, "stored earlier, asked first", &stored)
        .is_saved()
        .is_saved()
        .read()
        .read()
        .is_saved());
    add(Run::new(subject, "stored earlier, read first", &stored)
        .read()
        .is_saved());
    add(
        Run::new(subject, "stored earlier, typed again unread", &stored)
            .save(Typed::First)
            .read(),
    );
    add(Run::new(subject, "stored earlier, removed unread", &stored)
        .remove()
        .is_saved()
        .read());
    add(Run::new(subject, "a life", &[])
        .save(Typed::FirstUntidy)
        .is_saved()
        .read()
        .save(Typed::First)
        .save(Typed::Second)
        .read()
        .save(Typed::Incomplete)
        .is_saved()
        .read()
        .save(Typed::Second)
        .remove()
        .remove()
        .is_saved()
        .read());
    add(Run::new(subject, "nothing stored, writes refused", &[])
        .refuse(true, false)
        .is_saved()
        .save(Typed::First)
        .is_saved()
        .read()
        .refuse(false, false)
        .save(Typed::First)
        .read());
    add(
        Run::new(subject, "stored and read, writes refused", &stored)
            .read()
            .refuse(true, false)
            .save(Typed::Second)
            .is_saved()
            .read(),
    );
    add(
        Run::new(subject, "stored and unread, writes refused", &stored)
            .refuse(true, false)
            .save(Typed::Second)
            .is_saved()
            .read(),
    );
    add(
        Run::new(subject, "stored and read, removals refused", &stored)
            .read()
            .refuse(false, true)
            .remove()
            .is_saved()
            .read()
            .save(Typed::Incomplete)
            .is_saved()
            .read(),
    );
    add(
        Run::new(subject, "stored and unread, removals refused", &stored)
            .refuse(false, true)
            .remove()
            .is_saved()
            .read(),
    );
    for text in subject.unreadable {
        add(
            Run::new(subject, &format!("holds {text:?}"), &[(scope, text)])
                .is_saved()
                .read()
                .is_saved()
                .save(Typed::First)
                .read(),
        );
    }
}

// MARK: The stores

const BROKER: BrokerId = BrokerId::new("acme");

fn place(service: &'static str, shared_group: bool, account: &str) -> (Scope, String) {
    (
        Scope {
            service,
            shared_group,
        },
        account.to_owned(),
    )
}

/// The one string a store of single keys is given.
fn text(typed: Typed) -> &'static str {
    match typed {
        Typed::First => "k3y ünï",
        Typed::FirstUntidy => "  k3y ünï\n",
        Typed::Second => "other",
        Typed::Incomplete => "",
    }
}

const BLANK: &[&str] = &["", "  ", " padded "];

fn single_key(
    name: &'static str,
    service: &'static str,
    make: fn(Arc<Storage>) -> ApiKeyStore,
) -> Subject<ApiKeyStore> {
    Subject {
        name,
        make,
        place: place(service, false, "api-key-v1"),
        stored: "k3y ünï",
        unreadable: BLANK,
        save: |store, typed| said(store.save(text(typed))),
        remove: |store| said(store.remove()),
        read: |store| format!("{:?}", store.api_key()),
        is_saved: |store| store.is_configured().to_string(),
        stamp: Some(ApiKeyStore::stamp),
    }
}

fn alpaca_typed(typed: Typed) -> AlpacaCredentials {
    let (key_id, secret_key) = match typed {
        Typed::First => ("PK1", "s1"),
        Typed::FirstUntidy => (" PK1 ", "s1\n"),
        Typed::Second => ("PK2", "s2"),
        Typed::Incomplete => ("PK3 ", " "),
    };
    AlpacaCredentials {
        key_id: key_id.into(),
        secret_key: secret_key.into(),
    }
}

fn sign_in_typed(typed: Typed) -> AlpacaSignIn {
    let (access_token, scope) = match typed {
        Typed::First => ("t1", "data"),
        Typed::FirstUntidy => (" t1\n", " data "),
        Typed::Second => ("t2", ""),
        Typed::Incomplete => (" ", "data"),
    };
    AlpacaSignIn {
        access_token: access_token.into(),
        scope: scope.into(),
    }
}

fn oanda_typed(typed: Typed) -> OandaCredentials {
    let (account_id, access_token, environment) = match typed {
        Typed::First => ("001", "t1", OandaEnvironment::Live),
        Typed::FirstUntidy => (" 001", "t1 ", OandaEnvironment::Live),
        Typed::Second => ("001", "t1", OandaEnvironment::Practice),
        Typed::Incomplete => ("", "t3", OandaEnvironment::Practice),
    };
    OandaCredentials {
        account_id: account_id.into(),
        access_token: access_token.into(),
        environment,
    }
}

fn credentials_read<C: CredentialPair>(store: &CredentialsStore<C>) -> String {
    let read = store.credentials();
    let text = serde_json::to_string(&read.record()).expect("a record");
    format!("{text} complete {}", read.is_configured())
}

fn alpaca_keys() -> Subject<AlpacaCredentialsStore> {
    Subject {
        name: "Alpaca keys",
        make: |storage| AlpacaCredentialsStore::with_backend(Box::new(storage)),
        place: place("es.nico.degenview.alpaca", true, "credentials-v1"),
        stored: r#"{"keyID":"PK1","secretKey":"s1"}"#,
        unreadable: &["not json", r#"{"keyID":"PK1","secretKey":""}"#],
        save: |store, typed| said(store.save(&alpaca_typed(typed))),
        remove: |store| said(store.save(&AlpacaCredentials::default())),
        read: credentials_read,
        is_saved: |store| store.is_configured().to_string(),
        stamp: Some(AlpacaCredentialsStore::stamp),
    }
}

fn alpaca_sign_in() -> Subject<AlpacaSignInStore> {
    Subject {
        name: "Alpaca sign-in",
        make: |storage| AlpacaSignInStore::with_backend(Box::new(storage)),
        place: place("es.nico.degenview.alpaca", true, "sign-in-v1"),
        stored: r#"{"access_token":"t1"}"#,
        unreadable: &["not json"],
        save: |store, typed| said(store.save(&sign_in_typed(typed))),
        remove: |store| said(store.save(&AlpacaSignIn::default())),
        read: credentials_read,
        is_saved: |store| store.is_configured().to_string(),
        stamp: Some(AlpacaSignInStore::stamp),
    }
}

fn oanda() -> Subject<OandaCredentialsStore> {
    Subject {
        name: "Oanda",
        make: |storage| OandaCredentialsStore::with_backend(Box::new(storage)),
        place: place("es.nico.degenview.oanda", true, "credentials-v1"),
        stored: r#"{"accountId":"001","accessToken":"t1"}"#,
        unreadable: &["not json", r#"{"accountId":"001"}"#],
        save: |store, typed| said(store.save(&oanda_typed(typed))),
        remove: |store| said(store.save(&OandaCredentials::default())),
        read: credentials_read,
        is_saved: |store| store.is_configured().to_string(),
        stamp: Some(OandaCredentialsStore::stamp),
    }
}

fn ai_key() -> Subject<AiKeyStore> {
    const KIND: ProviderKind = ProviderKind::Anthropic;
    Subject {
        name: "AI key",
        make: |storage| AiKeyStore::with_backend(Box::new(storage)),
        place: place("es.nico.degenview.ai", false, "anthropic-key-v1"),
        stored: "k3y ünï",
        unreadable: BLANK,
        save: |store, typed| said(store.save(KIND, text(typed))),
        remove: |store| {
            store.remove(KIND);
            "done".to_owned()
        },
        read: |store| format!("{:?}", store.key(KIND)),
        is_saved: |store| store.is_configured(KIND).to_string(),
        stamp: None,
    }
}

fn proxy_password() -> Subject<ProxyPasswordStore> {
    Subject {
        name: "proxy password",
        make: |storage| ProxyPasswordStore::with_backend(Box::new(storage)),
        place: place("es.nico.degenview.network", false, "proxy-password-v1"),
        stored: "k3y ünï",
        unreadable: BLANK,
        save: |store, typed| said(store.save(text(typed))),
        remove: |store| said(store.remove()),
        read: |store| format!("{:?}", store.read()),
        is_saved: |store| store.is_saved().to_string(),
        stamp: None,
    }
}

fn broker_typed(typed: Typed) -> Credentials {
    let pair = |name: &str, key: &str| {
        Credentials::new()
            .with("name", name)
            .with("private_key", key)
    };
    match typed {
        Typed::First => pair("n1", "line\nline"),
        Typed::FirstUntidy => pair(" n1 ", "line\nline\n"),
        Typed::Second => pair("n2", ""),
        Typed::Incomplete => pair(" ", ""),
    }
}

fn broker() -> Subject<BrokerSecrets> {
    Subject {
        name: "broker",
        make: |storage| BrokerSecrets::with_backend(Box::new(storage)),
        place: place("es.nico.degenview.broker", false, "acme-default-v1"),
        stored: r#"{"name":"n1","private_key":"line\nline"}"#,
        unreadable: &["not json", r#"{"name":" "}"#],
        save: |store, typed| said(store.save(BROKER, "default", &broker_typed(typed))),
        remove: |store| said(store.delete(BROKER, "default")),
        read: |store| {
            let read = store.load(BROKER, "default").expect("never an error");
            format!("{:?}", read.map(|credentials| credentials.to_json()))
        },
        is_saved: |store| store.is_configured(BROKER, "default").to_string(),
        stamp: None,
    }
}

fn snapshot_key() -> Subject<SnapshotSecrets> {
    fn key() -> &'static providers::FieldSpec {
        let imgbb = providers::provider("imgbb").expect("imgbb");
        imgbb.descriptor().field("key").expect("its key")
    }
    Subject {
        name: "snapshot key",
        make: |storage| SnapshotSecrets::with(Box::new(storage), Box::new(|_| None)),
        place: place("es.nico.degenview.snapshots", false, "imgbb.key-v1"),
        stored: "k3y ünï",
        unreadable: BLANK,
        save: |store, typed| said(store.save("imgbb", key(), text(typed))),
        remove: |store| {
            store.remove("imgbb", key());
            "done".to_owned()
        },
        read: |store| format!("{:?}", store.value("imgbb", key())),
        is_saved: |store| format!("{:?}", store.state("imgbb", key())),
        stamp: None,
    }
}

fn data_secret() -> Subject<DataSecrets> {
    Subject {
        name: "data source",
        make: |storage| DataSecrets::with_backend(Box::new(storage)),
        place: place("es.nico.degenview.data", true, "rest-1"),
        stored: r#"{"origin":"https://api.test","secret":"k3y"}"#,
        unreadable: &[
            "not json",
            r#"{"origin":"https://other.test","secret":"k3y"}"#,
        ],
        save: |store, typed| said(store.save("rest-1", "https://api.test", text(typed))),
        remove: |store| said(store.remove("rest-1")),
        read: |store| format!("{:?}", store.read("rest-1", "https://api.test")),
        is_saved: |_| "not asked".to_owned(),
        stamp: None,
    }
}

/// The Alpaca keys older versions kept outside the shared group, which move into it when read.
fn older_alpaca_keys(found: &mut Vec<String>) {
    let subject = alpaca_keys();
    let own = Scope {
        shared_group: false,
        ..subject.place.0
    };
    let older = r#"{"secretKey":"s1",  "keyID":"PK1"}"#;
    let mut add = |run: &mut Run<'_, _>| found.append(&mut run.lines);
    add(Run::new(&subject, "only the older item", &[(own, older)])
        .is_saved()
        .read()
        .read()
        .remove()
        .is_saved());
    add(Run::new(
        &subject,
        "only the older item, writes refused",
        &[(own, older)],
    )
    .refuse(true, false)
    .read()
    .is_saved());
    add(Run::new(
        &subject,
        "only the older item, unreadable",
        &[(own, "not json")],
    )
    .is_saved()
    .read()
    .is_saved());
    add(Run::new(
        &subject,
        "both items",
        &[(own, older), (subject.place.0, subject.stored)],
    )
    .is_saved()
    .read()
    .remove());
    add(Run::new(
        &subject,
        "an unreadable item hides the older one",
        &[(own, older), (subject.place.0, "not json")],
    )
    .is_saved()
    .read());
    add(Run::new(
        &subject,
        "both items, removals refused",
        &[(own, older), (subject.place.0, subject.stored)],
    )
    .refuse(false, true)
    .remove()
    .is_saved());
}

/// Every item there is of the stores that keep several, by writing each.
fn names(found: &mut Vec<String>) {
    found.push("## every item of the stores that keep several".to_owned());
    let storage = Arc::new(Storage::default());
    let ai = AiKeyStore::with_backend(Box::new(Arc::clone(&storage)));
    for kind in ProviderKind::ALL {
        ai.save(kind, "k").unwrap();
    }
    let snapshots = SnapshotSecrets::with(Box::new(Arc::clone(&storage)), Box::new(|_| None));
    for provider in providers::registry() {
        let descriptor = provider.descriptor();
        for field in descriptor.secret_fields() {
            snapshots.save(descriptor.id, field, "k").unwrap();
        }
    }
    let brokers = BrokerSecrets::with_backend(Box::new(Arc::clone(&storage)));
    for (broker, profile) in [("coinbase", "default"), ("alpaca", "paper")] {
        let credentials = Credentials::new().with("key", "k");
        brokers
            .save(BrokerId::new(broker), profile, &credentials)
            .unwrap();
    }
    found.extend(storage.take_calls());
}

/// The seal's key is random, so its text is checked for its shape and left out.
fn seal_key(found: &mut Vec<String>) {
    let storage = Arc::new(Storage::default());
    let store = SealKeyStore::with_backend(Box::new(Arc::clone(&storage)));
    let mut note = |step: &str| {
        found.push(format!("{step}:"));
        for call in storage.take_calls() {
            let (shown, value) = call.split_once(" = ").unwrap_or((&call, ""));
            if !value.is_empty() {
                let text = value.trim_matches('"');
                assert_eq!(text.len(), 64, "32 bytes as hex");
                assert!(text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
            }
            found.push(format!("    {shown}"));
        }
    };
    note("## MCP seal");
    assert_eq!(store.load(), KeyState::Missing);
    note("load, missing");
    let key = store.create().unwrap();
    note("create");
    assert_eq!(store.load(), KeyState::Ready(key));
    note("load");
    assert!(store.create().is_err());
    note("create again");
    store.rotate().unwrap();
    note("rotate");
}

#[test]
fn every_store_asks_for_the_items_it_always_has_and_no_oftener() {
    let mut found = Vec::new();
    names(&mut found);
    runs(&alpaca_keys(), &mut found);
    older_alpaca_keys(&mut found);
    runs(&alpaca_sign_in(), &mut found);
    runs(&oanda(), &mut found);
    runs(
        &single_key(
            "CoinMarketCap",
            "es.nico.degenview.coinmarketcap",
            |storage| ApiKeyStore::with_backend(CMC_KEY, Box::new(storage)),
        ),
        &mut found,
    );
    runs(
        &single_key("Tiingo", "es.nico.degenview.tiingo", |storage| {
            ApiKeyStore::with_backend(TIINGO_KEY, Box::new(storage))
        }),
        &mut found,
    );
    runs(
        &single_key("Bitpanda", "es.nico.degenview.bitpanda-data", |storage| {
            ApiKeyStore::with_backend(BITPANDA_KEY, Box::new(storage))
        }),
        &mut found,
    );
    runs(
        &single_key("Twelve Data", "es.nico.degenview.twelvedata", |storage| {
            ApiKeyStore::with_backend(TWELVEDATA_KEY, Box::new(storage))
        }),
        &mut found,
    );
    runs(&ai_key(), &mut found);
    runs(&proxy_password(), &mut found);
    runs(&broker(), &mut found);
    runs(&snapshot_key(), &mut found);
    runs(&data_secret(), &mut found);
    seal_key(&mut found);

    let found = found.join("\n") + "\n";
    let expected = include_str!("stored_items.txt").replace("\r\n", "\n");
    if found == expected {
        return;
    }
    let (found_lines, expected_lines) = (found.lines(), expected.lines());
    let line = found_lines
        .zip(expected_lines)
        .position(|(found, expected)| found != expected);
    panic!(
        "what the stores ask of the secure storage changed, first at line {:?} of \
         stored_items.txt. What they ask now:\n{found}",
        line.map(|line| line + 1)
    );
}
