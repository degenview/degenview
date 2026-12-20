use super::*;
use degenview_data::decode::Format;
use degenview_data::detect::detect;
use degenview_data::source::Setup;

fn file(path: &str) -> Connector {
    Connector::File {
        path: path.to_owned(),
        format: Format::Ndjson,
        watch: false,
    }
}

fn draft(path: &str, text: &str, taken: &[&str]) -> Draft {
    let taken = taken
        .iter()
        .map(|code| SymbolCode::parse(code).unwrap())
        .collect();
    Draft::new(file(path), detect(text.as_bytes(), true).unwrap(), taken)
}

const CANDLES: &str = "Date,Open,High,Low,Close,Volume\n\
    2024-03-04,1,2,0.5,1.5,10\n\
    2024-03-05,1,2,0.5,1.5,10\n";

#[test]
fn a_candle_file_can_be_added_as_found() {
    let draft = draft("/data/My Fund (daily).csv", CANDLES, &[]);
    assert_eq!(draft.problems(), []);
    assert_eq!(draft.series[0].code, "MY_FUND_DAILY");
    let (source, series) = draft.build("id").unwrap();
    assert_eq!(source.name, "My Fund (daily).csv");
    assert_eq!(series[0].name, "My Fund (daily)");
    assert_eq!(series[0].resolution, Some(Timeframe::DAY_1));
    assert!(series[0].has_volume);
    assert_eq!(series[0].source, "id");
    let preview = draft.preview(10).unwrap();
    assert!(preview.iter().all(Result::is_ok), "{preview:?}");
}

#[test]
fn codes_do_not_collide_and_typed_ones_are_checked() {
    let mut draft = draft("fund.csv", CANDLES, &["FUND"]);
    assert_eq!(draft.series[0].code, "FUND_2");
    draft.series[0].code = "fund".into();
    assert_eq!(draft.problems(), [Problem::CodeTaken { index: 0 }]);
    draft.series[0].code = "has space".into();
    assert!(matches!(
        draft.problems().as_slice(),
        [Problem::Code { index: 0, .. }]
    ));
    assert_eq!(draft.build("id"), None);
}

#[test]
fn what_a_kind_needs_is_said_until_it_is_there() {
    let mut draft = draft("a.csv", CANDLES, &[]);
    draft.kind = DataKind::Quotes;
    assert_eq!(draft.problems(), [Problem::NoQuoteSide]);
    assert!(draft.preview(10).is_none());
    draft.set_column(Role::Bid, Some("Low".into()));
    assert_eq!(draft.problems(), []);
    draft.kind = DataKind::Values;
    assert_eq!(draft.problems(), [Problem::NoValueColumns]);
    draft.toggle_field("Close");
    draft.toggle_field("Volume");
    draft.toggle_field("Close");
    assert_eq!(draft.fields.len(), 1);
    assert_eq!(draft.problems(), []);
    draft.kind = DataKind::Candles;
    draft.set_column(Role::Open, None);
    draft.resolution = None;
    draft.scale = "0".into();
    assert_eq!(
        draft.problems(),
        [
            Problem::NoColumn(Role::Open),
            Problem::Scale,
            Problem::NoResolution
        ]
    );
}

#[test]
fn a_file_of_several_series_names_each() {
    let draft = draft(
        "prices.csv",
        "time,symbol,price\n2024-03-05,BTC/USD,1\n2024-03-05,eth,2\n",
        &[],
    );
    let codes: Vec<&str> = draft.series.iter().map(|s| s.code.as_str()).collect();
    assert_eq!(codes, ["BTC_USD", "ETH"]);
    let (source, series) = draft.build("id").unwrap();
    assert_eq!(series.len(), 2);
    assert_eq!(source.aliases["BTC/USD"].as_str(), "BTC_USD");
    assert_eq!(source.aliases["eth"].as_str(), "ETH");
}

#[test]
fn figures_published_late_say_so() {
    let mut draft = draft("cpi.csv", "date,value\n2024-01-01,3.1\n", &[]);
    draft.lag_days = "44".into();
    let (_, series) = draft.build("id").unwrap();
    assert_eq!(
        series[0].availability,
        Availability::Lag {
            ms: 44 * 86_400_000
        }
    );
    draft.lag_days = "soon".into();
    assert_eq!(draft.problems(), [Problem::Lag]);
}

#[test]
fn rows_that_do_not_read_show_why_in_the_preview() {
    let mut draft = draft("a.csv", CANDLES, &[]);
    draft.set_column(Role::Close, Some("Date".into()));
    let preview = draft.preview(1).unwrap();
    assert!(matches!(preview[0], Err(RowError::NotANumber { .. })));
}

