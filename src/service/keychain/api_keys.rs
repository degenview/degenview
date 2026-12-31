//! API keys for the data providers that need one: Alpaca (key id + secret), Oanda (account id +
//! access token), and CoinMarketCap and Tiingo (one key each, [`ApiKeyStore`]). Ports of `AlpacaCredentialsStore` and
//! `CoinMarketCapCredentialStore`, on the same Security-framework layer as the webhook secrets.
//!
//! Reading a key can raise a Keychain prompt, so `is_configured` asks only for the item's
//! attributes and the secret is read lazily on the first request that needs it. Under
//! `keychain::webhook_secrets::is_disabled` (tests, `DEGENVIEW_NO_KEYCHAIN=1`) nothing touches
//! the Keychain: keys live in memory for the session.

use crate::service::keychain::key_standing::{KeyStamp, KeyStanding};
use crate::service::keychain::webhook_secrets::{Scope, is_disabled, platform};
use crate::service::webhook::delivery::SecretStoreError;
use degenview_market::ports::credentials::AlpacaAuth;
use degenview_market_core::DataSource;
use degenview_market_core::lock::lock;
use degenview_market_core::market::oanda::{OandaCredentials, OandaEnvironment};
use serde::{Deserialize, Serialize};
use std::sync::{Mutex, OnceLock};

const ALPACA_SERVICE: &str = "es.nico.degenview.alpaca";
const ALPACA_ACCOUNT: &str = "credentials-v1";
const ALPACA_SIGN_IN_ACCOUNT: &str = "sign-in-v1";
const OANDA_SERVICE: &str = "es.nico.degenview.oanda";
const OANDA_ACCOUNT: &str = "credentials-v1";
const CMC_SERVICE: &str = "es.nico.degenview.coinmarketcap";
const TIINGO_SERVICE: &str = "es.nico.degenview.tiingo";
const BITPANDA_SERVICE: &str = "es.nico.degenview.bitpanda-data";
const TWELVEDATA_SERVICE: &str = "es.nico.degenview.twelvedata";
/// The account every single-key item is saved under.
const API_KEY_ACCOUNT: &str = "api-key-v1";

// MARK: Backend

/// Where the items actually live. The Keychain in the app; memory in tests.
pub trait KeyBackend: Send + Sync {
    fn read(&self, scope: Scope, account: &str) -> Option<String>;
    fn exists(&self, scope: Scope, account: &str) -> bool;
    fn write(&self, scope: Scope, account: &str, value: &str) -> Result<(), SecretStoreError>;
    /// Removes the item. An item that is not there counts as removed; any other failure is an error:
    /// a secret that could not be removed is still stored.
    fn delete(&self, scope: Scope, account: &str) -> Result<(), SecretStoreError>;
}

pub struct KeychainBackend;

impl KeyBackend for KeychainBackend {
    fn read(&self, scope: Scope, account: &str) -> Option<String> {
        platform::read(scope, account)
    }
    fn exists(&self, scope: Scope, account: &str) -> bool {
        platform::exists(scope, account)
    }
    fn write(&self, scope: Scope, account: &str, value: &str) -> Result<(), SecretStoreError> {
        platform::write(scope, account, value)
    }
    fn delete(&self, scope: Scope, account: &str) -> Result<(), SecretStoreError> {
        platform::delete(scope, account)
    }
}

#[derive(Default)]
pub struct MemoryBackend {
    items: Mutex<std::collections::HashMap<(String, bool, String), String>>,
}

impl MemoryBackend {
    fn key(scope: Scope, account: &str) -> (String, bool, String) {
        (
            scope.service.to_owned(),
            scope.shared_group,
            account.to_owned(),
        )
    }
}

impl KeyBackend for MemoryBackend {
    fn read(&self, scope: Scope, account: &str) -> Option<String> {
        self.items
            .lock()
            .ok()?
            .get(&Self::key(scope, account))
            .cloned()
    }
    fn exists(&self, scope: Scope, account: &str) -> bool {
        self.read(scope, account).is_some()
    }
    fn write(&self, scope: Scope, account: &str, value: &str) -> Result<(), SecretStoreError> {
        if let Ok(mut items) = self.items.lock() {
            items.insert(Self::key(scope, account), value.to_owned());
        }
        Ok(())
    }
    fn delete(&self, scope: Scope, account: &str) -> Result<(), SecretStoreError> {
        if let Ok(mut items) = self.items.lock() {
            items.remove(&Self::key(scope, account));
        }
        Ok(())
    }
}

