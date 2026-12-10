use crate::service::keychain::api_keys::{
    self, AlpacaCredentialsStore, ApiKeyStore, CTraderCredentialsStore, OandaCredentialsStore,
};
use degenview_market::ports::credentials::Credentials;
use degenview_market_core::market::ctrader::CTraderCredentials;
use degenview_market_core::market::oanda::OandaCredentials;

/// The keys saved in Settings (the Keychain, or memory when it is turned off), else the
/// environment: `service::keychain::api_keys` holds the rules and the order. Each venue is asked
/// of its own store.
pub struct KeychainCredentials<'a> {
    alpaca: &'a AlpacaCredentialsStore,
    oanda: &'a OandaCredentialsStore,
    ctrader: &'a CTraderCredentialsStore,
    cmc: &'a ApiKeyStore,
    tiingo: &'a ApiKeyStore,
    env: fn(&str) -> Option<String>,
}

impl KeychainCredentials<'static> {
    /// The app's stores and its process environment.
    pub fn app() -> Self {
        Self::over(
            AlpacaCredentialsStore::shared(),
            OandaCredentialsStore::shared(),
            CTraderCredentialsStore::shared(),
            ApiKeyStore::cmc(),
            ApiKeyStore::tiingo(),
            |name| std::env::var(name).ok(),
        )
    }
}

impl<'a> KeychainCredentials<'a> {
    pub fn over(
        alpaca: &'a AlpacaCredentialsStore,
        oanda: &'a OandaCredentialsStore,
        ctrader: &'a CTraderCredentialsStore,
        cmc: &'a ApiKeyStore,
        tiingo: &'a ApiKeyStore,
        env: fn(&str) -> Option<String>,
    ) -> Self {
        Self {
            alpaca,
            oanda,
            ctrader,
            cmc,
            tiingo,
            env,
        }
    }
}

impl Credentials for KeychainCredentials<'_> {
    fn alpaca(&self) -> Option<(String, String)> {
        api_keys::alpaca_credentials_with(self.alpaca, &self.env)
    }

    fn oanda(&self) -> Option<OandaCredentials> {
        api_keys::oanda_credentials_with(self.oanda, &self.env)
    }

    fn ctrader(&self) -> Option<CTraderCredentials> {
        api_keys::ctrader_credentials_with(self.ctrader, &self.env)
    }

    fn renew_ctrader(&self, used: &CTraderCredentials, renewed: &CTraderCredentials) {
        api_keys::renew_ctrader(self.ctrader, used, renewed);
    }

    fn cmc(&self) -> Option<String> {
        api_keys::cmc_api_key_with(self.cmc, &self.env)
    }

    fn tiingo(&self) -> Option<String> {
        api_keys::tiingo_api_key_with(self.tiingo, &self.env)
    }
}