#[test]
fn a_source_is_changed_without_losing_what_the_sheet_does_not_show() {
    let first = draft("fund.csv", CANDLES, &[]);
    let (source, mut series) = first.build("id").unwrap();
    series[0].quote_side = degenview_data_core::QuoteSide::Bid;
    series[0].description = "Fund".into();
    series[0].retention_days = Some(30);
    let setup = Setup::of(&source, &series);
    let found = || detect(CANDLES.as_bytes(), true).unwrap();

    let mut edit = Draft::from_setup(
        file("fund.csv"),
        found(),
        setup.clone(),
        Reuse::Edit,
        Some(&source),
        Default::default(),
    );
    assert_eq!(edit.problems(), []);
    assert!(edit.series[0].fixed);
    assert_eq!(edit.keep_days, "30");
    edit.series[0].name = "Renamed".into();
    let (changed, kept) = edit.build("id").unwrap();
    assert_eq!(changed.mapping, source.mapping);
    assert_eq!(kept[0].name, "Renamed");
    assert_eq!(kept[0].quote_side, degenview_data_core::QuoteSide::Bid);
    assert_eq!(kept[0].retention_days, Some(30));

    let taken = [SymbolCode::parse("FUND").unwrap()].into();
    let copy = Draft::from_setup(
        file("other.csv"),
        found(),
        setup.clone(),
        Reuse::Copy,
        None,
        taken,
    );
    assert_eq!(copy.series[0].code, "FUND_2");
    assert!(!copy.series[0].fixed);
    assert_eq!(copy.editing, None);
}

#[test]
fn changing_a_source_offers_the_series_the_file_now_has_too() {
    let one = "time,symbol,price\n2024-03-05,AA,1\n";
    let (source, series) = draft("p.csv", one, &[]).build("id").unwrap();
    let both = "time,symbol,price\n2024-03-05,AA,1\n2024-03-05,BB,2\n";
    let edit = Draft::from_setup(
        file("p.csv"),
        detect(both.as_bytes(), true).unwrap(),
        Setup::of(&source, &series),
        Reuse::Edit,
        Some(&source),
        Default::default(),
    );
    let codes: Vec<(&str, bool)> = edit
        .series
        .iter()
        .map(|s| (s.code.as_str(), s.fixed))
        .collect();
    assert_eq!(codes, [("AA", true), ("BB", false)]);
}

#[test]
fn a_web_source_is_named_after_its_address_and_reread_when_that_changes() {
    let request = |url: &str| Connector::Rest {
        request: degenview_data::rest::RestSettings {
            url: url.to_owned(),
            every_secs: 60,
            ..Default::default()
        },
        format: Format::Ndjson,
    };
    let found = detect(CANDLES.as_bytes(), true).unwrap();
    let draft = Draft::new(
        request("https://api.test/v1/funding"),
        found,
        Default::default(),
    );
    assert_eq!(draft.series[0].code, "FUNDING");
    let (source, series) = draft.build("id").unwrap();
    assert_eq!(source.name, "api.test");
    let setup = Setup::of(&source, &series);
    assert!(!draft.rereads(&source, &setup));
    let mut moved = draft.clone();
    moved.connector = request("https://api.test/v2/funding");
    moved
        .connector
        .set_format(source.connector.format().clone());
    assert!(moved.rereads(&source, &setup));
}

#[test]
fn a_source_opened_again_is_read_as_its_data_is_written_now() {
    let (source, series) = draft("p.csv", "time,price\n2024-03-05,1\n", &[])
        .build("id")
        .unwrap();
    let setup = Setup::of(&source, &series);
    let now = "time;price\n2024-03-05;1\n";
    let found = detect(now.as_bytes(), true).unwrap();
    let read_as = |reuse| {
        let connector = Connector::File {
            path: "p.csv".to_owned(),
            format: found.format.clone(),
            watch: false,
        };
        let draft = Draft::from_setup(
            connector,
            found.clone(),
            setup.clone(),
            reuse,
            None,
            Default::default(),
        );
        draft.connector.format().clone()
    };
    assert_eq!(read_as(Reuse::Edit), found.format);
    assert_eq!(read_as(Reuse::Saved), setup.format);
}

#[test]
fn another_list_of_rows_can_be_read_and_stays_chosen_when_edited() {
    const TWO: &str = r#"{"caps":[{"time":"2024-03-04","cap":5},{"time":"2024-03-05","cap":6}],
        "prices":[{"day":"2024-03-04","price":1},{"day":"2024-03-05","price":2}]}"#;
    let mut draft = draft("coin.json", TWO, &[]);
    assert_eq!(draft.row_places(), (vec!["/prices", "/caps"], 0));
    assert_eq!(draft.time.as_deref(), Some("day"));

    draft.read_rows_from(1);
    assert_eq!(draft.row_places().1, 1);
    assert_eq!(draft.columns, ["cap", "time"]);
    assert_eq!(draft.time.as_deref(), Some("time"));
    assert_eq!(draft.problems(), []);

    let (source, series) = draft.build("id").unwrap();
    let edit = Draft::from_setup(
        file("coin.json"),
        detect(TWO.as_bytes(), true).unwrap(),
        Setup::of(&source, &series),
        Reuse::Edit,
        Some(&source),
        Default::default(),
    );
    assert_eq!(edit.row_places(), (vec!["/caps", "/prices"], 0));
    assert_eq!(edit.columns, ["cap", "time"]);
    assert_eq!(edit.connector.format(), source.connector.format());
}
