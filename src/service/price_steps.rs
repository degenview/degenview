//! Publishes the price step of a market whose candles are asked for, from its venue's list of
//! markets (`degenview_market_core::market::price_step`): scripts, orders and alerts then count
//! its prices as the exchange does.

use degenview_market::venue::Venue;
use degenview_market_core::lock::lock;
use degenview_market_core::market::price_step;
use degenview_market_core::{DataSource, VenueSymbol};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

/// How long a venue whose list could not be had is left alone: a catalog with no list at all
/// asks again at every call.
const FAILURE_BACKOFF: Duration = Duration::from_secs(300);

static FAILED: LazyLock<Mutex<HashMap<DataSource, Instant>>> = LazyLock::new(Default::default);

/// Looks up and publishes the step of `symbol`, where its venue publishes one. May download the
/// list, at most once a day, so only a worker calls it. A step that cannot be had is left to
/// what scripts and orders assume without one.
pub(in crate::service) fn load(venue: &dyn Venue, symbol: &VenueSymbol) {
    let source = symbol.source();
    let Some(steps) = venue.price_steps() else {
        return;
    };
    // An open interest series is a count of contracts, not a price of the market.
    if source.open_interest_of(symbol.as_str()).is_some()
        || lock(&FAILED)
            .get(&source)
            .is_some_and(|at| at.elapsed() < FAILURE_BACKOFF)
    {
        return;
    }
    match steps.price_step(symbol.as_str()) {
        Ok(Some(step)) => price_step::publish(source, symbol.as_str(), step),
        Ok(None) => {}
        Err(_) => {
            lock(&FAILED).insert(source, Instant::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market::ports::fakes::Rig;
    use degenview_market::venues::Venues;

    #[test]
    fn a_loaded_market_is_counted_in_its_exchanges_step() {
        let rig = Rig::new();
        rig.http.on(
            "exchangeInfo",
            r#"{"symbols":[{"symbol":"LOADSTEPUSDT","status":"TRADING","baseAsset":"LOADSTEP","quoteAsset":"USDT","filters":[{"filterType":"PRICE_FILTER","tickSize":"0.50000000"}]}]}"#,
        );
        let venues = Venues::new(&rig.context());
        let symbol = VenueSymbol::new(DataSource::Binance, "LOADSTEPUSDT");
        load(venues.venue(DataSource::Binance), &symbol);
        assert_eq!(DataSource::Binance.min_tick("LOADSTEPUSDT"), Some(0.5));
    }
}