pub(crate) fn default_backend() -> Box<dyn KeyBackend> {
    if is_disabled() {
        Box::new(MemoryBackend::default())
    } else {
        Box::new(KeychainBackend)
    }
}

// MARK: Alpaca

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
}

const ALPACA_SHARED: Scope = Scope {
    service: ALPACA_SERVICE,
    shared_group: true,
};
const ALPACA_OWN: Scope = Scope {
    service: ALPACA_SERVICE,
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

// MARK: Oanda

/// The Oanda item as the Keychain holds it: the shape older versions saved, which a login
/// decodes from and encodes to without the model knowing it.
#[derive(Deserialize, Serialize)]
pub struct OandaRecord {
    #[serde(rename = "accountId")]
    account_id: String,
    #[serde(rename = "accessToken")]
    access_token: String,
    /// Items saved before the choice existed were all sent to the live API.
    #[serde(default)]
    environment: OandaEnvironment,
}

impl CredentialPair for OandaCredentials {
    type Record = OandaRecord;

    fn record(&self) -> OandaRecord {
        OandaRecord {
            account_id: self.account_id.clone(),
            access_token: self.access_token.clone(),
            environment: self.environment,
        }
    }

    fn from_record(record: OandaRecord) -> Self {
        Self {
            account_id: record.account_id,
            access_token: record.access_token,
            environment: record.environment,
        }
    }

    fn fields(&self) -> (&str, &str) {
        (&self.account_id, &self.access_token)
    }

    fn trimmed(&self) -> Self {
        OandaCredentials::trimmed(self)
    }
}

const OANDA_SHARED: Scope = Scope {
    service: OANDA_SERVICE,
    shared_group: true,
};

pub type OandaCredentialsStore = CredentialsStore<OandaCredentials>;

impl OandaCredentialsStore {
    pub fn with_backend(backend: Box<dyn KeyBackend>) -> Self {
        Self::new(backend, OANDA_SHARED, OANDA_ACCOUNT, None)
    }

    pub fn shared() -> &'static Self {
        static STORE: OnceLock<OandaCredentialsStore> = OnceLock::new();
        STORE.get_or_init(|| Self::with_backend(default_backend()))
    }
}

/// Two fields saved together as one Keychain item.
pub trait CredentialPair: Clone + Default + PartialEq {
    /// The item as stored, JSON in the Keychain: its shape belongs to the keychain, not to the
    /// type the rest of the app holds.
    type Record: Serialize + serde::de::DeserializeOwned;

    fn record(&self) -> Self::Record;
    fn from_record(record: Self::Record) -> Self;
    fn fields(&self) -> (&str, &str);
    fn trimmed(&self) -> Self;

    fn is_configured(&self) -> bool {
        let (first, second) = self.fields();
        !first.trim().is_empty() && !second.trim().is_empty()
    }
}

#[derive(Default)]
struct CredentialsCache<C> {
    credentials: Option<C>,
    exists: Option<bool>,
}

pub struct CredentialsStore<C> {
    backend: Box<dyn KeyBackend>,
    scope: Scope,
    account: &'static str,
    legacy: Option<Scope>,
    cache: Mutex<CredentialsCache<C>>,
    /// Whether a key is saved and how often it changed, for a frame to read without the lock.
    standing: KeyStanding,
}

impl<C: CredentialPair> CredentialsStore<C> {
    fn new(
        backend: Box<dyn KeyBackend>,
        scope: Scope,
        account: &'static str,
        legacy: Option<Scope>,
    ) -> Self {
        Self {
            backend,
            scope,
            account,
            legacy,
            cache: Mutex::default(),
            standing: KeyStanding::default(),
        }
    }

    /// Whether credentials are saved, if known, and how many times they changed in this run.
    /// Takes no lock and calls no backend, so a frame may ask; [`Self::is_configured`] is what
    /// finds out.
    pub fn stamp(&self) -> KeyStamp {
        self.standing.stamp()
    }

    /// Reads the saved credentials once. The first read may prompt for Keychain access.
    pub fn credentials(&self) -> C {
        let mut cache = lock(&self.cache);
        if let Some(credentials) = &cache.credentials {
            return credentials.clone();
        }
        let credentials = self
            .backend
            .read(self.scope, self.account)
            .map(|text| {
                serde_json::from_str::<C::Record>(&text)
                    .ok()
                    .map(C::from_record)
            })
            .unwrap_or_else(|| self.read_legacy())
            .unwrap_or_default();
        self.standing.observed(credentials.is_configured());
        cache.credentials = Some(credentials.clone());
        credentials
    }

