use super::alpaca::{
    ALPACA_ACCOUNT, ALPACA_OWN, ALPACA_SHARED, ALPACA_SIGN_IN_ACCOUNT, alpaca_stamp,
};
use super::oanda::{OANDA_ACCOUNT, OANDA_SHARED};
use super::single_key::API_KEY_ACCOUNT;
use super::*;
use crate::service::keychain::backend::{
    KeyBackend, MemoryBackend, Scope, SecretStoreError, is_disabled,
};
use crate::service::keychain::gated_backend::gated;
use crate::service::keychain::key_standing;
use crate::service::keychain::shared_stores::SharedStores;
use degenview_market::ports::credentials::AlpacaAuth;
use degenview_market_core::market::oanda::{OandaCredentials, OandaEnvironment};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Shares one `MemoryBackend` between a store and the test, and counts reads.
struct Shared(Arc<MemoryBackend>, Arc<AtomicU64>);

impl KeyBackend for Shared {
    fn read(&self, scope: Scope, account: &str) -> Option<String> {
        self.1.fetch_add(1, Ordering::SeqCst);
        self.0.read(scope, account)
    }
    fn exists(&self, scope: Scope, account: &str) -> bool {
        self.0.exists(scope, account)
    }
    fn write(&self, scope: Scope, account: &str, value: &str) -> Result<(), SecretStoreError> {
        self.0.write(scope, account, value)
    }
    fn delete(&self, scope: Scope, account: &str) -> Result<(), SecretStoreError> {
        self.0.delete(scope, account)
    }
}

fn alpaca() -> (AlpacaCredentialsStore, Arc<MemoryBackend>, Arc<AtomicU64>) {
    let memory = Arc::new(MemoryBackend::default());
    let reads = Arc::new(AtomicU64::new(0));
    let store =
        AlpacaCredentialsStore::with_backend(Box::new(Shared(memory.clone(), reads.clone())));
    (store, memory, reads)
}

fn credentials(id: &str, secret: &str) -> AlpacaCredentials {
    AlpacaCredentials {
        key_id: id.into(),
        secret_key: secret.into(),
    }
}

#[test]
fn alpaca_needs_both_halves() {
    assert!(!credentials("", "").is_configured());
    assert!(!credentials("key", "  ").is_configured());
    assert!(credentials(" key ", "secret").is_configured());
}

