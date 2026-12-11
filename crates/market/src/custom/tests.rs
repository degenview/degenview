use super::Custom;
use crate::error::ErrorKind;
use crate::ports::fakes::Rig;
use crate::venue::candles::{CandleRequest, CandleSource};
use crate::venue::quotes::{QuoteRequest, QuoteSource};
use crate::venue::search::SymbolSearch;
use degenview_data_core::{
    Availability, DataKind, FieldName, Observation, ObservationStore, SymbolCode, SymbolDefinition,
    Values,
};
use degenview_market_core::exchange::Market;
use degenview_market_core::{DataSource, Timeframe, VenueSymbol};

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;

fn code(text: &str) -> SymbolCode {
    SymbolCode::parse(text).unwrap()
}

fn field(text: &str) -> FieldName {
    FieldName::parse(text).unwrap()
}

/// A figure with two fields, published late.
fn figures() -> SymbolDefinition {
    let mut definition = SymbolDefinition::new(code("CPI"), "import", DataKind::Values);
    definition.name = "Consumer prices".to_owned();
    definition.fields = vec![field("level"), field("yoy")];
    definition.availability = Availability::Published;
    definition
}

fn release(period: i64, known: i64, level: f64) -> Observation {
    let mut observation = Observation::at(
        period,
        Values::Fields(vec![(field("level"), level), (field("yoy"), level / 100.0)]),
    );
    observation.available_ms = known;
    observation
}

fn rig_with_figures() -> (Rig, Custom) {
    let rig = Rig::new();
    rig.series.add(figures());
    let day = Rig::NOON - Rig::NOON % DAY;
    rig.series
        .store()
        .write(
            &code("CPI"),
            &[
                release(day - 60 * DAY, day - 30 * DAY, 100.0),
                release(day - 30 * DAY, day - 2 * DAY, 103.0),
                // Announced for tomorrow: nothing may see it yet.
                release(day, day + DAY, 999.0),
            ],
        )
        .unwrap();
    let venue = Custom::new(&rig.context());
    (rig, venue)
}

fn closes(venue: &Custom, symbol: &str) -> Vec<f64> {
    let symbol = VenueSymbol::new(DataSource::Custom, symbol);
    venue
        .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::DAY_1, 10))
        .unwrap()
        .iter()
        .map(|bar| bar.close)
        .collect()
}

#[test]
fn candles_show_what_was_published_by_now() {
    let (_rig, venue) = rig_with_figures();
    assert_eq!(closes(&venue, "cpi"), [100.0, 103.0]);
    assert_eq!(closes(&venue, "CPI.YOY"), [1.0, 1.03]);
}

#[test]
fn an_older_page_ends_before_the_oldest_bar_held() {
    let (_rig, venue) = rig_with_figures();
    let symbol = VenueSymbol::new(DataSource::Custom, "CPI");
    let latest = venue
        .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::DAY_1, 1))
        .unwrap();
    let older = venue
        .fetch_candles(&CandleRequest::between(
            &symbol,
            Timeframe::DAY_1,
            0,
            latest[0].open_time,
            500,
        ))
        .unwrap();
    assert_eq!(older.len(), 1);
    assert_eq!(older[0].close, 100.0);
    let nothing = venue.fetch_candles(&CandleRequest::between(
        &symbol,
        Timeframe::DAY_1,
        0,
        older[0].open_time,
        500,
    ));
    // The series begins here: an empty page, not a failure to be tried again.
    assert!(nothing.unwrap().is_empty());
}

