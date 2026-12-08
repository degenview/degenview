use super::*;
use degenview_data::detect::detect;

fn draft(path: &str, text: &str, taken: &[&str]) -> Draft {
    let taken = taken
        .iter()
        .map(|code| SymbolCode::parse(code).unwrap())
        .collect();
    Draft::new(path, detect(text.as_bytes(), true).unwrap(), taken)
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
