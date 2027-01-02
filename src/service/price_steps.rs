//! Publishes the price step of a market whose candles are asked for, from its venue's list of
//! markets (`degenview_market_core::market::price_step`): scripts, orders and alerts then count
//! its prices as the exchange does.

use degenview_market::error::ProviderError;
use degenview_market::venue::Venue;
use degenview_market_core::VenueSymbol;
use degenview_market_core::market::price_step;

/// Looks up and publishes the step of `symbol`, and answers it; `None` where its venue publishes
/// none for it. May download the list, at most once a day, so only a worker calls it. A list that
/// could not be had is an error. A step known from before stands through both.
pub(in crate::service) fn load(
    venue: &dyn Venue,
    symbol: &VenueSymbol,
) -> Result<Option<f64>, ProviderError> {
    let source = symbol.source();
    let Some(steps) = venue.price_steps() else {
        return Ok(None);
    };
    // An open interest series is a count of contracts, not a price of the market.
    if source.open_interest_of(symbol.as_str()).is_some() {
        return Ok(None);
    }
    let known = || price_step::find(source, symbol.as_str());
    match steps.price_step(symbol.as_str()) {
        Ok(Some(step)) => {
            price_step::publish(source, symbol.as_str(), step);
            Ok(Some(step))
        }
        Ok(None) => {
            price_step::note_unlisted(source, symbol.as_str());
            Ok(known())
        }
        Err(error) => known().map(Some).ok_or(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market::ports::fakes::Rig;
    use degenview_market::venues::Venues;
    use degenview_market_core::DataSource;

    #[test]
    fn a_loaded_market_is_counted_in_its_exchanges_step() {
        let rig = Rig::new();
        rig.http.on(
            "exchangeInfo",
            r#"{"symbols":[{"symbol":"LOADSTEPUSDT","status":"TRADING","baseAsset":"LOADSTEP","quoteAsset":"USDT","filters":[{"filterType":"PRICE_FILTER","tickSize":"0.50000000"}]}]}"#,
        );
        let venues = Venues::new(&rig.context());
        let symbol = VenueSymbol::new(DataSource::Binance, "LOADSTEPUSDT");
        let step = load(venues.venue(DataSource::Binance), &symbol);
        assert_eq!(step, Ok(Some(0.5)));
        assert_eq!(DataSource::Binance.min_tick("LOADSTEPUSDT"), Some(0.5));
    }

    #[test]
    fn a_step_that_cannot_be_had_is_an_error_unless_one_is_known() {
        let rig = Rig::new();
        let venues = Venues::new(&rig.context());
        let venue = venues.venue(DataSource::Bitstamp);
        let symbol = VenueSymbol::new(DataSource::Bitstamp, "FAILSTEPUSD");
        let failed = load(venue, &symbol).expect_err("no list");
        assert_eq!(DataSource::Bitstamp.min_tick(symbol.as_str()), None);

        let asked = rig.http.sent().len();
        assert_eq!(load(venue, &symbol), Err(failed));
        assert_eq!(rig.http.sent().len(), asked, "the venue is left alone");

        price_step::publish(DataSource::Bitstamp, symbol.as_str(), 0.01);
        assert_eq!(load(venue, &symbol), Ok(Some(0.01)), "the one known stands");
    }

    #[test]
    fn a_market_its_exchange_does_not_list_is_noted_as_such() {
        let rig = Rig::new();
        rig.http.on(
            "exchangeInfo",
            r#"{"symbols":[{"symbol":"OTHERSTEPUSDT","status":"TRADING","baseAsset":"OTHERSTEP","quoteAsset":"USDT","filters":[{"filterType":"PRICE_FILTER","tickSize":"0.50000000"}]}]}"#,
        );
        let venues = Venues::new(&rig.context());
        let symbol = VenueSymbol::new(DataSource::Binance, "GONESTEPUSDT");
        assert_eq!(load(venues.venue(DataSource::Binance), &symbol), Ok(None));
        assert!(price_step::is_unlisted(
            DataSource::Binance,
            symbol.as_str()
        ));
    }

    #[test]
    fn a_venue_that_publishes_no_steps_has_none_to_miss() {
        let rig = Rig::new();
        let venues = Venues::new(&rig.context());
        let symbol = VenueSymbol::new(DataSource::Hyperliquid, "BTC");
        let step = load(venues.venue(DataSource::Hyperliquid), &symbol);
        assert_eq!(step, Ok(None));
        assert!(rig.http.sent().is_empty());
    }
}
