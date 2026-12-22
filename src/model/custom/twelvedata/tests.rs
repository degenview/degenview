use super::*;
use degenview_data::ingest::Ingest;
use degenview_data::rest::Pull;
use degenview_data_core::SessionCalendar;

const NOW: i64 = 1_800_000_000_000;
const KEY: &str = "k3y-1234567890";

fn form(symbols: &str) -> TwelveDataForm {
    TwelveDataForm {
        key: Secret(KEY.to_owned()),
        symbols: symbols.to_owned(),
        ..TwelveDataForm::default()
    }
}

fn request_of(source: &SourceDefinition) -> &RestSettings {
    let Connector::Rest { request, .. } = &source.connector else {
        panic!("a web API");
    };
    request
}

#[test]
fn each_symbol_is_a_source_with_one_series_of_its_own() {
    let built = form(" aapl, eur/usd\nAAPL  brk.b aapl:nasdaq ")
        .build("web-1", NOW)
        .unwrap();
    let codes: Vec<_> = built.iter().map(|(_, s)| s.code.to_string()).collect();
    assert_eq!(
        codes,
        ["TD_AAPL", "TD_EUR_USD", "TD_BRK_B", "TD_AAPL_NASDAQ"]
    );
    let names: Vec<_> = built.iter().map(|(_, s)| s.name.as_str()).collect();
    assert_eq!(names, ["AAPL", "EUR/USD", "BRK.B", "AAPL:NASDAQ"]);
    let ids: Vec<_> = built.iter().map(|(source, _)| source.id.as_str()).collect();
    assert_eq!(ids, ["web-1-1", "web-1-2", "web-1-3", "web-1-4"]);
    // A series belongs to the source made for it, and that is the only one it feeds.
    assert!(
        built
            .iter()
            .all(|(source, series)| source.id == series.source)
    );
    let sources: Vec<_> = built.iter().map(|(s, _)| s.name.as_str()).collect();
    assert_eq!(sources[0], "Twelve Data AAPL");
    assert_eq!(sources[1], "Twelve Data EUR/USD");
}

#[test]
fn what_cannot_be_a_symbol_or_a_series_is_said() {
    let error = |text: &str| form(text).build("a", NOW).unwrap_err();
    assert_eq!(error(""), TwelveDataProblem::NoSymbols);
    assert_eq!(error(" , ;"), TwelveDataProblem::NoSymbols);
    // What would change the request the symbol is written into.
    for bad in ["AAPL&outputsize=1", "A B\"", "A?b", "a=b", "A#", "^SPX"] {
        let word = bad.split_whitespace().last().unwrap().to_owned();
        assert_eq!(error(bad), TwelveDataProblem::Symbol(word), "{bad}");
    }
    // Two spellings of one series.
    assert_eq!(
        error("BRK.B BRK/B"),
        TwelveDataProblem::Twice("BRK/B".to_owned())
    );
    let long = "A".repeat(25);
    assert_eq!(error(&long), TwelveDataProblem::Symbol(long));
    let many: Vec<String> = (0..=MAX_SYMBOLS).map(|n| format!("S{n}")).collect();
    assert_eq!(error(&many.join(" ")), TwelveDataProblem::TooManySymbols);
}

#[test]
fn a_form_without_a_key_is_refused_and_the_key_is_never_in_a_definition() {
    let mut typed = form("AAPL");
    typed.key = Secret("  ".to_owned());
    assert_eq!(typed.build("a", NOW).unwrap_err(), TwelveDataProblem::NoKey);

    typed.key = Secret(format!(" {KEY}\n"));
    assert_eq!(typed.secret(), Secret(KEY.to_owned()));
    let built = typed.build("a", NOW).unwrap();
    let (source, _) = &built[0];
    assert_eq!(
        request_of(source).auth,
        Auth::Query {
            name: "apikey".to_owned()
        }
    );
    assert!(!format!("{source:?}").contains(KEY));
    assert!(!serde_json::to_string(source).unwrap().contains(KEY));
    // The key goes where the settings say, and only to Twelve Data.
    let pull = Pull::new(request_of(source), None, NOW).unwrap();
    let sent = pull.request(Some(KEY)).unwrap();
    assert!(
        sent.url
            .starts_with("https://api.twelvedata.com/time_series?")
    );
    assert!(sent.url.contains(&format!("apikey={KEY}")));
    assert_eq!(
        request_of(source).origin().as_deref(),
        Some("https://api.twelvedata.com")
    );
}

