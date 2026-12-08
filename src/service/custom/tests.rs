//! A series of the user's own through the app's venue, as a chart and a watchlist reach it.

use super::*;
use crate::model::watchlist::quote::{Freshness, evaluate_freshness, maximum_price_age_secs};
use degenview_data_core::{DataKind, Observation, SymbolCode, Values};
use degenview_market::venue::candles::CandleRequest;
use degenview_market_core::{DataSource, Timeframe, VenueSymbol};

const HOUR: i64 = 3_600_000;

#[test]
fn a_series_is_charted_found_and_aged_by_what_it_says() {
    let code = SymbolCode::parse("APP_FLOW").unwrap();
    let mut definition = SymbolDefinition::new(code.clone(), "test", DataKind::Ticks);
    definition.name = "Exchange flow".to_owned();
    definition.currency = Some("eur".to_owned());
    definition.decimals = Some(4);
    definition.stale_after_secs = Some(60);
    add_for_test(definition);
    library()
        .observations()
        .unwrap()
        .write(
            &code,
            &[
                Observation::at(HOUR, Values::Tick { price: 1.0 }),
                Observation::at(HOUR + 1, Values::Tick { price: -2.0 }),
                Observation::at(2 * HOUR, Values::Tick { price: 3.0 }),
            ],
        )
        .unwrap();

    let venue = crate::service::for_source(DataSource::Custom);
    let symbol = VenueSymbol::new(DataSource::Custom, "app_flow");
    let candles = venue
        .candles()
        .fetch(&CandleRequest::latest(&symbol, Timeframe::HOUR_1, 10))
        .unwrap();
    let shape: Vec<_> = candles
        .iter()
        .map(|c| (c.open_time, c.open, c.low, c.close))
        .collect();
    assert_eq!(shape, [(HOUR, 1.0, -2.0, -2.0), (2 * HOUR, 3.0, 3.0, 3.0)]);

    let found = venue.search().known_tickers("exchange").hits;
    assert!(found.iter().any(|hit| hit.full_symbol == "APP_FLOW"));

    let source = DataSource::Custom;
    assert_eq!(source.quoted_decimals("APP_FLOW"), Some(4));
    assert_eq!(source.written_currency("APP_FLOW").as_deref(), Some("EUR"));
    assert_eq!(maximum_price_age_secs(("APP_FLOW", source)), 60);
    let freshness = |age| evaluate_freshness(("APP_FLOW", source), HOUR, HOUR + age);
    assert_eq!(freshness(60_000), Freshness::Live);
    assert_eq!(freshness(60_001), Freshness::Stale);
    // A series that says nothing of how fast it ages does not.
    assert_eq!(
        evaluate_freshness(("APP_SILENT", source), 0, 100 * HOUR),
        Freshness::Live
    );
    assert!(!crate::model::portfolio::holdable(source, "APP_FLOW"));
}
