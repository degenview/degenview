use super::*;
use degenview_data::stream::Listener;

fn form(symbols: &str) -> DxFeedForm {
    DxFeedForm {
        symbols: symbols.to_owned(),
        ..DxFeedForm::default()
    }
}

const NOW: i64 = 1_800_000_000_000;

fn stream_of(source: &SourceDefinition) -> &StreamSettings {
    let Connector::Stream { stream, .. } = &source.connector else {
        panic!("a stream");
    };
    stream
}

#[test]
fn symbols_are_upper_case_without_repeats_and_each_is_a_series_of_its_own() {
    let (source, series) = form(" spy, aapl\nSPY  brk.b ").build("dx-1", NOW).unwrap();
    let codes: Vec<_> = series.iter().map(|s| s.code.to_string()).collect();
    assert_eq!(codes, ["DX_SPY", "DX_AAPL", "DX_BRK_B"]);
    let (_, symbols) = form("/ES:XCME ^SPX").build("dx-1", NOW).unwrap();
    let codes: Vec<_> = symbols.iter().map(|s| s.code.to_string()).collect();
    assert_eq!(codes, ["DX_ES_XCME", "DX_SPX"]);
    assert_eq!(symbols[0].name, "/ES:XCME");
    let names: Vec<_> = series.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["SPY", "AAPL", "BRK.B"]);
    assert!(series.iter().all(|s| s.source == "dx-1"));
    assert_eq!(source.id, "dx-1");
    assert_eq!(source.name, NAME);
}

#[test]
fn what_cannot_be_a_symbol_or_a_series_is_said() {
    assert_eq!(
        form("").build("a", NOW).unwrap_err(),
        DxFeedProblem::NoSymbols
    );
    assert_eq!(
        form(" , ;").build("a", NOW).unwrap_err(),
        DxFeedProblem::NoSymbols
    );
    assert_eq!(
        form("SPY \"x").build("a", NOW).unwrap_err(),
        DxFeedProblem::Symbol("\"x".to_owned())
    );
    assert_eq!(
        form("A{=d}").build("a", NOW).unwrap_err(),
        DxFeedProblem::Symbol("A{=d}".to_owned())
    );
    // Two spellings of one series.
    assert_eq!(
        form("BRK.B BRK/B").build("a", NOW).unwrap_err(),
        DxFeedProblem::Twice("BRK/B".to_owned())
    );
    // Longer than any symbol, and than a series code leaves room for.
    let long = "A".repeat(25);
    assert_eq!(
        form(&long).build("a", NOW).unwrap_err(),
        DxFeedProblem::Symbol(long)
    );
    let many: Vec<String> = (0..=MAX_SYMBOLS).map(|n| format!("S{n}")).collect();
    assert_eq!(
        form(&many.join(" ")).build("a", NOW).unwrap_err(),
        DxFeedProblem::TooManySymbols
    );
}