#[test]
fn the_request_asks_for_the_oldest_candles_from_the_newest_one_held() {
    let mut typed = form("EUR/USD");
    typed.length = Length::Hour;
    typed.days = "10".to_owned();
    let built = typed.build("a", NOW).unwrap();
    let (source, _) = &built[0];
    let request = request_of(source);
    assert_eq!(request.from_ms, Some(NOW - 10 * DAY_MS));
    assert_eq!(request.pagination, Pagination::None);
    assert!(!request.allow_http);
    assert_eq!(request.validate(), Ok(()));

    // The first check starts at the days of history.
    let first = Pull::new(request, None, NOW)
        .unwrap()
        .request(Some(KEY))
        .unwrap();
    // The request is a URL: what it spells with `/` and `:` it sends percent-encoded, which the
    // server reads back as written.
    let at = |ms: i64| {
        jiff::Timestamp::from_millisecond(ms)
            .unwrap()
            .to_string()
            .replace(':', "%3A")
    };
    assert_eq!(
        first.url,
        format!(
            "https://api.twelvedata.com/time_series?symbol=EUR%2FUSD&interval=1h&order=asc&outputsize=5000&timezone=UTC&start_date={}&apikey={KEY}",
            at(NOW - 10 * DAY_MS)
        )
    );
    // A later one starts at the newest candle held, which Twelve Data includes: the one still
    // forming is read again.
    let newest = 1_797_000_000_000;
    let later = Pull::new(request, Some(newest), NOW)
        .unwrap()
        .request(Some(KEY))
        .unwrap();
    assert!(
        later.url.contains(&format!("start_date={}&", at(newest))),
        "{}",
        later.url
    );
}

#[test]
fn the_length_the_market_the_days_and_the_wait_shape_the_series() {
    let mut typed = form("ES");
    typed.length = Length::Day;
    typed.market = Market::UsStocks;
    typed.days = " 30 ".to_owned();
    typed.every = " 7200 ".to_owned();
    let built = typed.build("a", NOW).unwrap();
    let (source, series) = &built[0];
    assert_eq!(series.resolution, Some(Timeframe::DAY_1));
    assert_eq!(series.calendar, SessionCalendar::UsEquities);
    assert_eq!(series.time_zone, "America/New_York");
    assert!(series.has_volume);
    let request = request_of(source);
    assert_eq!(request.every_secs, 7200);
    assert_eq!(request.from_ms, Some(NOW - 30 * DAY_MS));
    // A day's candles are dated by the exchange's own calendar, which the request cannot change.
    assert!(request.url.contains("interval=1day"));
    assert!(!request.url.contains("timezone="));
    assert_eq!(source.mapping.time_zone, "America/New_York");

    // Intraday candles are asked for in UTC, whatever the market.
    typed.length = Length::Minutes15;
    typed.market = Market::Forex;
    let built = typed.build("a", NOW).unwrap();
    let (source, series) = &built[0];
    assert!(request_of(source).url.contains("interval=15min"));
    assert!(request_of(source).url.contains("timezone=UTC"));
    assert_eq!(source.mapping.time_zone, "UTC");
    assert_eq!(series.calendar, SessionCalendar::Forex);
    // Pairs come without a traded amount.
    assert!(!series.has_volume);

    for bad in ["0", "-1", "x", "3651", "1.5"] {
        typed.days = bad.to_owned();
        assert_eq!(
            typed.build("a", NOW).unwrap_err(),
            TwelveDataProblem::Days,
            "{bad}"
        );
    }
    typed.days.clear();
    for bad in ["4", "0", "-60", "x", "86401", "1.5"] {
        typed.every = bad.to_owned();
        assert_eq!(
            typed.build("a", NOW).unwrap_err(),
            TwelveDataProblem::Every,
            "{bad}"
        );
    }
    typed.every.clear();
    assert_eq!(typed.days_asked(), Ok(Length::Minutes15.default_days()));
    assert_eq!(typed.every_asked(), Ok(900));
}

