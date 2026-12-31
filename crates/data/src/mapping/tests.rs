use super::*;
use crate::decode::{Decoder, Format};
use degenview_data_core::SymbolCode;
use degenview_market_core::Timeframe;

fn definition(kind: DataKind) -> SymbolDefinition {
    SymbolDefinition::new(SymbolCode::parse("S").unwrap(), "import", kind)
}

/// Each record of the JSON lines `text` converted.
fn convert(
    definition: &SymbolDefinition,
    mapping: &Mapping,
    text: &str,
) -> Vec<Result<Observation, RowError>> {
    let converter = Converter::new(definition, mapping).unwrap();
    let mut decoder = Decoder::new(&Format::Ndjson).unwrap();
    let mut out = Vec::new();
    let mut each = |record: Record<'_>| out.push(converter.observation(&record, 9));
    decoder.push(text.as_bytes(), &mut each).unwrap();
    decoder.finish(&mut each).unwrap();
    out
}

fn field(name: &str) -> FieldName {
    FieldName::parse(name).unwrap()
}

#[test]
fn numbers_are_read_with_their_separators_and_never_guessed() {
    for (text, comma, expected) in [
        ("1234.5", false, Some(1234.5)),
        ("-1,234,567.25", false, Some(-1_234_567.25)),
        ("1.234,5", true, Some(1234.5)),
        ("0,5", true, Some(0.5)),
        ("1e-3", false, Some(0.001)),
        // A decimal comma read as a thousands separator would be wrong by orders of magnitude.
        ("1,5", false, None),
        ("12,34.5", false, None),
        ("1.5", true, None),
        ("$5", false, None),
        ("inf", false, None),
    ] {
        assert_eq!(number(text, comma), expected, "{text} {comma}");
    }
}

#[test]
fn candles_with_closing_times_and_a_scale() {
    let mut definition = definition(DataKind::Candles);
    definition.resolution = Some(Timeframe::HOUR_1);
    let mut mapping = Mapping::new(
        "t",
        ValueColumns::Candles {
            open: "o".into(),
            high: "h".into(),
            low: "l".into(),
            close: "c".into(),
            volume: Some("v".into()),
        },
    );
    mapping.time_format = TimeFormat::UnixMillis;
    mapping.time_is_close = true;
    mapping.scale = 0.01;
    let rows = convert(
        &definition,
        &mapping,
        concat!(
            "{\"t\":7200000,\"o\":100,\"h\":300,\"l\":50,\"c\":200,\"v\":7}\n",
            "{\"t\":7199999,\"o\":100,\"h\":300,\"l\":50,\"c\":200}\n",
        ),
    );
    for row in &rows {
        let observation = row.as_ref().unwrap();
        assert_eq!(observation.event_ms, 3_600_000);
        assert!(matches!(
            observation.values,
            Values::Bar { open, high, close, .. } if open == 1.0 && high == 3.0 && close == 2.0
        ));
    }
    assert!(matches!(
        rows[0].as_ref().unwrap().values,
        Values::Bar { volume: Some(v), .. } if v == 7.0
    ));
    assert!(matches!(
        rows[1].as_ref().unwrap().values,
        Values::Bar { volume: None, .. }
    ));
}

#[test]
fn a_faulty_row_says_what_is_wrong_with_it() {
    let mapping = Mapping::new("t", ValueColumns::Ticks { price: "p".into() });
    let rows = convert(
        &definition(DataKind::Ticks),
        &mapping,
        concat!(
            "{\"p\":1}\n",
            "{\"t\":\"yesterday\",\"p\":1}\n",
            "{\"t\":\"2024-03-05\"}\n",
            "{\"t\":\"2024-03-05\",\"p\":\"N/A\"}\n",
            "{\"t\":\"2024-03-05\",\"p\":\"cheap\"}\n",
            "oops\n",
        ),
    );
    let time = |error| {
        Err(RowError::Time {
            column: "t".into(),
            error,
        })
    };
    let missing = Err(RowError::Missing { column: "p".into() });
    assert_eq!(
        rows,
        [
            time(TimeError::Missing),
            time(TimeError::Unreadable),
            missing.clone(),
            missing,
            Err(RowError::NotANumber { column: "p".into() }),
            Err(RowError::Unreadable),
        ]
    );
}

#[test]
fn late_publication_comes_from_a_column_or_a_fixed_delay() {
    let mut definition = definition(DataKind::Values);
    definition.fields = vec![field("level"), field("change")];
    definition.availability = Availability::Published;
    let mut mapping = Mapping::new(
        "t",
        ValueColumns::Values {
            fields: vec![(field("level"), "a".into()), (field("change"), "b".into())],
        },
    );
    mapping.time_format = TimeFormat::UnixMillis;
    assert_eq!(
        Converter::new(&definition, &mapping).unwrap_err(),
        MappingError::NoPublicationColumn
    );
    mapping.published = Some("p".into());
    let text = "{\"t\":10,\"p\":50,\"a\":1,\"b\":\".\"}\n";
    let row = convert(&definition, &mapping, text).remove(0).unwrap();
    assert_eq!(
        (row.event_ms, row.available_ms, row.ingested_ms),
        (10, 50, 9)
    );
    assert_eq!(row.values, Values::Fields(vec![(field("level"), 1.0)]));

    definition.availability = Availability::Lag { ms: 1_000 };
    let row = convert(&definition, &mapping, text).remove(0).unwrap();
    assert_eq!(row.available_ms, 1_010);
}