    fn read_legacy(&self) -> Option<C> {
        let text = self.backend.read(self.legacy?, self.account)?;
        let credentials = C::from_record(serde_json::from_str(&text).ok()?);
        let _ = self.backend.write(self.scope, self.account, &text);
        Some(credentials)
    }

    /// Checks the item's attributes without prompting for Keychain access.
    pub fn is_configured(&self) -> bool {
        let mut cache = lock(&self.cache);
        if let Some(credentials) = &cache.credentials {
            return credentials.is_configured();
        }
        if let Some(exists) = cache.exists {
            return exists;
        }
        let exists = self.backend.exists(self.scope, self.account)
            || self
                .legacy
                .is_some_and(|scope| self.backend.exists(scope, self.account));
        cache.exists = Some(exists);
        self.standing.observed(exists);
        exists
    }

    /// Saves trimmed credentials. Incomplete credentials remove the saved item. Saving what is
    /// saved already is not a change to the key.
    pub fn save(&self, credentials: &C) -> Result<(), SecretStoreError> {
        let normalized = credentials.trimmed();
        let mut cache = lock(&self.cache);
        let saved = normalized.is_configured().then_some(&normalized);
        let before = match (&cache.credentials, cache.exists) {
            (Some(known), _) => Some(known.is_configured().then_some(known)),
            (None, Some(false)) => Some(None),
            (None, Some(true) | None) => None,
        };
        let changed = before != Some(saved);
        if normalized.is_configured() {
            let text = serde_json::to_string(&normalized.record())
                .map_err(|error| SecretStoreError(error.to_string()))?;
            self.backend.write(self.scope, self.account, &text)?;
        } else {
            let current = self.backend.delete(self.scope, self.account);
            let legacy = self
                .legacy
                .map_or(Ok(()), |scope| self.backend.delete(scope, self.account));
            current.and(legacy)?;
        }
        self.standing.written(normalized.is_configured(), changed);
        cache.credentials = Some(normalized);
        cache.exists = None;
        Ok(())
    }
}

// MARK: Single keys

/// The Keychain item a provider's one key is saved in.
#[derive(Clone, Copy, Debug)]
pub struct ApiKeyItem(Scope);

/// CoinMarketCap's API key.
pub const CMC_KEY: ApiKeyItem = ApiKeyItem(Scope {
    service: CMC_SERVICE,
    shared_group: false,
});

/// Bitpanda Fusion's key for market data, apart from the one a broker connection trades with.
pub const BITPANDA_KEY: ApiKeyItem = ApiKeyItem(Scope {
    service: BITPANDA_SERVICE,
    shared_group: false,
});

/// Twelve Data's API key.
pub const TWELVEDATA_KEY: ApiKeyItem = ApiKeyItem(Scope {
    service: TWELVEDATA_SERVICE,
    shared_group: false,
});

/// Tiingo's API token.
pub const TIINGO_KEY: ApiKeyItem = ApiKeyItem(Scope {
    service: TIINGO_SERVICE,
    shared_group: false,
});

#[derive(Default)]
struct KeyCache {
    loaded: bool,
    key: Option<String>,
    exists: Option<bool>,
}

/// A provider's one API key (CoinMarketCap, Tiingo, Bitpanda, Twelve Data).
pub struct ApiKeyStore {
    item: ApiKeyItem,
    backend: Box<dyn KeyBackend>,
    cache: Mutex<KeyCache>,
    /// Whether a key is saved and how often it changed, like [`CredentialsStore::stamp`].
    standing: KeyStanding,
}

impl ApiKeyStore {
    pub fn with_backend(item: ApiKeyItem, backend: Box<dyn KeyBackend>) -> Self {
        Self {
            item,
            backend,
            cache: Mutex::new(KeyCache::default()),
            standing: KeyStanding::default(),
        }
    }

    /// Whether the key is saved, if known, and how many times it changed in this run. Takes no
    /// lock and calls no backend, so a frame may ask; [`Self::is_configured`] is what finds out.
    pub fn stamp(&self) -> KeyStamp {
        self.standing.stamp()
    }

