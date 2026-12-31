pub mod agent;
mod current;
pub mod dns;
pub mod http;
pub mod multipart;
pub mod proxy;
pub(in crate::service) mod rate_limit;
pub(in crate::service) mod timed;
mod trust;
pub(in crate::service) mod ws;

/// For the live tests that route a socket through a proxy of their own.
#[cfg(test)]
pub(in crate::service) use current::apply_proxy as apply_proxy_for_test;
pub use current::{apply_doh, follow, init, proxy_status};
