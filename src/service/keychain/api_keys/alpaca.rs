//! Alpaca: the key id and secret the user made there, or the token a sign-in gave. They are two
//! items, and either is a login.

use super::KeyHolder;
use super::credentials::{CredentialPair, CredentialsStore};
use crate::service::keychain::backend::{KeyBackend, Scope, default_backend};
use crate::service::keychain::environment::{Env, non_blank, process_env};
use crate::service::keychain::key_standing::KeyStamp;
use degenview_market::ports::credentials::AlpacaAuth;
use degenview_market_core::DataSource;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

pub(super) const ALPACA_ACCOUNT: &str = "credentials-v1";
pub(super) const ALPACA_SIGN_IN_ACCOUNT: &str = "sign-in-v1";

pub const ALPACA_KEY_ID_ENV: &str = "DEGENVIEW_ALPACA_KEY_ID";
pub const ALPACA_SECRET_KEY_ENV: &str = "DEGENVIEW_ALPACA_SECRET_KEY";

/// The Alpaca key id and secret. The stored item is this struct as JSON (`keyID`, `secretKey`),
/// the shape the Swift app wrote; its `Debug` leaves the secret out.
#[derive(Clone, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct AlpacaCredentials {
    #[serde(rename = "keyID")]
    pub key_id: String,
    #[serde(rename = "secretKey")]
    pub secret_key: String,
}

impl std::fmt::Debug for AlpacaCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AlpacaCredentials")
            .field("key_id", &self.key_id)
            .field("secret_key", &"<redacted>")
            .finish()
    }
}

impl CredentialPair for AlpacaCredentials {
    type Record = Self;

    fn record(&self) -> Self {
        self.clone()
    }

    fn from_record(record: Self) -> Self {
        record
    }

    fn fields(&self) -> (&str, &str) {
        (&self.key_id, &self.secret_key)
    }

    fn trimmed(&self) -> Self {
        Self {
            key_id: self.key_id.trim().to_owned(),
            secret_key: self.secret_key.trim().to_owned(),
        }
    }

    fn from_env(env: &Env<'_>) -> Option<Self> {
        Some(Self {
            key_id: non_blank(env(ALPACA_KEY_ID_ENV))?,
            secret_key: non_blank(env(ALPACA_SECRET_KEY_ENV))?,
        })
    }
}

pub(super) const ALPACA_SHARED: Scope = Scope {
    service: "es.nico.degenview.alpaca",
    shared_group: true,
};
pub(super) const ALPACA_OWN: Scope = Scope {
    service: "es.nico.degenview.alpaca",
    shared_group: false,
};

pub type AlpacaCredentialsStore = CredentialsStore<AlpacaCredentials>;

impl AlpacaCredentialsStore {
    pub fn with_backend(backend: Box<dyn KeyBackend>) -> Self {
        Self::new(backend, ALPACA_SHARED, ALPACA_ACCOUNT, Some(ALPACA_OWN))
    }

    pub fn shared() -> &'static Self {
        STORE.get_or_init(|| Self::with_backend(default_backend()))
    }

    /// The shared store if something has already made it: never makes it, never waits for one
    /// being made (making it opens the Keychain, which a frame must not wait on).
    pub fn shared_if_made() -> Option<&'static Self> {
        STORE.get()
    }
}

static STORE: OnceLock<AlpacaCredentialsStore> = OnceLock::new();

/// What Alpaca's sign-in gave DegenView: the token that stands in for the user's key id and secret,
/// and the scope the user agreed to. The item is this struct as JSON; its `Debug` leaves the token
/// out. It is the user's choice of how Alpaca is signed in to, next to the keys (which stay saved).
#[derive(Clone, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct AlpacaSignIn {
    pub access_token: String,
    #[serde(default)]
    pub scope: String,
}

impl std::fmt::Debug for AlpacaSignIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AlpacaSignIn")
            .field("access_token", &"<redacted>")
            .field("scope", &self.scope)
            .finish()
    }
}

impl CredentialPair for AlpacaSignIn {
    type Record = Self;

    fn record(&self) -> Self {
        self.clone()
    }

    fn from_record(record: Self) -> Self {
        record
    }

    fn fields(&self) -> (&str, &str) {
        (&self.access_token, &self.scope)
    }

    fn trimmed(&self) -> Self {
        Self {
            access_token: self.access_token.trim().to_owned(),
            scope: self.scope.trim().to_owned(),
        }
    }

    /// The token alone: the scope is for the page to show, and an answer without one is a sign-in.
    fn is_configured(&self) -> bool {
        !self.access_token.trim().is_empty()
    }
}

pub type AlpacaSignInStore = CredentialsStore<AlpacaSignIn>;

impl AlpacaSignInStore {
    pub fn with_backend(backend: Box<dyn KeyBackend>) -> Self {
        Self::new(backend, ALPACA_SHARED, ALPACA_SIGN_IN_ACCOUNT, None)
    }