    /// CoinMarketCap's key, as the app saves it.
    pub fn cmc() -> &'static Self {
        static STORE: OnceLock<ApiKeyStore> = OnceLock::new();
        STORE.get_or_init(|| Self::with_backend(CMC_KEY, default_backend()))
    }

    /// Bitpanda's key, as the app saves it.
    pub fn bitpanda() -> &'static Self {
        static STORE: OnceLock<ApiKeyStore> = OnceLock::new();
        STORE.get_or_init(|| Self::with_backend(BITPANDA_KEY, default_backend()))
    }

    /// Twelve Data's key, as the app saves it.
    pub fn twelvedata() -> &'static Self {
        static STORE: OnceLock<ApiKeyStore> = OnceLock::new();
        STORE.get_or_init(|| Self::with_backend(TWELVEDATA_KEY, default_backend()))
    }

    /// Tiingo's token, as the app saves it.
    pub fn tiingo() -> &'static Self {
        static STORE: OnceLock<ApiKeyStore> = OnceLock::new();
        STORE.get_or_init(|| Self::with_backend(TIINGO_KEY, default_backend()))
    }

    /// The saved key. The first read may prompt for Keychain access.
    pub fn api_key(&self) -> Option<String> {
        let mut cache = lock(&self.cache);
        if !cache.loaded {
            cache.loaded = true;
            cache.key = self
                .backend
                .read(self.item.0, API_KEY_ACCOUNT)
                .filter(|key| !key.is_empty());
            self.standing.observed(cache.key.is_some());
        }
        cache.key.clone()
    }

    /// Whether a key is saved, without reading it (so without a prompt).
    pub fn is_configured(&self) -> bool {
        let mut cache = lock(&self.cache);
        if cache.loaded {
            return cache.key.is_some();
        }
        if let Some(exists) = cache.exists {
            return exists;
        }
        let found = self.backend.exists(self.item.0, API_KEY_ACCOUNT);
        cache.exists = Some(found);
        self.standing.observed(found);
        found
    }

    /// Saves the trimmed key; an empty one removes it.
    pub fn save(&self, key: &str) -> Result<(), SecretStoreError> {
        let value = key.trim();
        self.replace((!value.is_empty()).then_some(value))
    }

    pub fn remove(&self) -> Result<(), SecretStoreError> {
        self.replace(None)
    }

    /// Makes `key` the saved one (none removes it). Saving what is saved already is not a change
    /// to the key.
    fn replace(&self, key: Option<&str>) -> Result<(), SecretStoreError> {
        let mut cache = lock(&self.cache);
        let before = match (cache.loaded, cache.exists) {
            (true, _) => Some(cache.key.as_deref()),
            (false, Some(false)) => Some(None),
            (false, Some(true) | None) => None,
        };
        let changed = before != Some(key);
        match key {
            Some(key) => self.backend.write(self.item.0, API_KEY_ACCOUNT, key)?,
            None => self.backend.delete(self.item.0, API_KEY_ACCOUNT)?,
        }
        *cache = KeyCache {
            loaded: true,
            key: key.map(str::to_owned),
            exists: None,
        };
        self.standing.written(key.is_some(), changed);
        Ok(())
    }
}

// MARK: Lookup for the providers

/// Environment names, kept as a developer convenience when nothing is saved in the app.
pub const ALPACA_KEY_ID_ENV: &str = "DEGENVIEW_ALPACA_KEY_ID";
pub const ALPACA_SECRET_KEY_ENV: &str = "DEGENVIEW_ALPACA_SECRET_KEY";
pub const OANDA_ACCOUNT_ID_ENV: &str = "DEGENVIEW_OANDA_ACCOUNT_ID";
pub const OANDA_ACCESS_TOKEN_ENV: &str = "DEGENVIEW_OANDA_ACCESS_TOKEN";
/// `live` (the default) or `practice`.
pub const OANDA_ENVIRONMENT_ENV: &str = "DEGENVIEW_OANDA_ENVIRONMENT";
pub const CMC_API_KEY_ENV: &str = "DEGENVIEW_CMC_API_KEY";
pub const TIINGO_API_KEY_ENV: &str = "DEGENVIEW_TIINGO_API_KEY";
pub const BITPANDA_API_KEY_ENV: &str = "DEGENVIEW_BITPANDA_API_KEY";
pub const TWELVEDATA_API_KEY_ENV: &str = "DEGENVIEW_TWELVEDATA_API_KEY";

