//! The connection to Trader Workstation or IB Gateway that Interactive Brokers charts are read
//! through: where it listens, saved in the store (`ibkr.connection`, this computer only) and kept
//! in memory for the gateway to read.
//!
//! The program holds the sign-in to Interactive Brokers; the app has no key for it.

pub use super::wiring::gateway::{CONNECTION_KEY, Connection};
use crate::store::Store;

/// Reads the saved connection; the one to use from now on. Call at launch.
pub fn load(store: &Store) {
    apply(store.setting(CONNECTION_KEY).unwrap_or_default());
}

/// Uses `connection` from now on. A new one is tried at the next request.
pub fn apply(connection: Connection) {
    super::wiring::gateway::configure(connection);
}