#[test]
fn saved_alpaca_credentials_are_trimmed_and_read_back() {
    let (store, memory, _) = alpaca();
    assert!(!store.is_configured());
    assert_eq!(store.credentials(), AlpacaCredentials::default());
    store.save(&credentials("  PK123 ", " s3cret\n")).unwrap();
    assert_eq!(store.credentials(), credentials("PK123", "s3cret"));
    assert!(store.is_configured());
    // The Swift app wrote `{"keyID":…,"secretKey":…}`; the format must stay readable by it.
    let stored = memory.read(ALPACA_SHARED, ALPACA_ACCOUNT).unwrap();
    assert_eq!(stored, r#"{"keyID":"PK123","secretKey":"s3cret"}"#);
}

#[test]
fn a_fresh_store_finds_what_an_earlier_session_saved() {
    let (first, memory, _) = alpaca();
    first.save(&credentials("PK1", "S1")).unwrap();
    let reads = Arc::new(AtomicU64::new(0));
    let second = AlpacaCredentialsStore::with_backend(Box::new(Shared(memory, reads.clone())));
    assert!(second.is_configured(), "attributes only");
    assert_eq!(
        reads.load(Ordering::SeqCst),
        0,
        "no secret was read to answer that"
    );
    assert_eq!(second.credentials(), credentials("PK1", "S1"));
    assert_eq!(second.credentials(), credentials("PK1", "S1"));
    assert_eq!(reads.load(Ordering::SeqCst), 1, "read once, then cached");
}

#[test]
fn a_key_found_outside_the_shared_group_moves_into_it() {
    let (store, memory, _) = alpaca();
    memory
        .write(
            ALPACA_OWN,
            ALPACA_ACCOUNT,
            r#"{"keyID":"old","secretKey":"key"}"#,
        )
        .unwrap();
    assert!(store.is_configured());
    assert_eq!(store.credentials(), credentials("old", "key"));
    assert!(
        memory.exists(ALPACA_SHARED, ALPACA_ACCOUNT),
        "copied into the shared group"
    );
}

#[test]
fn unreadable_or_incomplete_alpaca_data_means_not_configured() {
    let (store, memory, _) = alpaca();
    memory
        .write(ALPACA_SHARED, ALPACA_ACCOUNT, "not json")
        .unwrap();
    assert_eq!(store.credentials(), AlpacaCredentials::default());
    store.save(&credentials("PK", "S")).unwrap();
    store.save(&credentials("PK", "")).unwrap();
    assert!(!store.is_configured());
    assert!(
        !memory.exists(ALPACA_SHARED, ALPACA_ACCOUNT),
        "incomplete credentials delete the item"
    );
    assert!(!memory.exists(ALPACA_OWN, ALPACA_ACCOUNT));
}

#[test]
fn the_coinmarketcap_key_saves_trims_and_removes() {
    let memory = Arc::new(MemoryBackend::default());
    let store = ApiKeyStore::with_backend(
        CMC_KEY,
        Box::new(Shared(memory.clone(), Arc::new(AtomicU64::new(0)))),
    );
    assert!(!store.is_configured());
    assert_eq!(store.api_key(), None);
    store.save("  abc-123 \n").unwrap();
    assert_eq!(store.api_key().as_deref(), Some("abc-123"));
    assert!(store.is_configured());
    assert_eq!(
        memory.read(CMC_KEY.scope, API_KEY_ACCOUNT).as_deref(),
        Some("abc-123")
    );
    store.save("   ").unwrap();
    assert_eq!(store.api_key(), None, "an empty key removes it");
    assert!(!store.is_configured());
    assert!(!memory.exists(CMC_KEY.scope, API_KEY_ACCOUNT));
}

#[test]
fn a_new_coinmarketcap_store_answers_without_reading_the_key() {
    let memory = Arc::new(MemoryBackend::default());
    memory
        .write(CMC_KEY.scope, API_KEY_ACCOUNT, "stored")
        .unwrap();
    let reads = Arc::new(AtomicU64::new(0));
    let store = ApiKeyStore::with_backend(CMC_KEY, Box::new(Shared(memory, reads.clone())));
    assert!(store.is_configured());
    assert_eq!(reads.load(Ordering::SeqCst), 0);
    assert_eq!(store.api_key().as_deref(), Some("stored"));
    assert_eq!(reads.load(Ordering::SeqCst), 1);
}

fn oanda() -> (OandaCredentialsStore, Arc<MemoryBackend>) {
    let memory = Arc::new(MemoryBackend::default());
    let store = OandaCredentialsStore::with_backend(Box::new(Shared(
        memory.clone(),
        Arc::new(AtomicU64::new(0)),
    )));
    (store, memory)
}

fn oanda_credentials(id: &str, token: &str) -> OandaCredentials {
    OandaCredentials {
        account_id: id.into(),
        access_token: token.into(),
        environment: OandaEnvironment::Live,
    }
}

#[test]
fn oanda_needs_both_halves_and_saves_them_trimmed() {
    let (store, memory) = oanda();
    assert!(!oanda_credentials("", "").is_configured());
    assert!(!oanda_credentials("001-001", "  ").is_configured());
    assert!(oanda_credentials(" 001-001 ", "tok").is_configured());
    assert!(!store.is_configured());
    store
        .save(&oanda_credentials(" 001-001 ", " tok\n"))
        .unwrap();
    assert_eq!(
        store.credentials(),
        oanda_credentials("001-001", "tok"),
        "saved trimmed"
    );
    assert!(store.is_configured());
    assert_eq!(
        memory.read(OANDA_SHARED, OANDA_ACCOUNT).as_deref(),
        Some(r#"{"accountId":"001-001","accessToken":"tok","environment":"live"}"#)
    );
    store.save(&oanda_credentials("001-001", "")).unwrap();
    assert!(
        !store.is_configured(),
        "incomplete credentials delete the item"
    );
    assert!(!memory.exists(OANDA_SHARED, OANDA_ACCOUNT));
}

#[test]
fn oanda_prefers_the_saved_credentials_and_falls_back_to_the_environment() {
    let (store, _) = oanda();
    let env = |name: &str| match name {
        OANDA_ACCOUNT_ID_ENV => Some(" env-account ".to_owned()),
        OANDA_ACCESS_TOKEN_ENV => Some("env-token".to_owned()),
        _ => None,
    };
    assert_eq!(
        oanda_credentials_with(&store, &env),
        Some(oanda_credentials("env-account", "env-token")),
        "nothing saved: the environment, live unless it says otherwise"
    );
    store
        .save(&oanda_credentials("saved-account", "saved-token"))
        .unwrap();
    assert_eq!(
        oanda_credentials_with(&store, &env),
        Some(oanda_credentials("saved-account", "saved-token"))
    );
    assert_eq!(oanda_credentials_with(&oanda().0, &|_| None), None);
    let half = |name: &str| (name == OANDA_ACCOUNT_ID_ENV).then(|| "only-id".to_owned());
    assert_eq!(oanda_credentials_with(&oanda().0, &half), None);
    let named = |value: &'static str| {
        move |name: &str| match name {
            OANDA_ENVIRONMENT_ENV => Some(value.to_owned()),
            _ => env(name),
        }
    };
    assert_eq!(
        oanda_credentials_with(&oanda().0, &named("practice")).map(|login| login.environment),
        Some(OandaEnvironment::Practice)
    );
    assert_eq!(
        oanda_credentials_with(&oanda().0, &named("demo")),
        None,
        "a misspelt environment is not sent to the live host"
    );
}

#[test]
fn the_environment_completes_a_credential_only_with_every_part() {
    let with = |pairs: &'static [(&'static str, &'static str)]| {
        move |name: &str| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        }
    };
    let check = |source, env: &dyn Fn(&str) -> Option<String>| from_environment_with(source, env);

    let both = with(&[(ALPACA_KEY_ID_ENV, "id"), (ALPACA_SECRET_KEY_ENV, "secret")]);
    assert!(check(DataSource::Alpaca, &both));
    let half = with(&[(ALPACA_KEY_ID_ENV, "id"), (ALPACA_SECRET_KEY_ENV, "  ")]);
    assert!(!check(DataSource::Alpaca, &half), "a blank secret is none");

    let oanda = with(&[
        (OANDA_ACCOUNT_ID_ENV, "001"),
        (OANDA_ACCESS_TOKEN_ENV, "tok"),
    ]);
    assert!(check(DataSource::Oanda, &oanda));
    let misspelt = with(&[
        (OANDA_ACCOUNT_ID_ENV, "001"),
        (OANDA_ACCESS_TOKEN_ENV, "tok"),
        (OANDA_ENVIRONMENT_ENV, "demo"),
    ]);
    assert!(!check(DataSource::Oanda, &misspelt));
    let lone = with(&[(OANDA_ACCOUNT_ID_ENV, "001")]);
    assert!(!check(DataSource::Oanda, &lone));

    let cmc = with(&[(CMC_API_KEY_ENV, "key")]);
    assert!(check(DataSource::CoinMarketCap, &cmc));
    assert!(!check(DataSource::CoinMarketCap, &|_| None));
    let tiingo = with(&[(TIINGO_API_KEY_ENV, "key")]);
    assert!(check(DataSource::Tiingo, &tiingo));

    let everything = |_: &str| Some("x".to_owned());
    assert!(!check(DataSource::Yahoo, &everything), "needs no key");
}