#[test]
fn the_demo_asks_for_candles_from_a_time_and_says_something_every_so_often() {
    let (source, _) = form("SPY AAPL").build("a", NOW).unwrap();
    let stream = stream_of(&source);
    assert_eq!(stream.url, DEMO_ADDRESS);
    assert_eq!(stream.auth, Auth::None);
    assert_eq!(stream.rows, "/data");
    let sent: Vec<serde_json::Value> = stream
        .send
        .iter()
        .map(|message| serde_json::from_str(message).unwrap())
        .collect();
    let kinds: Vec<_> = sent.iter().map(|m| m["type"].as_str().unwrap()).collect();
    assert_eq!(
        kinds,
        [
            "SETUP",
            "CHANNEL_REQUEST",
            "FEED_SETUP",
            "FEED_SUBSCRIPTION"
        ]
    );
    assert_eq!(sent[2]["acceptDataFormat"], "FULL");
    // A tenth of a second, not dxFeed's own second, which a live candle would trail by.
    assert_eq!(sent[2]["acceptAggregationPeriod"], 0.1);
    // No sign-in, so nothing to wait for.
    assert_eq!((stream.then.as_slice(), &stream.after), (&[][..], &None));
    // Five days of five-minute candles, for each symbol.
    let from = NOW - 7 * DAY_MS;
    assert_eq!(
        sent[3]["add"],
        json!([
            {"type": "Candle", "symbol": "SPY{=5m}", "fromTime": from},
            {"type": "Candle", "symbol": "AAPL{=5m}", "fromTime": from},
        ])
    );
    let beat = stream.heartbeat.as_ref().unwrap();
    assert_eq!(beat.message, r#"{"channel":0,"type":"KEEPALIVE"}"#);
    assert!(beat.every_secs < 60);
    assert_eq!(stream.validate(), Ok(()));
}

#[test]
fn an_account_signs_in_with_a_token_that_is_never_in_the_definition() {
    let mut typed = form("SPY");
    typed.account = true;
    typed.address = " wss://feed.example.test/dxlink-ws ".to_owned();
    assert_eq!(typed.build("a", NOW).unwrap_err(), DxFeedProblem::NoToken);
    typed.token = Secret("s3cret-token".to_owned());
    let (source, _) = typed.build("a", NOW).unwrap();
    let stream = stream_of(&source);
    assert_eq!(stream.url, "wss://feed.example.test/dxlink-ws");
    assert_eq!(stream.auth, Auth::Message);
    assert!(stream.send[1].contains(r#""type":"AUTH""#));
    // The place of the key, which the host fills in as it sends.
    assert!(stream.send[1].contains(SECRET));
    assert!(!format!("{source:?}").contains("s3cret-token"));
    assert!(
        !serde_json::to_string(&source)
            .unwrap()
            .contains("s3cret-token")
    );
    assert_eq!(
        stream.opening(Some("s3cret-token")).unwrap()[1],
        r#"{"channel":0,"token":"s3cret-token","type":"AUTH"}"#
    );

    typed.address = "http://feed.example.test".to_owned();
    assert!(matches!(
        typed.build("a", NOW).unwrap_err(),
        DxFeedProblem::Request(_)
    ));
    typed.address = "ws://feed.example.test/x".to_owned();
    assert_eq!(
        typed.build("a", NOW).unwrap_err(),
        DxFeedProblem::Request(RestError::PlainHttp)
    );
}

#[test]
fn an_account_opens_the_feed_only_once_the_server_has_accepted_the_token() {
    // Tastytrade's server answers a channel asked for before AUTH_STATE AUTHORIZED with "AUTH step
    // missing" and never sends data.
    let mut typed = form("SPY");
    typed.account = true;
    typed.address = "wss://feed.example.test/dxlink-ws".to_owned();
    typed.token = Secret("s3cret-token".to_owned());
    let (source, _) = typed.build("a", NOW).unwrap();
    let stream = stream_of(&source);
    let kind = |message: &String| {
        serde_json::from_str::<serde_json::Value>(message).unwrap()["type"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert_eq!(
        stream.send.iter().map(kind).collect::<Vec<_>>(),
        ["SETUP", "AUTH"]
    );
    assert_eq!(
        stream.then.iter().map(kind).collect::<Vec<_>>(),
        ["CHANNEL_REQUEST", "FEED_SETUP", "FEED_SUBSCRIPTION"]
    );
    assert_eq!(stream.validate(), Ok(()));

    let mut waiting = stream.follow_up(Some("s3cret-token")).unwrap();
    // What the server says first is no reason to go on.
    assert!(
        waiting
            .heard(r#"{"type":"AUTH_STATE","channel":0,"state":"UNAUTHORIZED"}"#)
            .is_empty()
    );
    assert!(waiting.heard(r#"{"type":"SETUP","channel":0}"#).is_empty());
    let next =
        waiting.heard(r#"{"type":"AUTH_STATE","channel":0,"state":"AUTHORIZED","userId":"u"}"#);
    assert_eq!(next, stream.then);
    // Once: a second confirmation does not subscribe twice.
    assert!(
        waiting
            .heard(r#"{"type":"AUTH_STATE","channel":0,"state":"AUTHORIZED"}"#)
            .is_empty()
    );
}

#[test]
fn the_length_the_market_and_the_days_shape_the_series() {
    let mut typed = form("ES");
    typed.length = Length::Day;
    typed.market = Market::Futures;
    typed.days = " 30 ".to_owned();
    let (source, series) = typed.build("a", NOW).unwrap();
    assert_eq!(series[0].resolution, Some(Timeframe::DAY_1));
    assert_eq!(series[0].calendar, SessionCalendar::Futures);
    assert_eq!(series[0].time_zone, "UTC");
    assert!(series[0].has_volume);
    let sent: serde_json::Value = serde_json::from_str(&stream_of(&source).send[3]).unwrap();
    assert_eq!(sent["add"][0]["symbol"], "ES{=d}");
    assert_eq!(sent["add"][0]["fromTime"], NOW - 30 * DAY_MS);
    assert_eq!(source.aliases.get("ES{=d}"), Some(&series[0].code));

    typed.market = Market::UsStocks;
    let (_, series) = typed.build("a", NOW).unwrap();
    assert_eq!(series[0].calendar, SessionCalendar::UsEquities);
    assert_eq!(series[0].time_zone, "America/New_York");

    for bad in ["0", "-1", "x", "3651", "1.5"] {
        typed.days = bad.to_owned();
        assert_eq!(
            typed.build("a", NOW).unwrap_err(),
            DxFeedProblem::Days,
            "{bad}"
        );
    }
    typed.days.clear();
    assert_eq!(typed.days_asked(), Ok(Length::Day.default_days()));
}

#[test]
fn every_length_is_asked_for_the_way_dxfeed_writes_it_back() {
    // dxFeed answers `SPY{=m}` for a one-minute candle however it was asked for: the alias must be
    // the spelling it uses, or nothing is stored.
    for (length, written) in [
        (Length::Minute, "SPY{=m}"),
        (Length::Minutes5, "SPY{=5m}"),
        (Length::Minutes15, "SPY{=15m}"),
        (Length::Hour, "SPY{=h}"),
        (Length::Day, "SPY{=d}"),
    ] {
        let mut typed = form("SPY");
        typed.length = length;
        let (source, _) = typed.build("a", NOW).unwrap();
        assert!(source.aliases.contains_key(written), "{length:?}");
    }
}

#[test]
fn a_candle_as_dxfeed_sends_it_is_read_into_the_series() {
    use degenview_data::ingest::Ingest;
    let (source, series) = form("SPY").build("a", NOW).unwrap();
    let stream = stream_of(&source);
    let mut listener = Listener::new(stream, &source.mapping.time);
    let message = r#"{"type":"FEED_DATA","channel":1,"data":[{"eventType":"Candle","eventSymbol":"SPY{=5m}","eventTime":0,"eventFlags":4,"index":1,"time":1797509820000,"sequence":0,"count":49,"open":328.525,"high":328.6,"low":328.48,"close":328.5,"volume":1204.03,"vwap":328.49,"bidVolume":684.0,"askVolume":520.0,"impVolatility":0.28,"openInterest":"NaN"}]}"#;
    let taken = listener.take(message);
    assert_eq!(taken.count, 1);
    let mut ingest = Ingest::new(
        &source.connector.format().clone(),
        &source.mapping,
        &source.aliases,
        &series,
    )
    .unwrap()
    .endless();
    let mut written = Vec::new();
    let mut sink = |code: &SymbolCode, batch: &[degenview_data_core::Observation]| {
        written.push((code.to_string(), batch.len()));
        Ok::<(), ()>(())
    };
    let _ = ingest.push(&taken.rows, NOW, &mut sink);
    let _ = ingest.end_document(NOW, &mut sink);
    assert_eq!(written, [("DX_SPY".to_owned(), 1)]);
}

#[test]
fn editing_a_preset_source_keeps_the_wait_and_the_key_where_the_preset_put_them() {
    // The source is changed in the ordinary stream sheet, which rebuilds the settings from its
    // fields: nothing the preset wrote may be lost on the way, or the account stops connecting.
    use crate::model::custom::{Asked, WebForm};
    let mut typed = form("SPY /ES:XCME");
    typed.account = true;
    typed.address = "wss://feed.example.test/dxlink-ws".to_owned();
    typed.token = Secret("s3cret-token".to_owned());
    for market in [Market::UsStocks, Market::Futures] {
        typed.market = market;
        let (source, _) = typed.build("a", NOW).unwrap();
        let stream = stream_of(&source);
        let mut edited = WebForm::of_stream(stream);
        edited.auth = crate::model::custom::AuthKind::Message;
        assert_eq!(
            edited.settings(),
            Ok(Asked::Stream(Box::new(stream.clone()))),
            "{market:?}"
        );
    }
}

#[test]
fn a_dxfeed_source_is_known_by_its_feed_whatever_it_is_called() {
    for account in [false, true] {
        let form = DxFeedForm {
            account,
            address: "wss://feed.example.com/dxlink-ws".to_owned(),
            token: super::super::Secret("token".to_owned()),
            symbols: "SPY".to_owned(),
            ..DxFeedForm::default()
        };
        let (mut source, _) = form.build("one", 0).expect("a source");
        source.name = "Renamed".to_owned();
        assert!(is_dxfeed(&source), "{account}");
        source.connector = Connector::Push {
            token_sha256: String::new(),
            register: false,
            delete: false,
        };
        assert!(!is_dxfeed(&source), "{account}");
    }
}