#[test]
fn every_length_asks_for_the_interval_twelve_data_spells_that_way() {
    for (length, interval, step) in [
        (Length::Minute, "1min", Timeframe::MINUTE_1),
        (Length::Minutes5, "5min", Timeframe::MINUTE_5),
        (Length::Minutes15, "15min", Timeframe::MINUTE_15),
        (Length::Minutes30, "30min", Timeframe::MINUTE_30),
        (Length::Hour, "1h", Timeframe::HOUR_1),
        (Length::Day, "1day", Timeframe::DAY_1),
    ] {
        let mut typed = form("AAPL");
        typed.length = length;
        let built = typed.build("a", NOW).unwrap();
        assert!(
            request_of(&built[0].0)
                .url
                .contains(&format!("interval={interval}&")),
            "{length:?}"
        );
        assert_eq!(built[0].1.resolution, Some(step));
        // No candle is asked for oftener than the plan could be asked, or than it is made.
        assert!(length.default_every_secs() >= MIN_EVERY_SECS);
    }
}

fn read(
    source: &SourceDefinition,
    series: &SymbolDefinition,
    body: &str,
) -> Vec<(i64, f64, Option<f64>)> {
    use degenview_data_core::{Observation, Values};
    let Connector::Rest { format, .. } = &source.connector else {
        panic!("a web API");
    };
    let mut ingest = Ingest::new(
        format,
        &source.mapping,
        &source.aliases,
        std::slice::from_ref(series),
    )
    .unwrap();
    let mut written: Vec<Observation> = Vec::new();
    let mut sink = |_: &SymbolCode, batch: &[Observation]| {
        written.extend_from_slice(batch);
        Ok::<(), ()>(())
    };
    let _ = ingest.push(body.as_bytes(), NOW, &mut sink);
    let _ = ingest.end_document(NOW, &mut sink);
    written
        .iter()
        .map(|observation| match observation.values {
            Values::Bar { close, volume, .. } => (observation.event_ms, close, volume),
            ref other => panic!("not a candle: {other:?}"),
        })
        .collect()
}

#[test]
fn an_answer_as_twelve_data_sends_it_is_read_into_the_series() {
    // The shape `time_series` answers with, as the live API sent it: numbers as text, the exchange's
    // own clock unless asked for UTC.
    let body = r#"{"meta":{"symbol":"AAPL","interval":"1min","currency":"USD","exchange_timezone":"America/New_York","exchange":"NASDAQ","mic_code":"XNGS","type":"Common Stock"},"values":[{"datetime":"2026-12-21 20:58:00","open":"341.85999","high":"342.010010","low":"341.79999","close":"342","volume":"369288"},{"datetime":"2026-12-21 20:59:00","open":"342.0050049","high":"342.15","low":"341.78000","close":"341.91000","volume":"1060320"}],"status":"ok"}"#;
    let mut typed = form("AAPL");
    typed.length = Length::Minute;
    let built = typed.build("a", NOW).unwrap();
    let (source, series) = &built[0];
    let rows = read(source, series, body);
    // 20:58 UTC on 21 December 2026.
    let at = |text: &str| text.parse::<jiff::Timestamp>().unwrap().as_millisecond();
    assert_eq!(
        rows,
        [
            (at("2026-12-21T20:58:00Z"), 342.0, Some(369_288.0)),
            (at("2026-12-21T20:59:00Z"), 341.91, Some(1_060_320.0)),
        ]
    );
}

#[test]
fn a_day_is_dated_by_the_exchange_and_a_pair_has_no_volume() {
    let day = r#"{"meta":{"symbol":"AAPL"},"values":[{"datetime":"2026-12-21","open":"336.2","high":"342.59","low":"336","close":"342.01","volume":"38697300"}],"status":"ok"}"#;
    let mut typed = form("AAPL");
    typed.length = Length::Day;
    let built = typed.build("a", NOW).unwrap();
    let rows = read(&built[0].0, &built[0].1, day);
    // Midnight in New York, which is five hours into the day in UTC in December.
    assert_eq!(
        rows,
        [(
            "2026-12-21T05:00:00Z"
                .parse::<jiff::Timestamp>()
                .unwrap()
                .as_millisecond(),
            342.01,
            Some(38_697_300.0)
        )]
    );

    let pair = r#"{"meta":{"symbol":"EUR/USD"},"values":[{"datetime":"2026-12-22 08:00:00","open":"1.06853","high":"1.07093","low":"1.06851","close":"1.07073"}],"status":"ok"}"#;
    let mut typed = form("EUR/USD");
    typed.length = Length::Hour;
    typed.market = Market::Forex;
    let built = typed.build("a", NOW).unwrap();
    let rows = read(&built[0].0, &built[0].1, pair);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].1, 1.07073);
    assert_eq!(rows[0].2, None);
}
