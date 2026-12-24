//! What the venues need of the world outside them, as traits: the network, the clock, the user's
//! credentials, the lookup cache, the archive of candles kept for good and the ledger of what a rationed plan
//! has spent. A venue is built with the ports it uses and calls nothing
//! global, so its paging, retries and error handling run in a test on recorded answers.
//!
//! A port speaks in its own types (`http::Request`, `http::Error`, `http::Retry`,
//! `cache::Cached`), never the infrastructure's, so what a venue is written against does not
//! depend on the app's `service::net` or `service::cache`. The ports are bundled in a
//! [`context::MarketContext`]. The implementations the app runs on (`service::net::http`, the
//! system clock, the Keychain, the lookup cache) are in the app's `service::wiring`, which converts
//! between the two sets of types. This crate depends on no network, clock or storage crate, and
//! `layout_tests.rs` fails for code in it that names `std::fs`, `std::net`, `std::process` or
//! `SystemTime`.
//!
//! The websocket transport of the live feeds is no port. A venue only describes a connection (`venue::socket`: a
//! `Session` and its `Keepalive`) and parses its messages; the app's transport (the app's
//! `service::net::ws`, through the proxy in force) and the feeds that run it (`service::stream`, the quote engine,
//! `live`) own the thread and the reconnect backoff, which a test of the venue never needs, and the
//! wait before a look-up a socket needs is tried again. A venue whose data has no HTTP address asks
//! for it over one of its own, one question and one answer: that is `socket::Socket`.

pub mod archive;
pub mod cache;
pub mod clock;
pub mod context;
pub mod credentials;
pub mod diagnostics;
pub mod dxlink;
pub mod gateway;
pub mod http;
pub mod ledger;
pub mod legs;
pub mod series;
pub mod socket;
pub mod terminal;

#[cfg(any(test, feature = "test-support"))]
pub mod fakes;