#[test]
fn a_login_printed_for_debugging_does_not_hold_its_secret() {
    let printed = format!(
        "{:?} {:#?}",
        credentials("PK123", "alpaca-s3cr3t"),
        credentials("PK123", "alpaca-s3cr3t")
    );
    assert!(!printed.contains("alpaca-s3cr3t"), "{printed}");
    assert!(printed.contains("PK123"), "the key id is no secret");
}

#[test]
fn oanda_keeps_its_environment_and_reads_older_items_as_live() {
    let (store, memory) = oanda();
    memory
        .write(
            OANDA_SHARED,
            OANDA_ACCOUNT,
            r#"{"accountId":"001-001","accessToken":"tok"}"#,
        )
        .unwrap();
    assert_eq!(store.credentials(), oanda_credentials("001-001", "tok"));

    let practice = OandaCredentials {
        environment: OandaEnvironment::Practice,
        ..oanda_credentials("101-001", "tok")
    };
    store.save(&practice).unwrap();
    let stored = memory.read(OANDA_SHARED, OANDA_ACCOUNT).unwrap();
    assert_eq!(
        OandaCredentials::from_record(serde_json::from_str(&stored).unwrap()),
        practice
    );
}

#[test]
fn under_test_the_shared_stores_never_touch_the_keychain() {
    let shared = SharedStores::take();
    assert!(is_disabled());
    let store = shared.coinmarketcap();
    store.save("session-only").unwrap();
    assert_eq!(store.api_key().as_deref(), Some("session-only"));
    store.remove().unwrap();
    let alpaca = shared.alpaca();
    alpaca.save(&credentials("PK", "S")).unwrap();
    assert!(alpaca.is_configured());
    alpaca.save(&AlpacaCredentials::default()).unwrap();
    let oanda = shared.oanda();
    oanda.save(&oanda_credentials("A", "T")).unwrap();
    assert!(oanda.is_configured());
    oanda.save(&OandaCredentials::default()).unwrap();
    assert!(!oanda.is_configured());
}