    pub fn shared() -> &'static Self {
        SIGN_IN_STORE.get_or_init(|| Self::with_backend(default_backend()))
    }

    /// Like [`AlpacaCredentialsStore::shared_if_made`].
    pub fn shared_if_made() -> Option<&'static Self> {
        SIGN_IN_STORE.get()
    }
}

static SIGN_IN_STORE: OnceLock<AlpacaSignInStore> = OnceLock::new();

/// How Alpaca's two ways of signing in stand together: a login is saved when either is, and a
/// change to either is a change.
pub(super) fn alpaca_stamp(keys: KeyStamp, sign_in: KeyStamp) -> KeyStamp {
    KeyStamp {
        configured: match (keys.configured, sign_in.configured) {
            (Some(true), _) | (_, Some(true)) => Some(true),
            (Some(false), Some(false)) => Some(false),
            _ => None,
        },
        run: keys.run,
        revision: keys.revision + sign_in.revision,
    }
}

/// Alpaca's keys and its sign-in, asked about as the one login a request needs.
pub(super) struct AlpacaLogin;

impl KeyHolder for AlpacaLogin {
    fn stamp(&self) -> KeyStamp {
        alpaca_stamp(
            AlpacaCredentialsStore::shared().stamp(),
            AlpacaSignInStore::shared().stamp(),
        )
    }

    fn sample(&self) -> KeyStamp {
        alpaca_stamp(
            KeyHolder::sample(AlpacaCredentialsStore::shared()),
            KeyHolder::sample(AlpacaSignInStore::shared()),
        )
    }

    fn is_in(&self, env: &Env<'_>) -> bool {
        // A sign-in has no variables of its own.
        AlpacaCredentials::from_env(env).is_some()
    }
}

/// The source a stock shortcut (a popular row, a starter tile, a typed US exchange) opens on: Alpaca once its keys
/// or its sign-in are known to be saved, else Yahoo, which needs none. Atomics only and never makes
/// a store, so a frame may ask; a login the app has not looked at yet counts as not saved.
pub fn stock_source() -> DataSource {
    // The stores are not made here: a first frame that made them would wait on the Keychain.
    if AlpacaCredentialsStore::shared_if_made()
        .is_some_and(|store| store.stamp().configured == Some(true))
        || AlpacaSignInStore::shared_if_made()
            .is_some_and(|store| store.stamp().configured == Some(true))
    {
        DataSource::Alpaca
    } else {
        DataSource::Yahoo
    }
}

/// [`stock_source`] for a caller that may wait: looks for the keys if nothing has yet, so a
/// script that names a US exchange right after launch is not sent past saved keys. Not from a
/// frame.
pub fn stock_source_looked_up() -> DataSource {
    if alpaca_configured() {
        DataSource::Alpaca
    } else {
        DataSource::Yahoo
    }
}

/// Whether an Alpaca login is saved (keys or sign-in), for anything that only needs to know (a
/// chart picker, the MCP server). The first answer reads the Keychain items' attributes, never
/// their secrets, so it never prompts; the stores keep it, so asking again costs nothing.
pub fn alpaca_configured() -> bool {
    AlpacaCredentialsStore::shared().is_configured() || AlpacaSignInStore::shared().is_configured()
}

/// The Alpaca key id and secret the user saved in Settings, else the environment's. Only the
/// keys: what cannot sign in with a token (the fundamentals service) asks for these. Reads the
/// saved secret only when one exists, so a user who never configured it is not prompted.
pub fn alpaca_keys_with(store: &AlpacaCredentialsStore, env: &Env<'_>) -> Option<(String, String)> {
    store
        .saved_or_env(env)
        .map(|saved| (saved.key_id, saved.secret_key))
}

/// What signs a request to Alpaca: the user's sign-in if they made one (the keys stay saved and
/// come back when they sign out), else their saved keys, else the environment's. The token is
/// read only when one is saved, so nobody who never signed in is prompted.
pub fn alpaca_credentials_with(
    keys: &AlpacaCredentialsStore,
    sign_in: &AlpacaSignInStore,
    env: &Env<'_>,
) -> Option<AlpacaAuth> {
    if sign_in.is_configured() {
        let saved = sign_in.credentials();
        if saved.is_configured() {
            return Some(AlpacaAuth::token(&saved.access_token));
        }
    }
    alpaca_keys_with(keys, env).map(|(key_id, secret)| AlpacaAuth::keys(&key_id, &secret))
}

pub fn alpaca_credentials() -> Option<AlpacaAuth> {
    alpaca_credentials_with(
        AlpacaCredentialsStore::shared(),
        AlpacaSignInStore::shared(),
        &process_env,
    )
}

/// [`alpaca_keys_with`] over the app's store and process environment.
pub fn alpaca_keys() -> Option<(String, String)> {
    alpaca_keys_with(AlpacaCredentialsStore::shared(), &process_env)
}
