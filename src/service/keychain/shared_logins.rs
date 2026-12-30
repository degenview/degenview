//! Brokers whose login is the one their market data uses: one saved item, which the Market Data
//! page and the Brokers page both read, write and remove. Every other broker's key is in
//! [`BrokerSecrets`].

use degenview_brokers::{BrokerId, Credentials, SecretStore, SecretStoreError, forexcom};
use degenview_market_core::market::forexcom::ForexComCredentials;

use super::api_keys::ForexComCredentialsStore;
use super::broker_secrets::BrokerSecrets;
use super::key_standing::KeyStamp;

/// Whether this broker signs in with the login saved for its market data.
pub fn is_shared(broker: BrokerId) -> bool {
    broker == forexcom::ID
}

/// How each shared login stands, for the connections to follow. Takes no lock and calls no
/// backend, so a frame may ask.
pub fn stamps() -> [(BrokerId, KeyStamp); 1] {
    [(forexcom::ID, ForexComCredentialsStore::shared().stamp())]
}

/// How often this broker's login changed in this run: always 0 for a broker with a key of its
/// own, which only its own card changes.
pub fn revision(broker: BrokerId) -> u64 {
    stamps()
        .into_iter()
        .find(|(shared, _)| *shared == broker)
        .map_or(0, |(_, stamp)| stamp.revision)
}

/// A broker's credential fields as the market-data login they are.
pub fn forexcom_login(credentials: &Credentials) -> ForexComCredentials {
    let field = |key| credentials.get(key).unwrap_or_default().to_owned();
    ForexComCredentials {
        username: field(forexcom::FIELD_USERNAME),
        password: field(forexcom::FIELD_PASSWORD),
        app_key: field(forexcom::FIELD_APP_KEY),
    }
}

/// Where each broker's credentials are.
pub struct BrokerStore<'a> {
    pub brokers: &'a BrokerSecrets,
    pub forexcom: &'a ForexComCredentialsStore,
}

impl BrokerStore<'static> {
    /// The app's stores.
    pub fn app() -> Self {
        Self {
            brokers: BrokerSecrets::shared(),
            forexcom: ForexComCredentialsStore::shared(),
        }
    }
}

impl SecretStore for BrokerStore<'_> {
    fn load(
        &self,
        broker: BrokerId,
        profile: &str,
    ) -> Result<Option<Credentials>, SecretStoreError> {
        if !is_shared(broker) {
            return self.brokers.load(broker, profile);
        }
        let login = self.forexcom.credentials();
        Ok(login.is_complete().then(|| {
            Credentials::new()
                .with(forexcom::FIELD_USERNAME, login.username)
                .with(forexcom::FIELD_PASSWORD, login.password)
                .with(forexcom::FIELD_APP_KEY, login.app_key)
        }))
    }

    fn save(
        &self,
        broker: BrokerId,
        profile: &str,
        credentials: &Credentials,
    ) -> Result<(), SecretStoreError> {
        if !is_shared(broker) {
            return self.brokers.save(broker, profile, credentials);
        }
        self.forexcom
            .save(&forexcom_login(credentials))
            .map_err(|error| SecretStoreError(error.0))
    }

    fn delete(&self, broker: BrokerId, profile: &str) -> Result<(), SecretStoreError> {
        if !is_shared(broker) {
            return self.brokers.delete(broker, profile);
        }
        self.forexcom
            .save(&ForexComCredentials::default())
            .map_err(|error| SecretStoreError(error.0))
    }

    fn is_configured(&self, broker: BrokerId, profile: &str) -> bool {
        if !is_shared(broker) {
            return self.brokers.is_configured(broker, profile);
        }
        self.forexcom.is_configured()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::keychain::api_keys::MemoryBackend;

    fn login() -> ForexComCredentials {
        ForexComCredentials {
            username: "trader".to_owned(),
            password: "pass word".to_owned(),
            app_key: "key".to_owned(),
        }
    }

    /// Whichever side saves or removes the login, the other one finds the same.
    #[test]
    fn the_broker_and_its_charts_keep_one_login() {
        let brokers = BrokerSecrets::with_backend(Box::new(MemoryBackend::default()));
        let charts = ForexComCredentialsStore::with_backend(Box::new(MemoryBackend::default()));
        let store = BrokerStore {
            brokers: &brokers,
            forexcom: &charts,
        };
        assert!(!store.is_configured(forexcom::ID, "default"));

        charts.save(&login()).unwrap();
        let found = store.load(forexcom::ID, "default").unwrap().unwrap();
        assert_eq!(forexcom_login(&found), login());

        store.delete(forexcom::ID, "default").unwrap();
        assert!(!charts.is_configured());

        store.save(forexcom::ID, "default", &found).unwrap();
        assert_eq!(charts.credentials(), login());
        // Nothing of it is kept a second time.
        assert!(!brokers.is_configured(forexcom::ID, "default"));
    }
}
