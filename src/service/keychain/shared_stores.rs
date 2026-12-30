//! The app's own key stores, for a test that saves into them.
//!
//! [`AlpacaCredentialsStore::shared`] and its siblings are process-wide, and every test of the
//! crate shares them: one test's saves would change what another reads. A test that writes to
//! them holds a [`SharedStores`], which lets one test at a time in and, however the test ends (a
//! failed assertion included), leaves the stores empty for the next.

use super::api_keys::{
    AlpacaCredentials, AlpacaCredentialsStore, AlpacaSignIn, AlpacaSignInStore, ApiKeyStore,
    ForexComCredentialsStore, OandaCredentialsStore,
};
use degenview_market_core::lock::lock;
use degenview_market_core::market::forexcom::ForexComCredentials;
use degenview_market_core::market::oanda::OandaCredentials;
use std::sync::{Mutex, MutexGuard};

static SHARED_STORES: Mutex<()> = Mutex::new(());

pub(crate) struct SharedStores {
    _exclusive: MutexGuard<'static, ()>,
}

impl SharedStores {
    /// Waits for the test that holds the stores, if any.
    pub fn take() -> Self {
        let held = Self {
            _exclusive: lock(&SHARED_STORES),
        };
        held.reset();
        held
    }

    pub fn alpaca(&self) -> &'static AlpacaCredentialsStore {
        AlpacaCredentialsStore::shared()
    }

    pub fn alpaca_sign_in(&self) -> &'static AlpacaSignInStore {
        AlpacaSignInStore::shared()
    }

    pub fn oanda(&self) -> &'static OandaCredentialsStore {
        OandaCredentialsStore::shared()
    }

    pub fn forexcom(&self) -> &'static ForexComCredentialsStore {
        ForexComCredentialsStore::shared()
    }

    pub fn coinmarketcap(&self) -> &'static ApiKeyStore {
        ApiKeyStore::cmc()
    }

    pub fn bitpanda(&self) -> &'static ApiKeyStore {
        ApiKeyStore::bitpanda()
    }

    pub fn twelvedata(&self) -> &'static ApiKeyStore {
        ApiKeyStore::twelvedata()
    }

    pub fn tiingo(&self) -> &'static ApiKeyStore {
        ApiKeyStore::tiingo()
    }

    /// No key saved in any of them. The memory backends of a test run cannot fail to write.
    fn reset(&self) {
        let _ = self.alpaca().save(&AlpacaCredentials::default());
        let _ = self.alpaca_sign_in().save(&AlpacaSignIn::default());
        let _ = self.oanda().save(&OandaCredentials::default());
        let _ = self.forexcom().save(&ForexComCredentials::default());
        let _ = self.coinmarketcap().remove();
        let _ = self.tiingo().remove();
        let _ = self.bitpanda().remove();
        let _ = self.twelvedata().remove();
    }
}

impl Drop for SharedStores {
    fn drop(&mut self) {
        self.reset();
    }
}