fn sign_in() -> (AlpacaSignInStore, Arc<MemoryBackend>) {
    let memory = Arc::new(MemoryBackend::default());
    let store = AlpacaSignInStore::with_backend(Box::new(Shared(
        memory.clone(),
        Arc::new(AtomicU64::new(0)),
    )));
    (store, memory)
}

fn token(access_token: &str) -> AlpacaSignIn {
    AlpacaSignIn {
        access_token: access_token.into(),
        scope: "data".into(),
    }
}

#[test]
fn a_sign_in_is_a_token_saved_trimmed_beside_the_keys_and_needs_no_scope() {
    let (store, memory) = sign_in();
    assert!(!store.is_configured());
    assert!(!token("  ").is_configured());
    assert!(
        AlpacaSignIn {
            access_token: "t".into(),
            scope: String::new()
        }
        .is_configured(),
        "an answer without a scope is still a sign-in"
    );
    store.save(&token(" abc\n")).unwrap();
    assert_eq!(store.credentials(), token("abc"));
    assert_eq!(
        memory
            .read(ALPACA_SHARED, ALPACA_SIGN_IN_ACCOUNT)
            .as_deref(),
        Some(r#"{"access_token":"abc","scope":"data"}"#)
    );
    assert!(
        !memory.exists(ALPACA_SHARED, ALPACA_ACCOUNT),
        "the keys' item is not the sign-in's"
    );
    store.save(&AlpacaSignIn::default()).unwrap();
    assert!(!store.is_configured(), "an empty token removes the item");
    assert!(!memory.exists(ALPACA_SHARED, ALPACA_SIGN_IN_ACCOUNT));
}

#[test]
fn a_sign_in_is_used_over_saved_keys_and_signing_out_brings_the_keys_back() {
    let (keys, _, _) = alpaca();
    let (sign_in, _) = sign_in();
    let env = |_: &str| None;
    keys.save(&credentials("saved-id", "saved-secret")).unwrap();
    assert_eq!(
        alpaca_credentials_with(&keys, &sign_in, &env),
        Some(AlpacaAuth::keys("saved-id", "saved-secret")),
        "no sign-in: the keys go on being used"
    );
    sign_in.save(&token("the-token")).unwrap();
    assert_eq!(
        alpaca_credentials_with(&keys, &sign_in, &env),
        Some(AlpacaAuth::token("the-token"))
    );
    assert_eq!(
        alpaca_keys_with(&keys, &env),
        Some(("saved-id".to_owned(), "saved-secret".to_owned())),
        "the keys stay saved for what a token cannot do"
    );
    sign_in.save(&AlpacaSignIn::default()).unwrap();
    assert_eq!(
        alpaca_credentials_with(&keys, &sign_in, &env),
        Some(AlpacaAuth::keys("saved-id", "saved-secret")),
        "signed out: the keys are back"
    );
}

#[test]
fn a_sign_in_alone_is_a_login_and_the_environment_comes_last() {
    let (keys, _, _) = alpaca();
    let (sign_in, _) = sign_in();
    let env = |name: &str| match name {
        ALPACA_KEY_ID_ENV => Some("env-id".to_owned()),
        ALPACA_SECRET_KEY_ENV => Some("env-secret".to_owned()),
        _ => None,
    };
    assert_eq!(
        alpaca_credentials_with(&keys, &sign_in, &env),
        Some(AlpacaAuth::keys("env-id", "env-secret"))
    );
    sign_in.save(&token("the-token")).unwrap();
    assert_eq!(
        alpaca_credentials_with(&keys, &sign_in, &env),
        Some(AlpacaAuth::token("the-token"))
    );
    assert_eq!(
        alpaca_credentials_with(&alpaca().0, &self::sign_in().0, &|_| None),
        None
    );
}

#[test]
fn alpaca_stands_as_saved_when_either_way_of_signing_in_is() {
    let stamp = |configured, revision| KeyStamp {
        configured,
        run: 7,
        revision,
    };
    let stood = |keys, sign_in| alpaca_stamp(keys, sign_in).configured;
    assert_eq!(stood(stamp(None, 0), stamp(None, 0)), None);
    assert_eq!(
        stood(stamp(Some(false), 0), stamp(Some(false), 0)),
        Some(false)
    );
    assert_eq!(stood(stamp(Some(false), 0), stamp(None, 0)), None);
    assert_eq!(
        stood(stamp(Some(true), 0), stamp(Some(false), 0)),
        Some(true)
    );
    assert_eq!(stood(stamp(None, 0), stamp(Some(true), 0)), Some(true));
    assert_eq!(
        alpaca_stamp(stamp(Some(true), 2), stamp(Some(true), 3)).revision,
        5,
        "a change to either is a change"
    );
}

#[test]
fn a_sign_in_printed_for_debugging_does_not_hold_its_token() {
    let printed = format!("{:?} {:#?}", token("s3cr3t-token"), token("s3cr3t-token"));
    assert!(!printed.contains("s3cr3t-token"), "{printed}");
    assert!(printed.contains("data"));
}

#[test]
fn providers_prefer_the_saved_key_and_fall_back_to_the_environment() {
    let (store, _, _) = alpaca();
    let env = |name: &str| match name {
        ALPACA_KEY_ID_ENV => Some(" env-id ".to_owned()),
        ALPACA_SECRET_KEY_ENV => Some("env-secret".to_owned()),
        CMC_API_KEY_ENV => Some("env-cmc".to_owned()),
        _ => None,
    };
    assert_eq!(
        alpaca_keys_with(&store, &env),
        Some(("env-id".to_owned(), "env-secret".to_owned())),
        "nothing saved: the environment"
    );
    store
        .save(&credentials("saved-id", "saved-secret"))
        .unwrap();
    assert_eq!(
        alpaca_keys_with(&store, &env),
        Some(("saved-id".to_owned(), "saved-secret".to_owned()))
    );
    assert_eq!(alpaca_keys_with(&alpaca().0, &|_| None), None);
    let half = |name: &str| (name == ALPACA_KEY_ID_ENV).then(|| "only-id".to_owned());
    assert_eq!(
        alpaca_keys_with(&alpaca().0, &half),
        None,
        "both halves are needed"
    );

    let cmc = ApiKeyStore::with_backend(CMC_KEY, Box::new(MemoryBackend::default()));
    assert_eq!(cmc.saved_or_env(&env).as_deref(), Some("env-cmc"));
    cmc.save("saved-cmc").unwrap();
    assert_eq!(cmc.saved_or_env(&env).as_deref(), Some("saved-cmc"));
    cmc.remove().unwrap();
    assert_eq!(cmc.saved_or_env(&|_| None), None);
    assert_eq!(cmc.saved_or_env(&|_| Some("  ".to_owned())), None);
}

#[test]
fn a_credentials_store_counts_the_saves_that_change_the_key() {
    let (alpaca, _, _) = alpaca();
    let revision = |store: &AlpacaCredentialsStore| store.stamp().revision;
    assert_eq!(revision(&alpaca), 0);
    alpaca.save(&credentials("PK", "S")).unwrap();
    assert_eq!(revision(&alpaca), 1, "saved");
    // Settings autosaves what the form holds, whether or not it was edited.
    alpaca.save(&credentials("PK", "S")).unwrap();
    alpaca.save(&credentials(" PK ", "S\n")).unwrap();
    assert_eq!(revision(&alpaca), 1, "the same key, however it is typed");
    alpaca.save(&credentials("PK2", "S2")).unwrap();
    assert_eq!(revision(&alpaca), 2, "replaced");
    alpaca.save(&credentials("PK", "")).unwrap();
    assert_eq!(
        revision(&alpaca),
        3,
        "incomplete credentials remove the item"
    );
    alpaca.save(&AlpacaCredentials::default()).unwrap();
    assert_eq!(revision(&alpaca), 3, "nothing to remove changes nothing");
    // Looking at it changes nothing.
    let _ = (alpaca.is_configured(), alpaca.credentials());
    assert_eq!(revision(&alpaca), 3);

    let (oanda, _) = oanda();
    oanda.save(&oanda_credentials("001-001", "tok")).unwrap();
    oanda.save(&oanda_credentials("", "")).unwrap();
    assert_eq!(oanda.stamp().revision, 2);
    let practice = OandaCredentials {
        environment: OandaEnvironment::Practice,
        ..oanda_credentials("001-001", "tok")
    };
    oanda.save(&oanda_credentials("001-001", "tok")).unwrap();
    oanda.save(&practice).unwrap();
    assert_eq!(oanda.stamp().revision, 4, "the environment is part of it");
}

#[test]
fn a_save_that_cannot_be_compared_with_what_was_saved_counts() {
    let (alpaca, memory, _) = alpaca();
    memory
        .write(
            ALPACA_SHARED,
            ALPACA_ACCOUNT,
            r#"{"keyID":"PK","secretKey":"S"}"#,
        )
        .unwrap();
    // Nothing was read, so nothing says this is the key that is saved: it may be another.
    alpaca.save(&credentials("PK", "S")).unwrap();
    assert_eq!(alpaca.stamp().revision, 1);
    // Found absent, and removed: nothing changed.
    let (empty, _, _) = self::alpaca();
    assert!(!empty.is_configured());
    empty.save(&AlpacaCredentials::default()).unwrap();
    assert_eq!(empty.stamp().revision, 0);
}

#[test]
fn the_coinmarketcap_store_counts_the_saves_that_change_the_key() {
    let store = ApiKeyStore::with_backend(CMC_KEY, Box::new(MemoryBackend::default()));
    assert_eq!(store.stamp().revision, 0);
    store.save("abc").unwrap();
    assert_eq!(store.stamp().revision, 1, "saved");
    store.save(" abc\n").unwrap();
    assert_eq!(store.stamp().revision, 1, "the same key");
    store.save("def").unwrap();
    assert_eq!(store.stamp().revision, 2, "replaced");
    store.save("   ").unwrap();
    assert_eq!(store.stamp().revision, 3, "an empty key removes it");
    store.remove().unwrap();
    assert_eq!(store.stamp().revision, 3, "nothing to remove");
    let _ = (store.is_configured(), store.api_key());
    assert_eq!(store.stamp().revision, 3, "looking changes nothing");
}

#[test]
fn a_failed_save_is_not_counted() {
    struct Refusing;
    impl KeyBackend for Refusing {
        fn read(&self, _: Scope, _: &str) -> Option<String> {
            None
        }
        fn exists(&self, _: Scope, _: &str) -> bool {
            false
        }
        fn write(&self, _: Scope, _: &str, _: &str) -> Result<(), SecretStoreError> {
            Err(SecretStoreError("locked".into()))
        }
        fn delete(&self, _: Scope, _: &str) -> Result<(), SecretStoreError> {
            Err(SecretStoreError("locked".into()))
        }
    }
    let store = ApiKeyStore::with_backend(CMC_KEY, Box::new(Refusing));
    assert!(store.save("abc").is_err());
    assert!(store.remove().is_err());
    assert_eq!(store.stamp().revision, 0);
    let alpaca = AlpacaCredentialsStore::with_backend(Box::new(Refusing));
    assert!(alpaca.save(&credentials("PK", "S")).is_err());
    assert_eq!(alpaca.stamp().revision, 0);
}

/// Counts every call, whatever it is.
struct Counting(Arc<AtomicU64>);

impl KeyBackend for Counting {
    fn read(&self, _: Scope, _: &str) -> Option<String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        None
    }
    fn exists(&self, _: Scope, _: &str) -> bool {
        self.0.fetch_add(1, Ordering::SeqCst);
        true
    }
    fn write(&self, _: Scope, _: &str, _: &str) -> Result<(), SecretStoreError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn delete(&self, _: Scope, _: &str) -> Result<(), SecretStoreError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

/// What `stamp` answers while `read` waits for the user in the storage, asked from a thread of its
/// own: it must answer.
fn stamp_during_a_read<S: Sync>(
    hold: impl FnOnce(Box<dyn KeyBackend>) -> S,
    read: fn(&S),
    stamp: fn(&S) -> KeyStamp,
) -> Option<KeyStamp> {
    let (backend, gate) = gated(true, false);
    let store = hold(Box::new(backend));
    std::thread::scope(|scope| {
        scope.spawn(|| read(&store));
        gate.wait_until_held();
        let (sender, receiver) = std::sync::mpsc::channel();
        let store = &store;
        scope.spawn(move || {
            let _ = sender.send(stamp(store));
        });
        let answer = receiver
            .recv_timeout(crate::service::work_queue::JOB_DEADLINE)
            .ok();
        gate.release();
        answer
    })
}

#[test]
fn a_frame_reads_a_key_stamp_without_waiting_or_the_keychain() {
    let unknown = KeyStamp {
        configured: None,
        run: key_standing::run(),
        revision: 0,
    };
    assert_eq!(
        stamp_during_a_read(
            OandaCredentialsStore::with_backend,
            |store| {
                store.credentials();
            },
            OandaCredentialsStore::stamp
        ),
        Some(unknown),
        "the credentials store waits for no one"
    );
    assert_eq!(
        stamp_during_a_read(
            |backend| ApiKeyStore::with_backend(CMC_KEY, backend),
            |store| {
                store.api_key();
            },
            ApiKeyStore::stamp
        ),
        Some(unknown),
        "nor does the CoinMarketCap one"
    );
    let calls = Arc::new(AtomicU64::new(0));
    let alpaca = AlpacaCredentialsStore::with_backend(Box::new(Counting(calls.clone())));
    let cmc = ApiKeyStore::with_backend(CMC_KEY, Box::new(Counting(calls.clone())));
    assert_eq!((alpaca.stamp(), cmc.stamp()), (unknown, unknown));
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "and neither asks the backend"
    );
    // Not even once the store has found out: the stamp is the same read.
    alpaca.is_configured();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        alpaca.stamp(),
        KeyStamp {
            configured: Some(true),
            run: key_standing::run(),
            revision: 0
        }
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn a_key_is_unknown_until_a_worker_looks_and_saving_it_makes_it_known() {
    let (store, memory, _) = alpaca();
    memory
        .write(
            ALPACA_SHARED,
            ALPACA_ACCOUNT,
            r#"{"keyID":"PK","secretKey":"S"}"#,
        )
        .unwrap();
    assert_eq!(store.stamp().configured, None);
    assert_eq!(
        KeyHolder::sample(&store),
        KeyStamp {
            configured: Some(true),
            run: key_standing::run(),
            revision: 0
        },
        "found saved, which is no change"
    );
    let (fresh, _, _) = self::alpaca();
    fresh.save(&credentials("PK", "S")).unwrap();
    assert_eq!(fresh.stamp().configured, Some(true), "no look needed");
    let cmc = ApiKeyStore::with_backend(CMC_KEY, Box::new(MemoryBackend::default()));
    assert_eq!(cmc.stamp().configured, None);
    assert_eq!(KeyHolder::sample(&cmc).configured, Some(false));
    assert_eq!(cmc.stamp().configured, Some(false));
}

#[test]
fn a_credentials_item_that_cannot_be_read_is_not_configured() {
    let (store, memory, _) = alpaca();
    memory
        .write(ALPACA_SHARED, ALPACA_ACCOUNT, "not json")
        .unwrap();
    assert_eq!(KeyHolder::sample(&store).configured, Some(true));
    // Reading it finds out it is not a login, and the stamp says so too.
    let _ = store.credentials();
    assert_eq!(store.stamp().configured, Some(false));
    assert_eq!(store.stamp().revision, 0);
}

#[test]
fn the_tiingo_token_is_the_saved_one_else_the_environment_and_apart_from_cmcs() {
    let memory = Arc::new(MemoryBackend::default());
    let reads = Arc::new(AtomicU64::new(0));
    let tiingo =
        ApiKeyStore::with_backend(TIINGO_KEY, Box::new(Shared(memory.clone(), reads.clone())));
    let cmc = ApiKeyStore::with_backend(CMC_KEY, Box::new(Shared(memory, reads)));
    let env = |name: &str| (name == TIINGO_API_KEY_ENV).then(|| " from-env ".to_owned());
    assert_eq!(tiingo.saved_or_env(&env).as_deref(), Some("from-env"));
    tiingo.save(" saved ").unwrap();
    assert_eq!(tiingo.saved_or_env(&env).as_deref(), Some("saved"));
    assert_eq!(cmc.api_key(), None, "a key of its own item");
}

#[test]
fn only_the_providers_that_need_a_key_have_one_to_wait_for() {
    for source in [
        DataSource::Alpaca,
        DataSource::Oanda,
        DataSource::CoinMarketCap,
        DataSource::Tiingo,
        DataSource::Bitpanda,
        DataSource::TwelveData,
    ] {
        assert!(key_stamp(source).is_some(), "{source:?}");
        assert!(
            sample_key(source).is_some_and(|stamp| stamp.configured.is_some()),
            "{source:?}: sampling says whether it is saved"
        );
    }
    for source in DataSource::ALL {
        let needs = matches!(
            source,
            DataSource::Alpaca
                | DataSource::Oanda
                | DataSource::CoinMarketCap
                | DataSource::Tiingo
                | DataSource::Bitpanda
                | DataSource::TwelveData
        );
        assert_eq!(key_stamp(source).is_some(), needs, "{source:?}");
    }
}
