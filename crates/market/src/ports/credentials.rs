//! The keys a venue signs its requests with: the ones the user saved in Settings, else the
//! environment, as `service::keychain::api_keys` decides. A venue asks once per answer and passes
//! what it was given down, so the pages of one history are all signed by one login.

use degenview_market_core::market::ctrader::CTraderCredentials;
use degenview_market_core::market::oanda::OandaCredentials;

pub trait Credentials: Send + Sync {
    /// Alpaca's key id and secret.
    fn alpaca(&self) -> Option<(String, String)>;

    /// Oanda's account, access token and the environment they belong to.
    fn oanda(&self) -> Option<OandaCredentials>;

    /// cTrader Open API app credentials, access/refresh token, optional account and environment.
    fn ctrader(&self) -> Option<CTraderCredentials>;

    /// Keeps the tokens cTrader issued in place of `used`'s, which it no longer accepts. Only the
    /// saved login those were is rewritten: one edited meanwhile, or one that came from the
    /// environment, is left alone.
    fn renew_ctrader(&self, used: &CTraderCredentials, renewed: &CTraderCredentials);

    /// CoinMarketCap's API key. Its public endpoints answer without one, at lower limits.
    fn cmc(&self) -> Option<String>;

    /// Tiingo's API token.
    fn tiingo(&self) -> Option<String>;
}
