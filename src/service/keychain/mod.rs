//! Every secret the app keeps, in the system's own storage: never in the database, a file or a log.
//!
//! A store per kind of secret (`ai_keys`, `api_keys`, `broker_secrets`, `data_secrets`, `mcp_seal`,
//! `proxy_password`, `snapshot_secrets`, `webhook_secrets`) says what its items are called and
//! what they hold. All of them reach the storage through a [`backend`], and the ones that remember
//! what they read build on `cached_item`. `platform` holds the calls to each system.
//!
//! The names, groups and formats of what is saved are in `stored_items.txt`, with the calls each
//! store makes: changing one loses the keys people have.

pub mod ai_keys;
pub mod api_keys;
pub mod backend;
pub mod broker_secrets;
mod cached_item;
pub mod data_secrets;
mod environment;
#[cfg(test)]
pub(crate) mod gated_backend;
pub mod key_standing;
pub mod mcp_seal;
pub(crate) mod platform;
pub mod proxy_password;
#[cfg(test)]
pub(crate) mod shared_stores;
pub mod snapshot_secrets;
#[cfg(test)]
mod stored_items_tests;
pub mod webhook_secrets;
