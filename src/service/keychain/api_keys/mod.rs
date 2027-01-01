//! The keys of the data providers that need one, a file for each provider. A provider has either one
//! key ([`ApiKeyStore`]) or a login of several fields ([`CredentialsStore`]); its file says where
//! the item is kept, how it is written down and which environment variables stand in for it. To add
//! one, write its file and name its store in [`holder`].
//!
//! Reading a key can raise a Keychain prompt, so `is_configured` asks only for the item's
//! attributes and the secret is read lazily on the first request that needs it. Under
//! `keychain::backend::is_disabled` (tests, `DEGENVIEW_NO_KEYCHAIN=1`) nothing touches
//! the Keychain: keys live in memory for the session.

mod alpaca;
mod bitpanda;
mod coinmarketcap;
mod credentials;
mod oanda;
mod single_key;
#[cfg(test)]
mod tests;
mod tiingo;
mod twelvedata;

pub use alpaca::*;
pub use bitpanda::*;
#[cfg(test)]
pub use coinmarketcap::*;
pub use credentials::*;
pub use oanda::*;
pub use single_key::*;
pub use tiingo::*;
pub use twelvedata::*;

use crate::service::keychain::cached_item::{Refusals, Refused};
use crate::service::keychain::environment::{Env, process_env};
use crate::service::keychain::key_standing::KeyStamp;
use degenview_market_core::DataSource;

/// A key the system would not save is not used, and one it would not remove still is: Settings
/// shows the error and goes on showing what is stored.
const REFUSALS: Refusals = Refusals {
    save: Refused::ChangesNothing,
    removal: Refused::ChangesNothing,
};

/// The key a source needs, whoever keeps it.
trait KeyHolder {
    /// What is known without asking anyone: see [`CredentialsStore::stamp`].
    fn stamp(&self) -> KeyStamp;
    /// Finds out whether a key is saved (the item's attributes, never the secret, so no prompt)
    /// and says how it stands. May block on the Keychain.
    fn sample(&self) -> KeyStamp;
    /// Whether the environment alone gives a complete one.
    fn is_in(&self, env: &Env<'_>) -> bool;
}

/// The holder of the key `source` needs, or `None` for a source that needs none.
fn holder(source: DataSource) -> Option<&'static dyn KeyHolder> {
    match source {
        DataSource::Alpaca => Some(&alpaca::AlpacaLogin),
        DataSource::Oanda => Some(OandaCredentialsStore::shared()),
        DataSource::CoinMarketCap => Some(ApiKeyStore::cmc()),
        DataSource::Tiingo => Some(ApiKeyStore::tiingo()),
        DataSource::Bitpanda => Some(ApiKeyStore::bitpanda()),
        DataSource::TwelveData => Some(ApiKeyStore::twelvedata()),
        _ => None,
    }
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

/// Whether the environment alone gives `source` a complete credential, the way the providers'
/// fallback reads it. The saved keys are not asked, so the setup assistant can tell a key that
/// was supplied from outside the app from one the user typed in.
pub fn from_environment(source: DataSource) -> bool {
    from_environment_with(source, &process_env)
}

fn from_environment_with(source: DataSource, env: &Env<'_>) -> bool {
    holder(source).is_some_and(|holder| holder.is_in(env))
}
