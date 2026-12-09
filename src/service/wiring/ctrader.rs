//! Wires [`degenview_market::ports::ctrader::CTraderPort`] to the proxy-aware shared
//! [`CTraderTransport`] and persists rotated OAuth tokens back into [`CTraderCredentialsStore`].

use crate::service::keychain::api_keys::CTraderCredentialsStore;
use crate::service::net::ctrader::CTraderTransport;
use degenview_market::error::ProviderError;
use degenview_market::ports::ctrader::{
    CTraderPort, CTraderRetarget, CTraderStreamRun, CTraderSubscription,
};
use degenview_market_core::market::ctrader::CTraderCredentials;
use serde_json::Value;
use std::sync::{Arc, OnceLock};

pub struct WiredCTraderPort {
    transport: &'static CTraderTransport,
}

impl WiredCTraderPort {
    pub fn shared() -> Arc<dyn CTraderPort> {
        static INIT: OnceLock<()> = OnceLock::new();
        let transport = CTraderTransport::shared();
        INIT.get_or_init(|| {
            transport.set_token_persist(Arc::new(|updated| {
                let store = CTraderCredentialsStore::shared();
                // Persist rotated tokens only when credentials were already stored by the user.
                if store.is_configured() {
                    let _ = store.save(updated);
                }
            }));
        });
        Arc::new(Self { transport })
    }
}

impl CTraderPort for WiredCTraderPort {
    fn request(
        &self,
        login: &CTraderCredentials,
        payload_type: u32,
        payload: Value,
    ) -> Result<(u32, Value), ProviderError> {
        self.transport.request(login, payload_type, payload)
    }

    fn test_connection(&self, login: &CTraderCredentials) -> Result<u64, ProviderError> {
        self.transport.test_connection(login)
    }

    fn open_stream(
        &self,
        login: &CTraderCredentials,
        specs: Vec<CTraderSubscription>,
    ) -> (CTraderStreamRun, CTraderRetarget) {
        self.transport.open_stream(login, specs)
    }
}
