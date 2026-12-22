use super::*;
use crate::service::custom::{library, tests::wait_for};
use crate::service::keychain::data_secrets::DataSecrets;
use degenview_data::decode::Format;
use degenview_data::mapping::{Mapping, ValueColumns};
use degenview_data::rest::{Auth, Pagination, RestError};
use degenview_data::time::TimeFormat;
use degenview_data_core::{ConnectionState, DataKind, Range, Values};
use degenview_market::ports::series::SeriesLibrary;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

/// Answers with `replies` in order and keeps what was asked.
struct Server {
    base: String,
    asked: Arc<Mutex<Vec<String>>>,
}

fn serve(replies: Vec<String>) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    std::thread::spawn(move || {
        for reply in replies {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut request = Vec::new();
            let mut chunk = [0_u8; 4096];
            let headers_end = loop {
                if let Some(pos) = request.windows(4).position(|end| end == b"\r\n\r\n") {
                    break Some(pos + 4);
                }
                match stream.read(&mut chunk) {
                    Ok(0) | Err(_) => break None,
                    Ok(read) => request.extend_from_slice(&chunk[..read]),
                }
            };
            if let Some(headers_end) = headers_end {
                // Drain the request body before closing: Windows sends a TCP RST when a socket is
                // dropped with unread bytes still in the receive buffer (WSAECONNABORTED / 10053).
                let content_length = String::from_utf8_lossy(&request[..headers_end])
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.trim()
                            .eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                while request.len() < headers_end + content_length {
                    match stream.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(read) => request.extend_from_slice(&chunk[..read]),
                    }
                }
            }
            seen.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&request).into_owned());
            let _ = stream.write_all(reply.as_bytes());
            let _ = stream.flush();
            let _ = stream.shutdown(std::net::Shutdown::Write);
        }
    });
    Server { base, asked }
}

