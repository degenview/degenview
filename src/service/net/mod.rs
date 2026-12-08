pub mod agent;
pub mod doh;
pub mod http;
pub mod multipart;
pub mod proxy;
pub(in crate::service) mod rate_limit;
pub(in crate::service) mod ws;

pub use proxy::config_builder_for;

/// Initializes the app's local network preferences before the first request.
pub fn init(store: &crate::store::Store) {
    proxy::init(store);
    doh::init(store);
}

/// Follows local network preferences in the alert helper process.
pub fn follow(store: &crate::store::Store) -> bool {
    let proxy_changed = proxy::follow(store);
    let doh_changed = doh::follow(store);
    proxy_changed || doh_changed
}