fn non_empty(value: Option<String>) -> Option<String> {
    value
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

/// A store of the key a source needs, as the portfolio's history asks after it.
trait KeyHolder {
    /// What is known without asking anyone: see [`CredentialsStore::stamp`].
    fn stamp(&self) -> KeyStamp;
    /// Finds out whether a key is saved (the item's attributes, never the secret, so no prompt)
    /// and says how it stands. May block on the Keychain.
    fn sample(&self) -> KeyStamp;
}

impl<C: CredentialPair> KeyHolder for CredentialsStore<C> {
    fn stamp(&self) -> KeyStamp {
        CredentialsStore::stamp(self)
    }

    fn sample(&self) -> KeyStamp {
        self.is_configured();
        CredentialsStore::stamp(self)
    }
}

impl KeyHolder for ApiKeyStore {
    fn stamp(&self) -> KeyStamp {
        ApiKeyStore::stamp(self)
    }

    fn sample(&self) -> KeyStamp {
        self.is_configured();
        ApiKeyStore::stamp(self)
    }
}

/// How Alpaca's two ways of signing in stand together: a login is saved when either is, and a
/// change to either is a change.
fn alpaca_stamp(keys: KeyStamp, sign_in: KeyStamp) -> KeyStamp {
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
struct AlpacaLogin;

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
}

/// The store of the key `source` needs, or `None` for a source that needs none.
fn holder(source: DataSource) -> Option<&'static dyn KeyHolder> {
    match source {
        DataSource::Alpaca => Some(&AlpacaLogin),
        DataSource::Oanda => Some(OandaCredentialsStore::shared()),
        DataSource::CoinMarketCap => Some(ApiKeyStore::cmc()),
        DataSource::Tiingo => Some(ApiKeyStore::tiingo()),
        DataSource::Bitpanda => Some(ApiKeyStore::bitpanda()),
        DataSource::TwelveData => Some(ApiKeyStore::twelvedata()),
        _ => None,
    }
}

/// The process environment, as every key lookup of the app reads it. A test that holds the shared
/// stores sees none of the developer's own keys, so it says what is set up; a live test, which
/// holds nothing, signs with them.
pub fn process_env(name: &str) -> Option<String> {
    #[cfg(test)]
    if super::shared_stores::held() {
        return None;
    }
    std::env::var(name).ok()
}

/// How the key `source` needs stands as far as the app knows, or `None` for a source that needs
/// none. Reads atomics only: no lock, no Keychain, so a frame may call it. `configured` is unknown
/// until a worker has [`sample_key`]d it or the key was used or saved.
pub fn key_stamp(source: DataSource) -> Option<KeyStamp> {
    Some(holder(source)?.stamp())
}

/// Like [`key_stamp`], but finds out whether the key is saved first. Reads the item's attributes,
/// never the secret, so it never prompts; it can block on the Keychain, so never from a frame.
pub fn sample_key(source: DataSource) -> Option<KeyStamp> {
    Some(holder(source)?.sample())
}

