//! A provider's refusal for asking too often, as the host keeps it: how long this address is asked
//! to wait. The transport sends nothing while the host has asked it to wait, and a chart tells the
//! person why.

use crate::service::net::rate_limit;
use degenview_market_core::{DataSource, Listing};
use std::time::{Duration, Instant};

/// How much is left of the pause `venue`'s host asked this address for; `None` when it asked for
/// none, or it is over.
pub fn pause_left(venue: Listing) -> Option<Duration> {
    if venue.source != DataSource::Binance {
        return None;
    }
    rate_limit::binance_pause(venue == Listing::BINANCE_PERPETUAL)
        .left(Instant::now())
        .map(|(left, _)| left)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_binance_keeps_a_pause() {
        assert_eq!(pause_left(Listing::spot(DataSource::Bybit)), None);
    }
}