#[test]
fn a_candle_updated_in_place_moves_its_quote_on() {
    let rig = Rig::new();
    let mut definition = SymbolDefinition::new(code("LIVE"), "import", DataKind::Candles);
    definition.resolution = Some(Timeframe::HOUR_1);
    rig.series.add(definition);
    let venue = Custom::new(&rig.context());
    let open = Rig::NOON - Rig::NOON % HOUR - HOUR;
    let quoted = |close: f64, arrived: i64| {
        let mut candle = Observation::at(
            open,
            Values::Bar {
                open: 99.0,
                high: 101.0,
                low: 98.0,
                close,
                volume: None,
            },
        );
        candle.ingested_ms = arrived;
        rig.series.store().write(&code("LIVE"), &[candle]).unwrap();
        venue.quote("LIVE").unwrap().unwrap().timestamp_ms
    };
    assert_eq!(quoted(99.0, open + 5), Some(open + 5));
    assert_eq!(quoted(101.0, open + 9), Some(open + 9));
    // Written again long after: the close is still of the end of its hour.
    assert_eq!(quoted(100.0, open + 5 * HOUR), Some(open + HOUR));
}

#[test]
fn what_does_not_exist_is_said_to_not_exist() {
    let (_rig, venue) = rig_with_figures();
    for symbol in ["NOPE", "CPI.NOPE", "not a code"] {
        let symbol = VenueSymbol::new(DataSource::Custom, symbol);
        let answer = venue.fetch_candles(&CandleRequest::latest(&symbol, Timeframe::DAY_1, 1));
        assert_eq!(answer.unwrap_err().kind, ErrorKind::UnknownSymbol);
    }
}

#[test]
fn candle_data_is_not_split_into_shorter_candles() {
    let rig = Rig::new();
    let mut definition = SymbolDefinition::new(code("DAILY"), "import", DataKind::Candles);
    definition.resolution = Some(Timeframe::DAY_1);
    rig.series.add(definition);
    let venue = Custom::new(&rig.context());
    let symbol = VenueSymbol::new(DataSource::Custom, "DAILY");
    let answer = venue.fetch_candles(&CandleRequest::latest(&symbol, Timeframe::HOUR_1, 1));
    assert_eq!(
        answer.unwrap_err().kind,
        ErrorKind::Unsupported {
            timeframe: Timeframe::HOUR_1
        }
    );
}

#[test]
fn search_finds_series_by_code_name_and_field() {
    let (_rig, venue) = rig_with_figures();
    let found = |query| {
        venue
            .search_tickers(query)
            .unwrap()
            .hits
            .into_iter()
            .map(|hit| (hit.full_symbol.clone(), hit.company().map(str::to_owned)))
            .collect::<Vec<_>>()
    };
    let named = Some("Consumer prices".to_owned());
    let both = [
        ("CPI".to_owned(), named.clone()),
        ("CPI.YOY".to_owned(), named.clone()),
    ];
    assert_eq!(found(""), both);
    assert_eq!(found("cpi"), both);
    assert_eq!(found("consumer"), both);
    assert_eq!(found("yoy"), [("CPI.YOY".to_owned(), named)]);
    assert_eq!(found("btc"), []);
}

#[test]
fn a_series_named_after_its_code_says_its_description() {
    let rig = Rig::new();
    let mut definition = SymbolDefinition::new(code("NETFLOW"), "import", DataKind::Values);
    definition.name = "netflow".to_owned();
    definition.fields = vec![field("value")];
    definition.description = "Exchange net flow\nFrom our own node.".to_owned();
    rig.series.add(definition);
    let hits = Custom::new(&rig.context())
        .search_tickers("net flow")
        .unwrap()
        .hits;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].company(), Some("Exchange net flow"));
}

#[test]
fn a_quote_is_the_newest_known_value_and_the_one_before_its_day() {
    let (_rig, venue) = rig_with_figures();
    let requests = ["CPI", "NOPE"].map(|symbol| QuoteRequest::plain(DataSource::Custom, symbol));
    let outcome = venue.fetch_quotes(Market::Spot, &requests).unwrap().outcome;
    let quote = outcome.quotes["CPI"].clone();
    assert_eq!(
        (quote.price, quote.previous_day_price),
        (103.0, Some(100.0))
    );
    assert_eq!(
        quote.timestamp_ms,
        Some(Rig::NOON - Rig::NOON % DAY - 2 * DAY)
    );
    assert!(outcome.rejected.contains("NOPE"));
}
