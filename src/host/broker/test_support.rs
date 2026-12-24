//! How the app's tests connect to the broker crate's mock exchange.
//!
//! The connection works on short intervals so tests are quick, but its two failure detectors do
//! not: `RuntimeConfig::fast` reads a 300 ms stall as the computer having slept, and
//! `StreamTiming::fast` reads 600 ms without data as a dead stream. A loaded machine stalls that
//! long, and the next order was then refused with "Not connected to the broker". The detectors are
//! the broker crate's to test; here they wait longer than any test does.

use std::time::Duration;

use degenview_brokers::coinbase::fake::CoinbaseExchange;
use degenview_brokers::{Env, RuntimeConfig, StreamTiming};

/// Past every wait in a test, so a slow machine is never taken for a lost connection.
const LOST: Duration = Duration::from_secs(120);

/// The environment of a connection to `exchange`.
pub(crate) fn env(exchange: &CoinbaseExchange) -> Env {
    env_at(exchange.rest.url(), exchange.stream.url.clone())
}

/// The environment of a connection to a mock exchange at these loopback addresses.
pub(crate) fn env_at(rest_url: &str, ws_url: String) -> Env {
    let mut stream = StreamTiming::fast();
    stream.max_silence = LOST;
    Env::default()
        .with_loopback_base_url(rest_url)
        .with_loopback_ws_url(ws_url)
        .with_stream_timing(stream)
        .with_request_gap(Duration::from_millis(2))
}

/// The connection's own intervals, for `BrokerHost::new`.
pub(crate) fn runtime(config: RuntimeConfig) -> RuntimeConfig {
    let mut config = config.fast();
    config.wake_gap = LOST;
    config
}