/// The source a stock shortcut (a popular row, a starter tile, a typed US exchange) opens on:
/// Alpaca once a login for it is known ([`alpaca_known_with`]), else Yahoo, which needs none.
/// Never makes a store, so a frame may ask.
pub fn stock_source() -> DataSource {
    // The stores are not made here: a first frame that made them would wait on the Keychain.
    if alpaca_known_with(
        AlpacaCredentialsStore::shared_if_made(),
        AlpacaSignInStore::shared_if_made(),
        &process_env,
    ) {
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

/// Whether [`alpaca_credentials`] has a login to give: a saved sign-in, saved keys or the
/// environment's. For a worker that only needs to know (the MCP server, a script's symbols); a
/// frame asks [`alpaca_known_missing`] or [`stock_source`]. The first answer reads the Keychain
/// items' attributes, never their secrets, so it never prompts; the stores keep it, so asking
/// again costs nothing. Whether a login is *saved*, which Settings shows and can remove, is a
/// question for the stores.
pub fn alpaca_configured() -> bool {
    alpaca_configured_with(
        AlpacaCredentialsStore::shared(),
        AlpacaSignInStore::shared(),
        &process_env,
    )
}

/// [`alpaca_configured`] over the given stores and environment.
fn alpaca_configured_with(
    keys: &AlpacaCredentialsStore,
    sign_in: &AlpacaSignInStore,
    env: &dyn Fn(&str) -> Option<String>,
) -> bool {
    sign_in.is_configured() || keys.is_configured() || alpaca_from_env(env).is_some()
}

/// [`alpaca_configured`] as far as the app knows without asking the Keychain: atomics and the
/// environment, so a frame may ask. A store that is not made yet, or has not looked yet, counts as
/// holding nothing.
pub fn alpaca_known_with(
    keys: Option<&AlpacaCredentialsStore>,
    sign_in: Option<&AlpacaSignInStore>,
    env: &dyn Fn(&str) -> Option<String>,
) -> bool {
    let is_saved = |stamp: KeyStamp| stamp.configured == Some(true);
    sign_in.is_some_and(|store| is_saved(store.stamp()))
        || keys.is_some_and(|store| is_saved(store.stamp()))
        || alpaca_from_env(env).is_some()
}

/// Whether it is known that there is no Alpaca login: both stores have looked and found nothing,
/// and the environment has none. Asks the Keychain nothing, so a frame may ask; while nothing has
/// looked it is `false`, and the first request, on its worker, finds out.
pub fn alpaca_known_missing() -> bool {
    alpaca_known_missing_with(
        AlpacaCredentialsStore::shared_if_made(),
        AlpacaSignInStore::shared_if_made(),
        &process_env,
    )
}

fn alpaca_known_missing_with(
    keys: Option<&AlpacaCredentialsStore>,
    sign_in: Option<&AlpacaSignInStore>,
    env: &dyn Fn(&str) -> Option<String>,
) -> bool {
    let is_absent = |stamp: KeyStamp| stamp.configured == Some(false);
    keys.is_some_and(|store| is_absent(store.stamp()))
        && sign_in.is_some_and(|store| is_absent(store.stamp()))
        && alpaca_from_env(env).is_none()
}

/// The Alpaca key id and secret the user saved in Settings, else the environment's. Only the
/// keys: what cannot sign in with a token (the fundamentals service) asks for these. Reads the
/// saved secret only when one exists, so a user who never configured it is not prompted.
pub fn alpaca_keys_with(
    store: &AlpacaCredentialsStore,
    env: &dyn Fn(&str) -> Option<String>,
) -> Option<(String, String)> {
    if store.is_configured() {
        let saved = store.credentials();
        if saved.is_configured() {
            return Some((saved.key_id, saved.secret_key));
        }
    }
    alpaca_from_env(env)
}

/// What signs a request to Alpaca: the user's sign-in if they made one (the keys stay saved and
/// come back when they sign out), else their saved keys, else the environment's. The token is
/// read only when one is saved, so nobody who never signed in is prompted.
pub fn alpaca_credentials_with(
    keys: &AlpacaCredentialsStore,
    sign_in: &AlpacaSignInStore,
    env: &dyn Fn(&str) -> Option<String>,
) -> Option<AlpacaAuth> {
    if sign_in.is_configured() {
        let saved = sign_in.credentials();
        if saved.is_configured() {
            return Some(AlpacaAuth::token(&saved.access_token));
        }
    }
    alpaca_keys_with(keys, env).map(|(key_id, secret)| AlpacaAuth::keys(&key_id, &secret))
}

/// The Alpaca login the environment holds: both halves, or nothing.
fn alpaca_from_env(env: &dyn Fn(&str) -> Option<String>) -> Option<(String, String)> {
    Some((
        non_empty(env(ALPACA_KEY_ID_ENV))?,
        non_empty(env(ALPACA_SECRET_KEY_ENV))?,
    ))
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

/// Whether [`oanda_credentials`] has a login to give, saved or the environment's. Like
/// [`alpaca_configured`]: attributes only, never a prompt.
pub fn oanda_configured() -> bool {
    OandaCredentialsStore::shared().is_configured() || from_environment(DataSource::Oanda)
}

/// Whether a Tiingo token is saved or in the environment, without reading the saved one.
pub fn tiingo_configured() -> bool {
    ApiKeyStore::tiingo().is_configured() || from_environment(DataSource::Tiingo)
}

/// Whether a Twelve Data key is saved or in the environment, without reading the saved one.
pub fn twelvedata_configured() -> bool {
    ApiKeyStore::twelvedata().is_configured() || from_environment(DataSource::TwelveData)
}

/// The Oanda login to send: what the user saved in Settings, else the environment.
pub fn oanda_credentials_with(
    store: &OandaCredentialsStore,
    env: &dyn Fn(&str) -> Option<String>,
) -> Option<OandaCredentials> {
    if store.is_configured() {
        let saved = store.credentials();
        if saved.is_configured() {
            return Some(saved);
        }
    }
    oanda_from_env(env)
}

/// The Oanda login the environment holds: account and token, on a host it names correctly (a
/// misspelt environment is refused rather than sent to the live host).
fn oanda_from_env(env: &dyn Fn(&str) -> Option<String>) -> Option<OandaCredentials> {
    Some(OandaCredentials {
        account_id: non_empty(env(OANDA_ACCOUNT_ID_ENV))?,
        access_token: non_empty(env(OANDA_ACCESS_TOKEN_ENV))?,
        environment: match non_empty(env(OANDA_ENVIRONMENT_ENV)) {
            Some(name) => OandaEnvironment::parse(&name)?,
            None => OandaEnvironment::default(),
        },
    })
}

pub fn oanda_credentials() -> Option<OandaCredentials> {
    oanda_credentials_with(OandaCredentialsStore::shared(), &process_env)
}

/// The CoinMarketCap key to send: the saved one, else the environment.
pub fn cmc_api_key_with(
    store: &ApiKeyStore,
    env: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    saved_or_env(store, env, CMC_API_KEY_ENV)
}

/// The Bitpanda key to send: the saved one, else the environment.
pub fn bitpanda_api_key_with(
    store: &ApiKeyStore,
    env: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    saved_or_env(store, env, BITPANDA_API_KEY_ENV)
}

pub fn bitpanda_api_key() -> Option<String> {
    bitpanda_api_key_with(ApiKeyStore::bitpanda(), &process_env)
}

/// The Twelve Data key to send: the saved one, else the environment.
pub fn twelvedata_api_key_with(
    store: &ApiKeyStore,
    env: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    saved_or_env(store, env, TWELVEDATA_API_KEY_ENV)
}

pub fn twelvedata_api_key() -> Option<String> {
    twelvedata_api_key_with(ApiKeyStore::twelvedata(), &process_env)
}

/// The Tiingo token to send: the saved one, else the environment.
pub fn tiingo_api_key_with(
    store: &ApiKeyStore,
    env: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    saved_or_env(store, env, TIINGO_API_KEY_ENV)
}

pub fn tiingo_api_key() -> Option<String> {
    tiingo_api_key_with(ApiKeyStore::tiingo(), &process_env)
}

/// Whether the environment alone gives `source` a complete credential, the way the providers'
/// fallback reads it. The saved keys are not asked, so the setup assistant can tell a key that
/// was supplied from outside the app from one the user typed in.
pub fn from_environment(source: DataSource) -> bool {
    from_environment_with(source, &process_env)
}

fn from_environment_with(source: DataSource, env: &dyn Fn(&str) -> Option<String>) -> bool {
    match source {
        DataSource::Alpaca => alpaca_from_env(env).is_some(),
        DataSource::Oanda => oanda_from_env(env).is_some(),
        DataSource::CoinMarketCap => non_empty(env(CMC_API_KEY_ENV)).is_some(),
        DataSource::Tiingo => non_empty(env(TIINGO_API_KEY_ENV)).is_some(),
        DataSource::Bitpanda => non_empty(env(BITPANDA_API_KEY_ENV)).is_some(),
        DataSource::TwelveData => non_empty(env(TWELVEDATA_API_KEY_ENV)).is_some(),
        _ => false,
    }
}

/// The key `store` holds, else the one the environment variable `name` holds.
fn saved_or_env(
    store: &ApiKeyStore,
    env: &dyn Fn(&str) -> Option<String>,
    name: &str,
) -> Option<String> {
    if store.is_configured()
        && let Some(key) = non_empty(store.api_key())
    {
        return Some(key);
    }
    non_empty(env(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::keychain::key_standing;
    use crate::service::keychain::shared_stores::SharedStores;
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
            memory.read(CMC_KEY.0, API_KEY_ACCOUNT).as_deref(),
            Some("abc-123")
        );
        store.save("   ").unwrap();
        assert_eq!(store.api_key(), None, "an empty key removes it");
        assert!(!store.is_configured());
        assert!(!memory.exists(CMC_KEY.0, API_KEY_ACCOUNT));
    }

    #[test]
    fn a_new_coinmarketcap_store_answers_without_reading_the_key() {
        let memory = Arc::new(MemoryBackend::default());
        memory.write(CMC_KEY.0, API_KEY_ACCOUNT, "stored").unwrap();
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
        let check =
            |source, env: &dyn Fn(&str) -> Option<String>| from_environment_with(source, env);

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
    fn alpaca_is_configured_exactly_when_there_is_a_login_to_sign_with() {
        let environments = [
            (None, None),
            (Some("env-id"), None),
            (None, Some("env-secret")),
            (Some("env-id"), Some("  ")),
            (Some(""), Some("env-secret")),
            (Some(" env-id "), Some("env-secret")),
        ];
        for (id, secret) in environments {
            let env = move |name: &str| match name {
                ALPACA_KEY_ID_ENV => id.map(str::to_owned),
                ALPACA_SECRET_KEY_ENV => secret.map(str::to_owned),
                _ => None,
            };
            for (has_keys, has_sign_in) in
                [(false, false), (true, false), (false, true), (true, true)]
            {
                let ((keys, keys_memory, _), (sign_in, sign_in_memory)) = (alpaca(), sign_in());
                if has_keys {
                    keys.save(&credentials("saved-id", "saved-secret")).unwrap();
                }
                if has_sign_in {
                    sign_in.save(&token("the-token")).unwrap();
                }
                let case = format!("{id:?} {secret:?}, keys {has_keys}, sign-in {has_sign_in}");
                let has_login = alpaca_credentials_with(&keys, &sign_in, &env).is_some();
                assert_eq!(
                    alpaca_configured_with(&keys, &sign_in, &env),
                    has_login,
                    "{case}"
                );
                assert_eq!(
                    alpaca_known_with(Some(&keys), Some(&sign_in), &env),
                    has_login,
                    "{case}"
                );

                // The next run of the app: nothing has looked at what is saved.
                let reads = Arc::new(AtomicU64::new(0));
                let keys = AlpacaCredentialsStore::with_backend(Box::new(Shared(
                    keys_memory,
                    reads.clone(),
                )));
                let sign_in = AlpacaSignInStore::with_backend(Box::new(Shared(
                    sign_in_memory,
                    reads.clone(),
                )));
                let from_env = alpaca_from_env(&env).is_some();
                assert_eq!(alpaca_known_with(None, None, &env), from_env, "{case}");
                assert_eq!(
                    alpaca_known_with(Some(&keys), Some(&sign_in), &env),
                    from_env,
                    "{case}"
                );
                assert!(!alpaca_known_missing_with(None, None, &env), "{case}");
                assert!(
                    !alpaca_known_missing_with(Some(&keys), Some(&sign_in), &env),
                    "nothing has looked: {case}"
                );
                assert_eq!(
                    alpaca_configured_with(&keys, &sign_in, &env),
                    has_login,
                    "{case}"
                );
                assert_eq!(
                    alpaca_known_missing_with(Some(&keys), Some(&sign_in), &env),
                    !has_login,
                    "looked: {case}"
                );
                assert_eq!(reads.load(Ordering::SeqCst), 0, "no secret read: {case}");
            }
        }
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
        assert_eq!(cmc_api_key_with(&cmc, &env).as_deref(), Some("env-cmc"));
        cmc.save("saved-cmc").unwrap();
        assert_eq!(cmc_api_key_with(&cmc, &env).as_deref(), Some("saved-cmc"));
        cmc.remove().unwrap();
        assert_eq!(cmc_api_key_with(&cmc, &|_| None), None);
        assert_eq!(cmc_api_key_with(&cmc, &|_| Some("  ".to_owned())), None);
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

    /// What `stamp` answers while the store's lock is held, as a save or a prompting read holds it,
    /// from a thread of its own: it must answer, and without a call to the backend.
    fn stamp_while_locked<S: Sync>(
        store: &S,
        cache: &Mutex<impl Send>,
        stamp: impl Fn(&S) -> KeyStamp + Sync,
    ) -> Option<KeyStamp> {
        std::thread::scope(|scope| {
            let held = lock(cache);
            let (sender, receiver) = std::sync::mpsc::channel();
            let stamp = &stamp;
            scope.spawn(move || {
                let _ = sender.send(stamp(store));
            });
            let answer = receiver
                .recv_timeout(crate::service::work_queue::JOB_DEADLINE)
                .ok();
            drop(held);
            answer
        })
    }

    #[test]
    fn a_frame_reads_a_key_stamp_without_the_lock_or_the_keychain() {
        let calls = Arc::new(AtomicU64::new(0));
        let unknown = KeyStamp {
            configured: None,
            run: key_standing::run(),
            revision: 0,
        };
        let alpaca = AlpacaCredentialsStore::with_backend(Box::new(Counting(calls.clone())));
        assert_eq!(
            stamp_while_locked(&alpaca, &alpaca.cache, |store| store.stamp()),
            Some(unknown),
            "the credentials store waits for no one"
        );
        let cmc = ApiKeyStore::with_backend(CMC_KEY, Box::new(Counting(calls.clone())));
        assert_eq!(
            stamp_while_locked(&cmc, &cmc.cache, |store| store.stamp()),
            Some(unknown),
            "nor does the CoinMarketCap one"
        );
        assert_eq!(
            calls.load(Ordering::SeqCst),
            0,
            "and neither asks the backend"
        );
        // Not even once the store has found out: the stamp is the same read.
        alpaca.is_configured();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            stamp_while_locked(&alpaca, &alpaca.cache, |store| store.stamp()),
            Some(KeyStamp {
                configured: Some(true),
                run: key_standing::run(),
                revision: 0
            })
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
        assert_eq!(
            tiingo_api_key_with(&tiingo, &env).as_deref(),
            Some("from-env")
        );
        tiingo.save(" saved ").unwrap();
        assert_eq!(tiingo_api_key_with(&tiingo, &env).as_deref(), Some("saved"));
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
}