#[test]
fn a_mapping_has_to_fit_its_series() {
    let mapping = Mapping::new("t", ValueColumns::Ticks { price: "p".into() });
    assert_eq!(
        Converter::new(&definition(DataKind::Trades), &mapping).unwrap_err(),
        MappingError::Kind
    );
    let mut wrong = mapping.clone();
    wrong.scale = 0.0;
    assert_eq!(
        Converter::new(&definition(DataKind::Ticks), &wrong).unwrap_err(),
        MappingError::Scale
    );
}

#[test]
fn a_stocks_last_hour_closes_where_its_session_does() {
    let mut definition = definition(DataKind::Candles);
    definition.resolution = Some(Timeframe::HOUR_1);
    definition.calendar = degenview_data_core::SessionCalendar::UsEquities;
    let mut mapping = Mapping::new(
        "t",
        ValueColumns::Candles {
            open: "o".into(),
            high: "h".into(),
            low: "l".into(),
            close: "c".into(),
            volume: None,
        },
    );
    mapping.time_format = TimeFormat::UnixMillis;
    mapping.time_is_close = true;
    // Thursday 2025-03-06, New York 5 hours behind: the 15:00 candle closes at 15:30 (20:30
    // UTC), the last one at 16:00 (21:00 UTC) after opening at 15:30 (20:30 UTC).
    let rows = convert(
        &definition,
        &mapping,
        "{\"t\":1741293000000,\"o\":1,\"h\":1,\"l\":1,\"c\":1}\n\
         {\"t\":1741294800000,\"o\":1,\"h\":1,\"l\":1,\"c\":1}\n",
    );
    let opens: Vec<i64> = rows
        .iter()
        .map(|row| row.as_ref().unwrap().event_ms)
        .collect();
    assert_eq!(opens, [1_741_289_400_000, 1_741_293_000_000]);
}

#[test]
fn candles_off_the_grid_keep_their_own_minute() {
    let mut definition = definition(DataKind::Candles);
    definition.resolution = Some(Timeframe::HOUR_1);
    let mut mapping = Mapping::new(
        "t",
        ValueColumns::Candles {
            open: "o".into(),
            high: "h".into(),
            low: "l".into(),
            close: "c".into(),
            volume: None,
        },
    );
    mapping.time_format = TimeFormat::UnixMillis;
    mapping.time_is_close = true;
    // Around the clock, hours kept on the half hour: 09:30 to 10:30 opens at 09:30, not 10:00.
    let rows = convert(
        &definition,
        &mapping,
        "{\"t\":1741257000000,\"o\":1,\"h\":1,\"l\":1,\"c\":1}\n",
    );
    assert_eq!(rows[0].as_ref().unwrap().event_ms, 1_741_253_400_000);
}

#[test]
fn a_futures_last_four_hours_close_at_the_daily_break() {
    let mut definition = definition(DataKind::Candles);
    definition.resolution = Some(Timeframe::HOUR_4);
    definition.calendar = degenview_data_core::SessionCalendar::Futures;
    let mut mapping = Mapping::new(
        "t",
        ValueColumns::Candles {
            open: "o".into(),
            high: "h".into(),
            low: "l".into(),
            close: "c".into(),
            volume: None,
        },
    );
    mapping.time_format = TimeFormat::UnixMillis;
    mapping.time_is_close = true;
    // Thursday 2025-03-06: the candle from 14:00 New York (19:00 UTC) stops at 17:00 (22:00).
    let rows = convert(
        &definition,
        &mapping,
        "{\"t\":1741298400000,\"o\":1,\"h\":1,\"l\":1,\"c\":1}\n",
    );
    assert_eq!(rows[0].as_ref().unwrap().event_ms, 1_741_287_600_000);
}

#[test]
fn a_month_closes_where_the_calendar_says() {
    let mut definition = definition(DataKind::Candles);
    definition.resolution = Some(Timeframe::MONTH_1);
    let mut mapping = Mapping::new(
        "t",
        ValueColumns::Candles {
            open: "o".into(),
            high: "h".into(),
            low: "l".into(),
            close: "c".into(),
            volume: None,
        },
    );
    mapping.time_format = TimeFormat::UnixMillis;
    mapping.time_is_close = true;
    // 2025-03-01 00:00 UTC closes February, which opened on 2025-02-01.
    let rows = convert(
        &definition,
        &mapping,
        "{\"t\":1740787200000,\"o\":1,\"h\":1,\"l\":1,\"c\":1}\n",
    );
    assert_eq!(rows[0].as_ref().unwrap().event_ms, 1_738_368_000_000);
}