fn reply(status: &str, headers: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn ok(body: &str) -> String {
    reply("200 OK", "", body)
}

fn source(code: &str, settings: RestSettings) -> (SourceDefinition, SymbolDefinition) {
    let series = SymbolDefinition::new(SymbolCode::parse(code).unwrap(), code, DataKind::Ticks);
    let mut mapping = Mapping::new("t", ValueColumns::Ticks { price: "p".into() });
    mapping.time_format = TimeFormat::UnixSeconds;
    let source = SourceDefinition {
        id: code.to_owned(),
        name: code.to_owned(),
        enabled: true,
        connector: Connector::Rest {
            request: settings,
            format: Format::Json {
                rows: "/rows".to_owned(),
            },
        },
        mapping,
        aliases: Default::default(),
    };
    (source, series)
}

fn settings(url: String) -> RestSettings {
    RestSettings {
        url,
        every_secs: 3_600,
        ..RestSettings::default()
    }
}

fn run(
    source: &SourceDefinition,
    series: &SymbolDefinition,
    secret: Option<&str>,
) -> Result<Imported, ImportError> {
    let observations = library().observations().unwrap();
    pull(
        source,
        std::slice::from_ref(series),
        observations.as_ref(),
        secret,
        &Gate::default(),
    )
}

fn times(series: &SymbolDefinition) -> Vec<i64> {
    library()
        .observations()
        .unwrap()
        .read(&series.code, Range::default())
        .unwrap()
        .iter()
        .map(|observation| observation.event_ms)
        .collect()
}

#[test]
fn pages_are_followed_and_the_next_pull_asks_from_where_this_one_ended() {
    let server = serve(vec![
        reply(
            "200 OK",
            "Link: </x?page=2>; rel=\"next\"\r\n",
            r#"{"rows":[{"t":100,"p":1}]}"#,
        ),
        ok(r#"{"rows":[{"t":200,"p":2}]}"#),
        ok(r#"{"rows":[{"t":300,"p":3}]}"#),
    ]);
    let mut held = settings(format!("{}/x?since={{since}}", server.base));
    held.pagination = Pagination::LinkHeader;
    let (source, series) = source("WEB_PAGES", held);
    let imported = run(&source, &series, None).unwrap();
    assert_eq!((imported.inserted, imported.report.rows), (2, 2));
    assert_eq!(imported.sample, [r#"{"rows":[{"t":200,"p":2}]}"#]);
    run(&source, &series, None).unwrap();
    assert_eq!(times(&series), [100_000, 200_000, 300_000]);
    let asked = server.asked.lock().unwrap();
    assert!(asked[0].starts_with("GET /x?since=0 "), "{}", asked[0]);
    assert!(asked[1].starts_with("GET /x?page=2 "), "{}", asked[1]);
    assert!(asked[2].starts_with("GET /x?since=200 "), "{}", asked[2]);
}

#[test]
fn the_secret_is_sent_and_never_comes_back_out() {
    let server = serve(vec![ok(r#"{"rows":[{"t":1,"p":"Bearer k3y-k3y-k3y"}]}"#)]);
    let mut held = settings(server.base.clone());
    held.auth = Auth::Bearer;
    let (source, series) = source("WEB_ECHO", held);
    let imported = run(&source, &series, Some("k3y-k3y-k3y")).unwrap();
    let asked = server.asked.lock().unwrap()[0].to_lowercase();
    assert!(
        asked.contains("authorization: bearer k3y-k3y-k3y"),
        "{asked}"
    );
    // The price is not a number, so the row is described: without the key.
    let shown = format!("{imported:?}");
    assert!(!shown.contains("k3y"), "{shown}");
}

#[test]
fn a_redirect_to_another_server_gets_nothing() {
    let elsewhere = serve(vec![ok("{}")]);
    let server = serve(vec![reply(
        "302 Found",
        &format!("Location: {}/steal\r\n", elsewhere.base),
        "",
    )]);
    let mut held = settings(server.base.clone());
    held.auth = Auth::Bearer;
    let (source, series) = source("WEB_REDIRECT", held);
    let error = run(&source, &series, Some("k3y-k3y-k3y")).unwrap_err();
    assert!(
        matches!(error, ImportError::Rest(RestError::OtherOrigin(_))),
        "{error}"
    );
    assert!(elsewhere.asked.lock().unwrap().is_empty());
}

#[test]
fn a_posted_body_goes_with_the_request() {
    let server = serve(vec![ok(r#"{"rows":[]}"#)]);
    let mut held = settings(server.base.clone());
    held.method = Method::Post;
    held.body = r#"{"after":{since}}"#.to_owned();
    let (source, series) = source("WEB_POST", held);
    run(&source, &series, None).unwrap();
    let asked = server.asked.lock().unwrap()[0].clone();
    assert!(asked.starts_with("POST / "), "{asked}");
    assert!(
        asked
            .to_lowercase()
            .contains("content-type: application/json"),
        "{asked}"
    );
    assert!(asked.ends_with(r#"{"after":0}"#), "{asked}");
}

#[test]
fn a_source_is_asked_when_it_starts_and_says_how_it_went() {
    let supervisor = crate::service::custom::Supervisor::default();
    let state = |id: &str| supervisor.standing(id).status.state;

    let server = serve(vec![ok(r#"{"rows":[{"t":1,"p":1}]}"#)]);
    let (good, series) = source("WEB_STARTS", settings(server.base.clone()));
    supervisor.apply(std::slice::from_ref(&good), std::slice::from_ref(&series));
    wait_for(|| state(&good.id) == ConnectionState::Connected);
    assert_eq!(times(&series), [1_000]);

    let refusing = serve(vec![
        reply("401 Unauthorized", "", ""),
        ok(r#"{"rows":[]}"#),
    ]);
    let mut held = settings(refusing.base.clone());
    held.auth = Auth::Bearer;
    let (locked, series) = source("WEB_LOCKED", held);
    DataSecrets::shared()
        .save(&locked.id, &refusing.base, "wrong-key")
        .unwrap();
    supervisor.apply(std::slice::from_ref(&locked), std::slice::from_ref(&series));
    wait_for(|| state(&locked.id) == ConnectionState::AuthenticationFailed);
    assert_eq!(supervisor.standing(&locked.id).status.retry_at_ms, None);
    supervisor.read_now(&locked.id);
    wait_for(|| state(&locked.id) == ConnectionState::Connected);

    let busy = serve(vec![reply(
        "429 Too Many Requests",
        "Retry-After: 120\r\n",
        "",
    )]);
    let (limited, series) = source("WEB_LIMITED", settings(busy.base.clone()));
    supervisor.apply(
        std::slice::from_ref(&limited),
        std::slice::from_ref(&series),
    );
    wait_for(|| state(&limited.id) == ConnectionState::RateLimited);
    assert!(
        supervisor
            .standing(&limited.id)
            .status
            .retry_at_ms
            .is_some()
    );
}

#[test]
fn a_failure_among_newest_first_pages_leaves_no_gap_behind() {
    let server = serve(vec![
        reply(
            "200 OK",
            "Link: </x?page=2>; rel=\"next\"\r\n",
            r#"{"rows":[{"t":300,"p":3}]}"#,
        ),
        reply("500 Internal Server Error", "", ""),
        ok(r#"{"rows":[{"t":300,"p":3},{"t":200,"p":2}]}"#),
        ok(r#"{"rows":[]}"#),
    ]);
    let mut held = settings(format!("{}/x?since={{since}}", server.base));
    held.pagination = Pagination::LinkHeader;
    let (source, series) = source("WEB_GAP", held);
    run(&source, &series, None).unwrap_err();
    // What came stays, but nothing says the older rows are there.
    assert_eq!(times(&series), [300_000]);
    run(&source, &series, None).unwrap();
    run(&source, &series, None).unwrap();
    let asked = server.asked.lock().unwrap();
    assert!(asked[2].starts_with("GET /x?since=0 "), "{}", asked[2]);
    assert!(asked[3].starts_with("GET /x?since=300 "), "{}", asked[3]);
}

#[test]
fn a_series_behind_the_others_is_asked_for_from_where_it_stands() {
    let server = serve(vec![
        ok(r#"{"rows":[{"t":1000,"s":"WEB_AHEAD","p":1},{"t":400,"s":"WEB_BEHIND","p":2}]}"#),
        ok(r#"{"rows":[{"t":500,"s":"WEB_BEHIND","p":3}]}"#),
    ]);
    let held = settings(format!("{}/x?since={{since}}", server.base));
    let (mut source, ahead) = source("WEB_AHEAD", held);
    source.mapping.symbol = Some("s".to_owned());
    let behind = SymbolDefinition::new(
        SymbolCode::parse("WEB_BEHIND").unwrap(),
        "behind",
        DataKind::Ticks,
    );
    let series = [ahead, behind.clone()];
    let observations = library().observations().unwrap();
    for _ in 0..2 {
        pull(
            &source,
            &series,
            observations.as_ref(),
            None,
            &Gate::default(),
        )
        .unwrap();
    }
    assert_eq!(times(&behind), [400_000, 500_000]);
    let asked = server.asked.lock().unwrap();
    assert!(asked[1].starts_with("GET /x?since=400 "), "{}", asked[1]);
}

#[test]
fn a_row_that_stays_refused_does_not_hold_the_reading_back_for_good() {
    let body = r#"{"rows":[{"t":100,"p":1},{"t":150,"p":"no"},{"t":200,"p":2}]}"#;
    let server = serve(vec![ok(body), ok(body), ok(r#"{"rows":[]}"#)]);
    let held = settings(format!("{}/x?since={{since}}", server.base));
    let (source, series) = source("WEB_REFUSED", held);
    for _ in 0..3 {
        run(&source, &series, None).unwrap();
    }
    let asked = server.asked.lock().unwrap();
    // Asked for once more, and then past it.
    assert!(asked[1].starts_with("GET /x?since=0 "), "{}", asked[1]);
    assert!(asked[2].starts_with("GET /x?since=200 "), "{}", asked[2]);
}

fn twelve_data(
    symbol: &str,
    length: crate::model::custom::TwelveDataLength,
) -> (SourceDefinition, SymbolDefinition) {
    use crate::model::custom::{Secret, TwelveDataForm};
    let form = TwelveDataForm {
        key: Secret("td-k3y-1234567".to_owned()),
        symbols: symbol.to_owned(),
        length,
        ..TwelveDataForm::default()
    };
    let mut built = form.build("web-td", crate::clock::now_ms()).unwrap();
    built.remove(0)
}

fn closes(series: &SymbolDefinition) -> Vec<(i64, f64)> {
    library()
        .observations()
        .unwrap()
        .read(&series.code, Range::default())
        .unwrap()
        .iter()
        .map(|observation| match observation.values {
            Values::Bar { close, .. } => (observation.event_ms, close),
            ref other => panic!("not a candle: {other:?}"),
        })
        .collect()
}

#[test]
fn a_twelve_data_source_asks_from_its_newest_candle_and_takes_the_one_still_forming_again() {
    use crate::model::custom::TwelveDataLength;
    let candle = |time: &str, close: &str| {
        format!(
            r#"{{"datetime":"{time}","open":"10","high":"12","low":"9","close":"{close}","volume":"100"}}"#
        )
    };
    let first = format!(
        r#"{{"meta":{{"symbol":"WEBTD"}},"values":[{},{}],"status":"ok"}}"#,
        candle("2026-12-21 20:58:00", "10.5"),
        candle("2026-12-21 20:59:00", "10.6")
    );
    // The second answer starts at the newest candle held, now closed at another price, and goes on.
    let second = format!(
        r#"{{"meta":{{"symbol":"WEBTD"}},"values":[{},{}],"status":"ok"}}"#,
        candle("2026-12-21 20:59:00", "10.8"),
        candle("2026-12-21 21:00:00", "10.9")
    );
    let server = serve(vec![ok(&first), ok(&second)]);
    let (mut source, series) = twelve_data("WEBTD", TwelveDataLength::Minute);
    let Connector::Rest { request, .. } = &mut source.connector else {
        panic!("a web API");
    };
    // The same request, to a server of ours.
    request.url = request.url.replace(
        "https://api.twelvedata.com/time_series",
        &format!("{}/time_series", server.base),
    );
    let secret = Some("td-k3y-1234567");
    run(&source, &series, secret).unwrap();
    let at = |text: &str| text.parse::<jiff::Timestamp>().unwrap().as_millisecond();
    assert_eq!(
        closes(&series),
        [
            (at("2026-12-21T20:58:00Z"), 10.5),
            (at("2026-12-21T20:59:00Z"), 10.6)
        ]
    );
    run(&source, &series, secret).unwrap();
    assert_eq!(
        closes(&series),
        [
            (at("2026-12-21T20:58:00Z"), 10.5),
            (at("2026-12-21T20:59:00Z"), 10.8),
            (at("2026-12-21T21:00:00Z"), 10.9)
        ]
    );
    let asked = server.asked.lock().unwrap();
    assert!(
        asked[0].starts_with("GET /time_series?symbol=WEBTD&interval=1min&order=asc&outputsize=5000&timezone=UTC&start_date="),
        "{}",
        asked[0]
    );
    assert!(asked[0].contains("&apikey=td-k3y-1234567 "), "{}", asked[0]);
    assert!(
        asked[1].contains("&start_date=2026-12-21T20%3A59%3A00Z&apikey="),
        "{}",
        asked[1]
    );
}

#[test]
fn twelve_data_refusing_the_key_or_the_plan_is_told_apart() {
    use crate::model::custom::TwelveDataLength;
    let server = serve(vec![
        reply(
            "401 Unauthorized",
            "",
            r#"{"code":401,"message":"**apikey** parameter is incorrect","status":"error"}"#,
        ),
        reply(
            "429 Too Many Requests",
            "",
            r#"{"code":429,"message":"run out of API credits for the current minute","status":"error"}"#,
        ),
        reply(
            "400 Bad Request",
            "",
            r#"{"code":400,"message":"No data is available on the specified dates.","status":"error"}"#,
        ),
    ]);
    let (mut source, series) = twelve_data("WEBTDERR", TwelveDataLength::Hour);
    let Connector::Rest { request, .. } = &mut source.connector else {
        panic!("a web API");
    };
    request.url = request.url.replace(
        "https://api.twelvedata.com/time_series",
        &format!("{}/time_series", server.base),
    );
    let secret = Some("td-k3y-1234567");
    assert!(matches!(
        run(&source, &series, secret).unwrap_err(),
        ImportError::Rest(RestError::Unauthorized(401))
    ));
    assert!(matches!(
        run(&source, &series, secret).unwrap_err(),
        ImportError::Rest(RestError::RateLimited { .. })
    ));
    assert!(matches!(
        run(&source, &series, secret).unwrap_err(),
        ImportError::Rest(RestError::Status(400))
    ));
    assert!(closes(&series).is_empty());
}

#[test]
#[ignore = "needs the network: Twelve Data, with its public demo key (AAPL only)"]
fn live_the_twelve_data_preset_reads_daily_and_intraday_candles_of_a_demo_symbol() {
    use crate::model::custom::TwelveDataLength;
    for (length, step_ms) in [
        (TwelveDataLength::Day, 24 * 60 * 60 * 1000),
        (TwelveDataLength::Minute, 60 * 1000),
    ] {
        let (source, series) = twelve_data("AAPL", length);
        // The code is the same for both lengths, so each starts from an empty series.
        library()
            .observations()
            .unwrap()
            .clear(&series.code)
            .unwrap();
        run(&source, &series, Some("demo")).unwrap();
        let held = closes(&series);
        assert!(held.len() >= 2, "{length:?}: {held:?}");
        assert!(
            held.windows(2).all(|pair| pair[1].0 - pair[0].0 >= step_ms),
            "{length:?} candles are at least {step_ms} ms apart: {held:?}"
        );
        assert!(held.iter().all(|(_, close)| *close > 1.0), "{held:?}");
    }
}
