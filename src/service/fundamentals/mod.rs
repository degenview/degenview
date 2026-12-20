//! The fundamentals service the app runs: `degenview_fundamentals` over the app's transport
//! (which follows the proxy setting) and the saved Alpaca login (a sign-in, else keys). One per process, so that clearing
//! the cache and saving keys reach it from wherever they happen.

#[cfg(test)]
mod tests;
mod transport;

use crate::service::keychain::api_keys;
use degenview_fundamentals::{
    AlpacaAuth, AlpacaCredentials, AlpacaKeys, Config, Fundamentals, SecContact, SystemClock,
};
use degenview_market::ports::credentials::AlpacaAuth as SavedAuth;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock, RwLock};

/// The setting the SEC contact address is kept in. It is this computer's: it is not synced.
pub const CONTACT_KEY: &str = "sec.contact";
/// Overrides nothing: used while no address is saved, for development.
const CONTACT_ENV: &str = "DEGENVIEW_SEC_CONTACT";

static RUNNING: OnceLock<Fundamentals> = OnceLock::new();
static CONTACT: RwLock<String> = RwLock::new(String::new());

/// The user's Alpaca login: the sign-in while one is saved, else the keys (see
/// `api_keys::alpaca_credentials`).
struct SavedKeys;

impl AlpacaCredentials for SavedKeys {
    fn keys(&self) -> Option<AlpacaKeys> {
        api_keys::alpaca_keys().map(|(key_id, secret)| AlpacaKeys { key_id, secret })
    }

    fn auth(&self) -> Option<AlpacaAuth> {
        api_keys::alpaca_credentials().map(login_of)
    }
}

/// The fundamentals crate's form of what signs a request to Alpaca.
fn login_of(saved: SavedAuth) -> AlpacaAuth {
    match saved {
        SavedAuth::Keys { key_id, secret } => AlpacaAuth::Keys(AlpacaKeys { key_id, secret }),
        // The market crate keeps the whole header value; the fundamentals crate adds `Bearer`.
        SavedAuth::Token { bearer } => {
            AlpacaAuth::Token(bearer.strip_prefix("Bearer ").unwrap_or(&bearer).to_owned())
        }
    }
}

struct SavedContact;

impl SecContact for SavedContact {
    fn contact(&self) -> Option<String> {
        let saved = degenview_market_core::lock::read(&CONTACT).clone();
        Some(saved)
            .filter(|contact| !contact.is_empty())
            .or_else(|| std::env::var(CONTACT_ENV).ok())
    }
}

/// Whether the development environment variable holds a usable SEC contact address, which the
/// service falls back on while none is saved. Read from the environment each time, so a worker
/// asks rather than a frame.
pub fn contact_in_environment() -> bool {
    contact_valid(std::env::var(CONTACT_ENV).ok().as_deref())
}

fn contact_valid(text: Option<&str>) -> bool {
    text.is_some_and(degenview_fundamentals::is_contact)
}

/// Takes the saved SEC contact address, empty for none, and lets what waited for it be asked.
pub fn set_contact(contact: &str) {
    contact.clone_into(&mut degenview_market_core::lock::write(&CONTACT));
    if let Some(service) = RUNNING.get() {
        service.retry();
    }
}

/// Starts the service with its cache in `directory`, or returns the one already running, whose
/// directory and `on_change` stay as they were.
pub fn start(directory: PathBuf, on_change: Arc<dyn Fn() + Send + Sync>) -> Fundamentals {
    RUNNING
        .get_or_init(|| {
            Fundamentals::new(Config {
                cache_dir: directory,
                transport: Arc::new(transport::NetTransport),
                alpaca: Arc::new(SavedKeys),
                sec: Arc::new(SavedContact),
                product: format!("DegenView/{}", crate::build_info::VERSION),
                clock: Arc::new(SystemClock),
                on_change,
            })
        })
        .clone()
}

/// The saved Alpaca keys or sign-in changed: what failed for want of a good login may be asked
/// again.
pub fn keys_changed() {
    if let Some(service) = RUNNING.get() {
        service.retry();
    }
}

/// Has the running service delete its cache and forget what it holds, and says whether anything
/// could not be deleted. `None` while none was started: nobody holds the folder then.
pub fn clear() -> Option<bool> {
    RUNNING.get().map(|service| service.clear().is_err())
}
