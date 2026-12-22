use crate::service::keychain::api_keys::{
    self, AlpacaCredentialsStore, AlpacaSignInStore, ApiKeyStore, CTraderCredentialsStore,
    OandaCredentialsStore,
};
use degenview_market::ports::credentials::{AlpacaAuth, Credentials};
use degenview_market_core::market::ctrader::CTraderCredentials;
use degenview_market_core::market::oanda::OandaCredentials;

/// The login saved in Settings (the Keychain, or memory when it is turned off; Alpaca's sign-in
/// or its keys), else the environment: `service::keychain::api_keys` holds the rules and the
/// order. Each venue is asked of its own store.
pub struct KeychainCredentials<'a> {
    alpaca: &'a AlpacaCredentialsStore,
    alpaca_sign_in: &'a AlpacaSignInStore,
    oanda: &'a OandaCredentialsStore,
    ctrader: &'a CTraderCredentialsStore,
    keys: KeyStores<'a>,
    env: fn(&str) -> Option<String>,
}

/// The providers that need one API key and nothing else, each in a store of its own.
#[derive(Clone, Copy)]
pub struct KeyStores<'a> {
    pub cmc: &'a ApiKeyStore,
    pub tiingo: &'a ApiKeyStore,
    pub bitpanda: &'a ApiKeyStore,
    pub twelvedata: &'a ApiKeyStore,
}

impl KeychainCredentials<'static> {
    /// The app's stores and its process environment.
    pub fn app() -> Self {
        Self::over(
            AlpacaCredentialsStore::shared(),
            AlpacaSignInStore::shared(),
            OandaCredentialsStore::shared(),
            CTraderCredentialsStore::shared(),
            KeyStores {
                cmc: ApiKeyStore::cmc(),
                tiingo: ApiKeyStore::tiingo(),
                bitpanda: ApiKeyStore::bitpanda(),
                twelvedata: ApiKeyStore::twelvedata(),
            },
            |name| std::env::var(name).ok(),
        )
    }
}

impl<'a> KeychainCredentials<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn over(
        alpaca: &'a AlpacaCredentialsStore,
        alpaca_sign_in: &'a AlpacaSignInStore,
        oanda: &'a OandaCredentialsStore,
        ctrader: &'a CTraderCredentialsStore,
        keys: KeyStores<'a>,
        env: fn(&str) -> Option<String>,
    ) -> Self {
        Self {
            alpaca,
            alpaca_sign_in,
            oanda,
            ctrader,
            keys,
            env,
        }
    }
}

/// A number that changes when `source`'s saved login does. Atomics only. `revision` counts saves
/// and removals; `configured` is what the first look at the Keychain found (it is unknown until
/// something has looked).
fn login_stamp(source: degenview_market_core::DataSource) -> u64 {
    api_keys::key_stamp(source).map_or(0, |stamp| {
        let looked = match stamp.configured {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        };
        stamp.revision.wrapping_mul(3).wrapping_add(looked)
    })
}

impl Credentials for KeychainCredentials<'_> {
    fn alpaca(&self) -> Option<AlpacaAuth> {
        api_keys::alpaca_credentials_with(self.alpaca, self.alpaca_sign_in, &self.env)
    }

    fn alpaca_configured(&self) -> bool {
        // An atomic, never the Keychain: the quote engine asks this as it starts, on the frame
        // that builds the app. The environment's keys are what [`Self::alpaca`] would answer
        // with when no saved key is known.
        let saved = api_keys::key_stamp(degenview_market_core::DataSource::Alpaca)
            .is_some_and(|stamp| stamp.configured == Some(true));
        let env = |name: &str| (self.env)(name).is_some_and(|value| !value.trim().is_empty());
        saved || (env(api_keys::ALPACA_KEY_ID_ENV) && env(api_keys::ALPACA_SECRET_KEY_ENV))
    }

    fn alpaca_login_stamp(&self) -> u64 {
        login_stamp(degenview_market_core::DataSource::Alpaca)
    }

    fn oanda(&self) -> Option<OandaCredentials> {
        api_keys::oanda_credentials_with(self.oanda, &self.env)
    }

    fn ctrader(&self) -> Option<CTraderCredentials> {
        api_keys::ctrader_credentials_with(self.ctrader, &self.env)
    }

    fn ctrader_configured(&self) -> bool {
        // An atomic, never the Keychain, as for Alpaca: the quote engine asks this as it starts.
        let saved = api_keys::key_stamp(degenview_market_core::DataSource::CTrader)
            .is_some_and(|stamp| stamp.configured == Some(true));
        saved
            || (self.env)(api_keys::CTRADER_BRIDGE_TOKEN_ENV)
                .is_some_and(|token| !token.trim().is_empty())
    }

    fn ctrader_login_stamp(&self) -> u64 {
        login_stamp(degenview_market_core::DataSource::CTrader)
    }

    fn cmc(&self) -> Option<String> {
        api_keys::cmc_api_key_with(self.keys.cmc, &self.env)
    }

    fn bitpanda(&self) -> Option<String> {
        api_keys::bitpanda_api_key_with(self.keys.bitpanda, &self.env)
    }

    fn twelvedata(&self) -> Option<String> {
        api_keys::twelvedata_api_key_with(self.keys.twelvedata, &self.env)
    }

    fn tiingo(&self) -> Option<String> {
        api_keys::tiingo_api_key_with(self.keys.tiingo, &self.env)
    }
}
