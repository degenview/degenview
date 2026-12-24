//! What the app's venues run on: the real network, clock, Keychain, lookup cache and candle
//! archive, behind the ports `degenview_market::ports` defines, and the one set of venues built
//! with them.
//!
//! The venues are shared by every caller in `service` (`for_source`, the search, the chart, the
//! alerts and the cache clearing alike), none of which holds a context to pass down, so they are
//! built once, on first use. The module is private to `service`: the layers above reach a venue
//! through a function of `service` (`for_source`, `cmc_test_connection`, ...), never through this.
//! A venue is given its ports and names none of this, which is how a test gives it fakes
//! (`degenview_market::ports::fakes`); the venues' crate cannot name it.

pub mod archive;
mod cache;
mod clock;
mod credentials;
mod diagnostics;
pub mod gateway;
mod http;
mod legs;
mod socket;

pub(crate) use cache::SharedLookups;

use degenview_market::catalog::registry::Registry;
use degenview_market::ports::context::MarketContext;
use degenview_market::venues::Venues;
use std::sync::{Arc, OnceLock};

/// The ports of the running app, and the registry its catalogs are added to.
fn context() -> MarketContext {
    let archive_file = archive::shared();
    MarketContext {
        http: Arc::new(http::NetHttp),
        socket: Arc::new(socket::NetSocket::default()),
        gateway: gateway(),
        clock: Arc::new(clock::SystemClock),
        credentials: Arc::new(credentials::KeychainCredentials::app()),
        cache: Arc::new(cache::SharedLookups),
        archive: archive_file.clone(),
        ledger: archive_file,
        diagnostics: Arc::new(diagnostics::LogFile::default()),
        catalogs: Arc::default(),
        legs: Arc::new(legs::AppLegs),
        series: crate::service::custom::library(),
        terminal: crate::service::metatrader::bridge(),
        dxlink: crate::service::dxfeed::link(),
    }
}

/// The one connection to Trader Workstation or IB Gateway.
fn gateway() -> Arc<gateway::TwsGateway> {
    static GATEWAY: OnceLock<Arc<gateway::TwsGateway>> = OnceLock::new();
    GATEWAY.get_or_init(Arc::default).clone()
}

/// The app's venues and the registry of the catalogs they were built with.
struct App {
    venues: Venues,
    catalogs: Arc<Registry>,
}

fn app() -> &'static App {
    static APP: OnceLock<App> = OnceLock::new();
    APP.get_or_init(|| {
        let context = context();
        App {
            venues: Venues::new(&context),
            catalogs: context.catalogs,
        }
    })
}

/// The app's venues.
pub fn venues() -> &'static Venues {
    &app().venues
}

/// The catalogs of the app's venues, for the cache clearing to empty.
pub fn catalogs() -> &'static Registry {
    &app().catalogs
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod live_tests;
