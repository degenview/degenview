//! A series of the user's own through the app's venue, as a chart and a watchlist reach it.

use super::*;
use crate::model::watchlist::quote::{Freshness, evaluate_freshness, maximum_price_age_secs};
use degenview_data::decode::Format;
use degenview_data::mapping::{Mapping, ValueColumns};
use degenview_data::source::{Connector, SourceDefinition};
use degenview_data_core::{DataKind, Observation, SymbolCode, Values};
use degenview_market::venue::candles::CandleRequest;
use degenview_market_core::{DataSource, Timeframe, VenueSymbol};
use std::hash::{BuildHasher, RandomState};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const HOUR: i64 = 3_600_000;

/// A file of the test's own, removed with it.
pub(crate) struct Scratch(PathBuf);

impl Scratch {
    pub(crate) fn new(text: &str) -> Self {
        let unique = RandomState::new().hash_one(0);
        let scratch = Self(std::env::temp_dir().join(format!("degenview-custom-{unique:x}.csv")));
        scratch.write(text);
        scratch
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    pub(crate) fn write(&self, text: &str) {
        std::fs::write(&self.0, text).unwrap();
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// A source of `t,p` rows and the one series it feeds.
pub(super) fn flow_source(
    code: &str,
    path: &Path,
    watch: bool,
) -> (SourceDefinition, SymbolDefinition) {
    let series = SymbolDefinition::new(SymbolCode::parse(code).unwrap(), code, DataKind::Ticks);
    let source = SourceDefinition {
        id: code.to_owned(),
        name: code.to_owned(),
        enabled: true,
        connector: Connector::File {
            path: path.to_string_lossy().into_owned(),
            format: Format::Csv {
                delimiter: ',',
                header: true,
            },
            watch,
        },
        mapping: Mapping::new("t", ValueColumns::Ticks { price: "p".into() }),
        aliases: Default::default(),
    };
    (source, series)
}

pub(crate) fn wait_for(done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < deadline, "timed out");
        std::thread::sleep(Duration::from_millis(20));
    }
}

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

#[test]
fn history_before_1970_reaches_the_chart() {
    let code = SymbolCode::parse("APP_CENSUS").unwrap();
    add_for_test(SymbolDefinition::new(code.clone(), "test", DataKind::Ticks));
    let years_back = -20 * 365 * 24 * HOUR;
    let tick = |at| Observation::at(at, Values::Tick { price: 5.0 });
    library()
        .observations()
        .unwrap()
        .write(&code, &[tick(years_back), tick(HOUR)])
        .unwrap();
    let symbol = VenueSymbol::new(DataSource::Custom, "APP_CENSUS");
    let candles =
        crate::service::fetch_candles(&CandleRequest::latest(&symbol, Timeframe::DAY_1, 10))
            .unwrap();
    assert_eq!(candles.len(), 2);
    assert!(candles[0].open_time < 0);
    // And a page of older history can be asked for behind the oldest candle held.
    let older = crate::service::fetch_candles(&CandleRequest::between(
        &symbol,
        Timeframe::DAY_1,
        0,
        candles[1].open_time,
        10,
    ))
    .unwrap();
    assert_eq!(older.len(), 1);
}
