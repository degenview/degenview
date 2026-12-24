use super::*;
use crate::service::custom::{HistoryFailure, Supervisor, library, tests::wait_for};
use degenview_data::decode::Format;
use degenview_data::mapping::{Mapping, ValueColumns};
use degenview_data::rest::{Auth, RestSettings};
use degenview_data::stream::{Backfill, Heartbeat, Reply};
use degenview_data::time::TimeFormat;
use degenview_data_core::{ConnectionState, DataKind, Range};
use degenview_market::ports::series::SeriesLibrary;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Mutex;

/// What one connection is sent, after what it says has been read.
struct Script {
    reads: usize,
    sends: Vec<String>,
    /// Whether the server then hangs up, rather than waiting for the client to.
    closes: bool,
    /// What it sends once the client has said one thing more, which it has been left a while to say
    /// too early: a server that wants the client to wait for its word.
    after: Vec<String>,
}

struct Server {
    url: String,
    /// What the clients said, and the headers they came with.
    heard: Arc<Mutex<Vec<String>>>,
}

#[allow(clippy::result_large_err)]
fn serve(scripts: Vec<Script>) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let heard = Arc::new(Mutex::new(Vec::new()));
    let seen = heard.clone();
    std::thread::spawn(move || {
        for script in scripts {
            let Ok((stream, _)) = listener.accept() else {
                return;
            };
            let headers = seen.clone();
            let mut socket = tungstenite::accept_hdr(
                stream,
                |request: &tungstenite::handshake::server::Request, response| {
                    if let Some(value) = request.headers().get("authorization") {
                        let value = value.to_str().unwrap_or_default().to_owned();
                        headers.lock().unwrap().push(value);
                    }
                    Ok(response)
                },
            )
            .unwrap();
            for _ in 0..script.reads {
                let said = socket.read().unwrap().into_text().unwrap().to_string();
                seen.lock().unwrap().push(said);
            }
            if !script.after.is_empty() {
                // Nothing may come before the server has spoken.
                socket
                    .get_mut()
                    .set_read_timeout(Some(Duration::from_millis(400)))
                    .unwrap();
                assert!(matches!(socket.read(), Err(tungstenite::Error::Io(_))));
                socket.get_mut().set_read_timeout(None).unwrap();
            }
            for message in script.sends {
                socket.send(Message::text(message)).unwrap();
            }
            if !script.after.is_empty() {
                let said = socket.read().unwrap().into_text().unwrap().to_string();
                seen.lock().unwrap().push(said);
                for message in script.after {
                    socket.send(Message::text(message)).unwrap();
                }
            }
            if script.closes {
                let _ = socket.close(None);
            }
            // Until the client is done with it.
            while socket.read().is_ok() {}
        }
    });
    Server { url, heard }
}

/// What a server that wants to hear from the client is sent: the opening message, then a second
/// one before it says anything itself.
fn script_after_heartbeat(sends: &[&str]) -> Script {
    Script {
        reads: 2,
        ..script(sends, false)
    }
}

fn script(sends: &[&str], closes: bool) -> Script {
    Script {
        reads: 1,
        sends: sends.iter().map(|&text| text.to_owned()).collect(),
        closes,
        after: Vec::new(),
    }
}

fn source(code: &str, url: &str) -> (SourceDefinition, SymbolDefinition) {
    let series = SymbolDefinition::new(SymbolCode::parse(code).unwrap(), code, DataKind::Ticks);
    let mut mapping = Mapping::new("t", ValueColumns::Ticks { price: "p".into() });
    mapping.time_format = TimeFormat::UnixSeconds;
    let source = SourceDefinition {
        id: code.to_owned(),
        name: code.to_owned(),
        enabled: true,
        connector: Connector::Stream {
            stream: Box::new(StreamSettings {
                url: url.to_owned(),
                send: vec!["subscribe".to_owned()],
                ..StreamSettings::default()
            }),
            format: Format::Ndjson,
        },
        mapping,
        aliases: Default::default(),
    };
    (source, series)
}

fn stream_of(source: &mut SourceDefinition) -> &mut StreamSettings {
    match &mut source.connector {
        Connector::Stream { stream, .. } => stream,
        _ => unreachable!(),
    }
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
fn a_saved_source_is_connected_once_for_each_save() {
    let server = serve(vec![
        script(&[r#"{"t":100,"p":1}"#], false),
        script(&[r#"{"t":200,"p":2}"#], false),
    ]);
    let (source, series) = source("SOCK_SAVED", &server.url);
    let supervisor = Supervisor::default();
    let (sources, held) = (std::slice::from_ref(&source), std::slice::from_ref(&series));
    supervisor.apply_saved(&source.id, sources, held);
    wait_for(|| times(&series) == [100_000]);
    // Saved again, as after a new secret: one fresh connection, and nothing was interrupted.
    supervisor.apply_saved(&source.id, sources, held);
    wait_for(|| times(&series) == [100_000, 200_000]);
    assert!(supervisor.standing(&source.id).gaps.is_none());
    assert_eq!(*server.heard.lock().unwrap(), ["subscribe", "subscribe"]);
    supervisor.apply(&[], &[]);
}

#[test]
fn what_a_stream_sends_is_stored_and_a_dropped_connection_is_made_again() {
    let server = serve(vec![
        script(&[r#"{"ok":true}"#, r#"{"t":100,"p":1}"#], true),
        script(&[r#"[{"t":200,"p":2},{"t":300,"p":3}]"#], false),
    ]);
    let (source, series) = source("SOCK_LIVE", &server.url);
    let supervisor = Supervisor::default();
    supervisor.apply(std::slice::from_ref(&source), std::slice::from_ref(&series));
    wait_for(|| times(&series) == [100_000, 200_000, 300_000]);
    wait_for(|| supervisor.standing(&source.id).status.state == ConnectionState::Connected);
    // The report is published after the rows are stored.
    wait_for(|| {
        let imported = supervisor.standing(&source.id).last_import;
        imported.is_some_and(|imported| imported.report.accepted == 3)
    });
    let standing = supervisor.standing(&source.id);
    assert_eq!(standing.gaps.map(|gaps| gaps.count), Some(1));
    assert_eq!(*server.heard.lock().unwrap(), ["subscribe", "subscribe"]);
    // Stopping ends the connection.
    supervisor.apply(&[], &[]);
}

#[test]
fn a_secret_is_sent_to_the_server_and_kept_out_of_what_it_echoes() {
    let server = serve(vec![script(
        &[r#"{"error":"bad key s3cret-key"}"#, r#"{"t":100,"p":1}"#],
        false,
    )]);
    let (mut source, series) = source("SOCK_SECRET", &server.url);
    stream_of(&mut source).auth = Auth::Bearer;
    let observations = library().observations().unwrap();
    let gate = Arc::new(Gate::default());
    let all = std::slice::from_ref(&series);
    let mut reception = Reception::new(&source, all, &observations, &gate).unwrap();
    let mut said = Vec::new();
    let ended = reception.connection(Some("s3cret-key"), &mut |heard| match heard {
        Heard::Said(text) => {
            said.push(text);
            true
        }
        Heard::Data(_) => false,
        _ => true,
    });
    assert!(matches!(ended, ImportError::Stopped), "{ended}");
    assert_eq!(said, [r#"{"error":"bad key •••"}"#]);
    assert_eq!(
        *server.heard.lock().unwrap(),
        ["Bearer s3cret-key", "subscribe"]
    );
    assert_eq!(times(&series), [100_000]);
}

/// A server that answers every request with `body`.
fn answering(body: &'static str) -> String {
    let history = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", history.local_addr().unwrap());
    std::thread::spawn(move || {
        while let Ok((mut stream, _)) = history.accept() {
            let _ = stream.read(&mut [0_u8; 4096]);
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    address
}

#[test]
fn a_history_with_a_refused_row_leaves_the_gap_open() {
    let address = answering(r#"[{"t":50,"p":"none"},{"t":60,"p":1}]"#);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let (again, more) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut socket = tungstenite::accept(stream).unwrap();
        let _ = socket.read();
        socket.send(Message::text(r#"{"t":100,"p":1}"#)).unwrap();
        more.recv().unwrap();
        socket.send(Message::text(r#"{"t":200,"p":1}"#)).unwrap();
        while socket.read().is_ok() {}
    });
    let (mut source, series) = source("SOCK_REFUSED", &url);
    stream_of(&mut source).backfill = Some(Backfill {
        request: RestSettings {
            url: format!("{address}/h?since={{since}}"),
            ..RestSettings::default()
        },
        format: Format::Json {
            rows: String::new(),
        },
    });
    let supervisor = Supervisor::default();
    supervisor.apply(std::slice::from_ref(&source), std::slice::from_ref(&series));
    wait_for(|| supervisor.standing(&source.id).history_failure == Some(HistoryFailure::Unread(1)));
    again.send(()).unwrap();
    wait_for(|| times(&series).contains(&200_000));
    // Marked, if at all, right after the rows are written.
    std::thread::sleep(std::time::Duration::from_millis(200));
    let observations = library().observations().unwrap();
    assert_eq!(observations.checkpoint(&series.code).unwrap(), None);
    supervisor.apply(&[], &[]);
}

#[test]
fn the_history_fills_what_the_stream_did_not_send() {
    let history = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", history.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    std::thread::spawn(move || {
        while let Ok((mut stream, _)) = history.accept() {
            let mut request = [0_u8; 4096];
            let read = stream.read(&mut request).unwrap_or(0);
            seen.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&request[..read]).into_owned());
            let body = r#"[{"t":50,"p":1},{"t":100,"p":1}]"#;
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    let server = serve(vec![script(&[r#"{"t":100,"p":1}"#], false)]);
    let (mut source, series) = source("SOCK_HISTORY", &server.url);
    stream_of(&mut source).backfill = Some(Backfill {
        request: RestSettings {
            url: format!("{address}/h?since={{since}}"),
            ..RestSettings::default()
        },
        format: Format::Json {
            rows: String::new(),
        },
    });
    let supervisor = Supervisor::default();
    supervisor.apply(std::slice::from_ref(&source), std::slice::from_ref(&series));
    wait_for(|| times(&series) == [50_000, 100_000]);
    wait_for(|| supervisor.standing(&source.id).status.state == ConnectionState::Connected);
    assert_eq!(asked.lock().unwrap().len(), 1);
    supervisor.apply(&[], &[]);
}

#[test]
fn a_first_look_gives_the_rows_and_says_what_came_when_there_were_none() {
    let server = serve(vec![
        script(
            &[
                r#"{"result":null,"id":1}"#,
                r#"{"p":1,"t":100}"#,
                r#"{"p":2,"t":200}"#,
            ],
            true,
        ),
        script(&[r#""unknown channel""#], true),
    ]);
    let (mut source, _) = source("SOCK_LOOK", &server.url);
    let settings = stream_of(&mut source).clone();
    assert_eq!(
        sample(&settings, None).unwrap(),
        b"{\"p\":1,\"t\":100}\n{\"p\":2,\"t\":200}\n"
    );
    assert!(matches!(
        sample(&settings, None),
        Err(ImportError::NoRows(Some(said))) if said.contains("unknown channel")
    ));
}

/// Settings that sign in with `subscribe` and subscribe with `feed` once the server says so.
fn waits_for_authorized(source: &mut SourceDefinition) {
    let stream = stream_of(source);
    stream.then = vec!["feed".to_owned()];
    stream.after = Some(Reply {
        pointer: "/state".to_owned(),
        equals: "AUTHORIZED".to_owned(),
    });
}

fn after_authorized(rows: &[&str]) -> Script {
    Script {
        after: rows.iter().map(|&row| row.to_owned()).collect(),
        ..script(&[r#"{"type":"AUTH_STATE","state":"AUTHORIZED"}"#], false)
    }
}

#[test]
fn a_first_look_waits_for_the_reply_before_it_subscribes() {
    // The test connection a person presses before saving must go through the same sign-in, or a
    // server that wants the wait never answers it.
    let rows = [
        r#"{"p":1,"t":100}"#,
        r#"{"p":2,"t":200}"#,
        r#"{"p":3,"t":300}"#,
    ];
    let server = serve(vec![after_authorized(&rows)]);
    let (mut source, _) = source("SOCK_LOOK_WAIT", &server.url);
    waits_for_authorized(&mut source);
    let settings = stream_of(&mut source).clone();
    assert_eq!(
        sample(&settings, None).unwrap(),
        b"{\"p\":1,\"t\":100}\n{\"p\":2,\"t\":200}\n{\"p\":3,\"t\":300}\n"
    );
    assert_eq!(*server.heard.lock().unwrap(), ["subscribe", "feed"]);
}

#[test]
fn a_connection_made_again_waits_for_the_reply_again() {
    // What was waited for once is not remembered: each connection signs in before it subscribes.
    let server = serve(vec![
        Script {
            closes: true,
            ..after_authorized(&[r#"{"t":100,"p":1}"#])
        },
        after_authorized(&[r#"{"t":200,"p":2}"#]),
    ]);
    let (mut source, series) = source("SOCK_WAIT_AGAIN", &server.url);
    waits_for_authorized(&mut source);
    let supervisor = Supervisor::default();
    supervisor.apply(std::slice::from_ref(&source), std::slice::from_ref(&series));
    wait_for(|| times(&series) == [100_000, 200_000]);
    assert_eq!(
        *server.heard.lock().unwrap(),
        ["subscribe", "feed", "subscribe", "feed"]
    );
    supervisor.apply(&[], &[]);
}

#[test]
fn a_history_answered_in_parts_is_asked_for_until_it_arrives() {
    let part = |inserted| Imported {
        report: Default::default(),
        inserted,
        replaced: 0,
        sample: Vec::new(),
    };
    let ask_for = |reach, answers: &[(u64, i64)]| {
        let mut answers = answers.iter();
        let mut asked = 0;
        let inserted = whole_history(reach, || {
            asked += 1;
            let (inserted, brought) = *answers.next().unwrap();
            Ok((part(inserted), Some(brought)))
        })
        .unwrap();
        (asked, inserted)
    };
    // Until it reaches where listening took over.
    assert_eq!(ask_for(30, &[(10, 10), (10, 20), (10, 30)]), (3, 30));
    // Or until there is no more to give.
    assert_eq!(ask_for(30, &[(10, 10), (0, 10)]), (2, 10));
}

#[test]
fn a_heartbeat_is_sent_while_connected_and_before_the_server_has_said_anything() {
    // The server waits for the heartbeat to speak, as one that closes a silent client would.
    let server = serve(vec![script_after_heartbeat(&[r#"{"t":100,"p":1}"#])]);
    let (mut source, series) = source("SOCK_BEAT", &server.url);
    stream_of(&mut source).heartbeat = Some(Heartbeat {
        message: "beat".to_owned(),
        every_secs: 1,
    });
    let supervisor = Supervisor::default();
    supervisor.apply(std::slice::from_ref(&source), std::slice::from_ref(&series));
    wait_for(|| times(&series) == [100_000]);
    assert_eq!(*server.heard.lock().unwrap(), ["subscribe", "beat"]);
    supervisor.apply(&[], &[]);
}

#[test]
fn a_stream_without_a_heartbeat_sends_nothing_besides_what_it_opens_with() {
    let server = serve(vec![script(&[r#"{"t":100,"p":1}"#], false)]);
    let (source, series) = source("SOCK_NOBEAT", &server.url);
    let supervisor = Supervisor::default();
    supervisor.apply(std::slice::from_ref(&source), std::slice::from_ref(&series));
    wait_for(|| times(&series) == [100_000]);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(*server.heard.lock().unwrap(), ["subscribe"]);
    supervisor.apply(&[], &[]);
}

/// dxFeed's public demo (US stocks, about 15 minutes late, no sign-in). Its server closes a client
/// that sends nothing for 60 seconds, whatever data it has sent, so a stream with no heartbeat is
/// cut once a minute and one with a heartbeat is not.
const DXFEED_DEMO: &str = "wss://demo.dxfeed.com/market-data/dxlink-ws";

fn dxfeed(code: &str, heartbeat: bool) -> (SourceDefinition, SymbolDefinition) {
    let mut series =
        SymbolDefinition::new(SymbolCode::parse(code).unwrap(), code, DataKind::Candles);
    series.resolution = Some(degenview_market_core::Timeframe::MINUTE_5);
    series.has_volume = true;
    let mut mapping = Mapping::new(
        "time",
        ValueColumns::Candles {
            open: "open".into(),
            high: "high".into(),
            low: "low".into(),
            close: "close".into(),
            volume: Some("volume".into()),
        },
    );
    mapping.time_format = TimeFormat::UnixMillis;
    mapping.symbol = Some("eventSymbol".to_owned());
    let from = crate::clock::now_ms() - 24 * 60 * 60 * 1000;
    let send = [
        r#"{"channel":0,"type":"SETUP","version":"0.1-degenview","keepaliveTimeout":60,"acceptKeepaliveTimeout":60}"#.to_owned(),
        r#"{"channel":1,"type":"CHANNEL_REQUEST","service":"FEED","parameters":{"contract":"AUTO"}}"#.to_owned(),
        r#"{"channel":1,"type":"FEED_SETUP","acceptAggregationPeriod":1,"acceptDataFormat":"FULL"}"#.to_owned(),
        format!(
            r#"{{"channel":1,"type":"FEED_SUBSCRIPTION","add":[{{"type":"Candle","symbol":"SPY{{=5m}}","fromTime":{from}}}]}}"#
        ),
    ]
    .to_vec();
    let source = SourceDefinition {
        id: code.to_owned(),
        name: code.to_owned(),
        enabled: true,
        connector: Connector::Stream {
            stream: Box::new(StreamSettings {
                url: DXFEED_DEMO.to_owned(),
                send,
                rows: "/data".to_owned(),
                silence_secs: 0,
                heartbeat: heartbeat.then(|| Heartbeat {
                    message: r#"{"channel":0,"type":"KEEPALIVE"}"#.to_owned(),
                    every_secs: 20,
                }),
                ..StreamSettings::default()
            }),
            format: Format::Ndjson,
        },
        mapping,
        aliases: [("SPY{=5m}".to_owned(), series.code.clone())].into(),
    };
    (source, series)
}

/// Watches a dxFeed demo stream for 75 seconds and says how many times it was cut.
fn dxfeed_gaps(code: &str, heartbeat: bool) -> (usize, u64) {
    let (source, series) = dxfeed(code, heartbeat);
    let supervisor = Supervisor::default();
    supervisor.apply(std::slice::from_ref(&source), std::slice::from_ref(&series));
    wait_for(|| times(&series).len() > 100);
    let held = times(&series).len();
    std::thread::sleep(Duration::from_secs(75));
    let cuts = supervisor
        .standing(&source.id)
        .gaps
        .map_or(0, |gaps| gaps.count);
    supervisor.apply(&[], &[]);
    (held, cuts)
}

#[test]
#[ignore = "needs the network: dxFeed's public demo"]
fn live_dxfeed_demo_stays_connected_past_its_minute_with_a_heartbeat() {
    let (held, cuts) = dxfeed_gaps("DXDEMO_BEAT", true);
    assert!(held > 100, "history arrived: {held}");
    assert_eq!(cuts, 0, "never cut");
}

#[test]
#[ignore = "needs the network: dxFeed's public demo"]
fn live_dxfeed_demo_cuts_a_silent_client_after_a_minute() {
    let (held, cuts) = dxfeed_gaps("DXDEMO_QUIET", false);
    assert!(held > 100, "history arrived: {held}");
    assert!(cuts >= 1, "the server closes it: {cuts}");
}

#[test]
#[ignore = "needs the network: dxFeed's public demo"]
fn live_the_dxfeed_preset_fills_a_series_for_every_candle_length() {
    use crate::model::custom::{DxFeedForm, DxFeedLength};
    let supervisor = Supervisor::default();
    let mut all = Vec::new();
    // One symbol for each length, as the series are named by symbol alone. The demo knows these.
    for (length, symbol, minutes) in [
        (DxFeedLength::Minute, "SPY", 1),
        (DxFeedLength::Minutes5, "AAPL", 5),
        (DxFeedLength::Minutes15, "MSFT", 15),
        (DxFeedLength::Hour, "TSLA", 60),
        (DxFeedLength::Day, "AMZN", 1440),
    ] {
        let form = DxFeedForm {
            symbols: symbol.to_owned(),
            length,
            days: "10".to_owned(),
            ..DxFeedForm::default()
        };
        let (source, series) = form
            .build(&format!("stream-{symbol}"), crate::clock::now_ms())
            .unwrap();
        all.push((source, series.into_iter().next().unwrap(), minutes));
    }
    let sources: Vec<_> = all.iter().map(|(source, ..)| source.clone()).collect();
    let series: Vec<_> = all.iter().map(|(_, series, _)| series.clone()).collect();
    supervisor.apply(&sources, &series);
    for (_, series, minutes) in &all {
        wait_for(|| times(series).len() >= 3);
        let held = times(series);
        let step = i64::from(*minutes) * 60_000;
        assert!(
            held.windows(2).all(|pair| pair[1] - pair[0] >= step),
            "{} candles are at least {minutes} minutes apart: {held:?}",
            series.code
        );
    }
    supervisor.apply(&[], &[]);
}

#[test]
#[ignore = "needs the network: dxFeed's public demo"]
fn live_the_dxfeed_preset_reads_every_row_dxfeed_sends_including_the_snapshot_markers() {
    use crate::model::custom::{DxFeedForm, DxFeedLength};
    let form = DxFeedForm {
        symbols: "SPY, AAPL".to_owned(),
        length: DxFeedLength::Minute,
        days: "2".to_owned(),
        ..DxFeedForm::default()
    };
    let (source, series) = form
        .build("stream-markers", crate::clock::now_ms())
        .unwrap();
    let supervisor = Supervisor::default();
    supervisor.apply(std::slice::from_ref(&source), &series);
    for each in &series {
        wait_for(|| times(each).len() >= 100);
    }
    // Long enough for each symbol's snapshot to end and its marker to arrive.
    std::thread::sleep(Duration::from_secs(10));
    let report = supervisor
        .standing(&source.id)
        .last_import
        .expect("rows were written")
        .report;
    eprintln!(
        "rows {} accepted {} empty {} rejected {} skipped {} errors {:?}",
        report.rows, report.accepted, report.empty, report.rejected, report.skipped, report.errors
    );
    assert_eq!(report.rejected, 0, "{:?}", report.errors);
    supervisor.apply(&[], &[]);
}

#[test]
fn what_a_server_said_before_hanging_up_without_rows_is_why_it_closed() {
    // As a server that takes its sign-in in messages refuses one.
    let refusal = r#"{"type":"ERROR","error":"UNAUTHORIZED","message":"Token is not valid"}"#;
    let server = serve(vec![script(&[refusal], true)]);
    let (source, series) = source("SOCK_REFUSAL", &server.url);
    let supervisor = Supervisor::default();
    supervisor.apply(std::slice::from_ref(&source), std::slice::from_ref(&series));
    wait_for(|| supervisor.standing(&source.id).status.state == ConnectionState::Reconnecting);
    let detail = supervisor.standing(&source.id).status.detail.unwrap();
    assert!(detail.contains("Token is not valid"), "{detail}");
    supervisor.apply(&[], &[]);
}

#[test]
fn a_server_that_hangs_up_after_rows_is_not_blamed_on_what_it_said_first() {
    let server = serve(vec![script(
        &[r#"{"hello":1}"#, r#"{"t":100,"p":1}"#],
        true,
    )]);
    let (source, series) = source("SOCK_LATE_CLOSE", &server.url);
    let supervisor = Supervisor::default();
    supervisor.apply(std::slice::from_ref(&source), std::slice::from_ref(&series));
    wait_for(|| supervisor.standing(&source.id).status.state == ConnectionState::Reconnecting);
    let detail = supervisor.standing(&source.id).status.detail.unwrap();
    assert!(!detail.contains("hello"), "{detail}");
    supervisor.apply(&[], &[]);
}

#[test]
fn what_waits_for_the_servers_reply_is_sent_after_it_and_not_before() {
    // As a server that takes no subscription before it has accepted the sign-in.
    let server = serve(vec![Script {
        after: vec![r#"{"t":100,"p":1}"#.to_owned()],
        ..script(&[r#"{"type":"AUTH_STATE","state":"AUTHORIZED"}"#], false)
    }]);
    let (mut source, series) = source("SOCK_WAIT", &server.url);
    let stream = stream_of(&mut source);
    stream.then = vec!["feed".to_owned()];
    stream.after = Some(Reply {
        pointer: "/state".to_owned(),
        equals: "AUTHORIZED".to_owned(),
    });
    let supervisor = Supervisor::default();
    supervisor.apply(std::slice::from_ref(&source), std::slice::from_ref(&series));
    wait_for(|| times(&series) == [100_000]);
    assert_eq!(*server.heard.lock().unwrap(), ["subscribe", "feed"]);
    supervisor.apply(&[], &[]);
}

/// A server that behaves as Tastytrade's dxLink does: it takes a channel only after it has accepted
/// the token, answers one asked for early with "AUTH step missing" and hangs up, ends a snapshot
/// with an event whose prices are all "NaN", and answers FEED_SETUP only for what it was asked.
fn serve_tastytrade(token: &'static str, candles: Vec<i64>) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let log = Arc::new(Mutex::new(Vec::new()));
    let seen = log.clone();
    std::thread::spawn(move || {
        let Ok((stream, _)) = listener.accept() else {
            return;
        };
        let mut socket = tungstenite::accept(stream).unwrap();
        let mut authorized = false;
        let say = |socket: &mut tungstenite::WebSocket<std::net::TcpStream>, text: String| {
            socket.send(Message::text(text)).unwrap();
        };
        // The token is checked while the client goes on talking: it is accepted a moment after AUTH.
        socket
            .get_mut()
            .set_read_timeout(Some(Duration::from_millis(20)))
            .unwrap();
        let mut accepting: Option<Instant> = None;
        loop {
            if accepting.is_some_and(|at| Instant::now() >= at) {
                accepting = None;
                authorized = true;
                say(
                    &mut socket,
                    r#"{"type":"AUTH_STATE","channel":0,"state":"AUTHORIZED","userId":"u"}"#.into(),
                );
            }
            let message = match socket.read() {
                Ok(message) => message,
                Err(tungstenite::Error::Io(error))
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    continue;
                }
                Err(_) => break,
            };
            // A close or a ping from the client is not for it to answer.
            let Message::Text(text) = message else {
                continue;
            };
            let value: serde_json::Value = serde_json::from_str(text.as_str()).unwrap();
            let kind = value["type"].as_str().unwrap_or_default().to_owned();
            seen.lock().unwrap().push(kind.clone());
            match kind.as_str() {
                "SETUP" => {
                    say(
                        &mut socket,
                        r#"{"type":"SETUP","channel":0,"version":"0.1"}"#.into(),
                    );
                    say(
                        &mut socket,
                        r#"{"type":"AUTH_STATE","channel":0,"state":"UNAUTHORIZED"}"#.into(),
                    );
                }
                "AUTH" if value["token"] == token => {
                    accepting = Some(Instant::now() + Duration::from_millis(150));
                }
                "AUTH" => {
                    say(
                        &mut socket,
                        r#"{"type":"ERROR","channel":0,"error":"UNAUTHORIZED","message":"Token is not valid"}"#
                            .into(),
                    );
                    break;
                }
                "CHANNEL_REQUEST" if !authorized => {
                    say(
                        &mut socket,
                        r#"{"type":"ERROR","channel":0,"error":"UNAUTHORIZED","message":"AUTH step missing"}"#
                            .into(),
                    );
                    let _ = socket.close(None);
                    break;
                }
                "CHANNEL_REQUEST" => say(
                    &mut socket,
                    r#"{"type":"CHANNEL_OPENED","channel":1,"service":"FEED"}"#.into(),
                ),
                "FEED_SETUP" => {
                    seen.lock()
                        .unwrap()
                        .push(format!("aggregation {}", value["acceptAggregationPeriod"]));
                    say(
                        &mut socket,
                        r#"{"type":"FEED_CONFIG","channel":1,"dataFormat":"FULL"}"#.into(),
                    );
                }
                "FEED_SUBSCRIPTION" => {
                    let symbol = value["add"][0]["symbol"].as_str().unwrap().to_owned();
                    let candle = |time: i64, price: f64| {
                        format!(
                            r#"{{"eventType":"Candle","eventSymbol":"{symbol}","eventFlags":0,"time":{time},"open":{price},"high":{price},"low":{price},"close":{price},"volume":5.0}}"#
                        )
                    };
                    let mut data: Vec<String> = candles
                        .iter()
                        .map(|time| candle(*time, 28_000.25))
                        .collect();
                    // The marker that ends the snapshot: flags 10, every price NaN.
                    data.push(format!(
                        r#"{{"eventType":"Candle","eventSymbol":"{symbol}","eventFlags":10,"time":{},"open":"NaN","high":"NaN","low":"NaN","close":"NaN","volume":"NaN"}}"#,
                        candles[0] - 60_000
                    ));
                    say(
                        &mut socket,
                        format!(
                            r#"{{"type":"FEED_DATA","channel":1,"data":[{}]}}"#,
                            data.join(",")
                        ),
                    );
                }
                _ => {}
            }
        }
        while socket.read().is_ok() {}
    });
    (url, log)
}

#[test]
fn the_dxfeed_preset_connects_to_a_server_that_wants_the_sign_in_accepted_first() {
    use crate::model::custom::{DxFeedForm, DxFeedLength, DxFeedMarket, Secret};
    use crate::service::keychain::data_secrets::DataSecrets;
    let now = crate::clock::now_ms() / 60_000 * 60_000;
    let candles: Vec<i64> = (1..=5).map(|back| now - back * 60_000).collect();
    let (url, log) = serve_tastytrade("tasty-token", candles);
    let form = DxFeedForm {
        account: true,
        address: url,
        token: Secret("tasty-token".to_owned()),
        symbols: "/NQH27:XCME".to_owned(),
        length: DxFeedLength::Minute,
        market: DxFeedMarket::Futures,
        ..DxFeedForm::default()
    };
    let (source, series) = form.build("stream-tasty", now).unwrap();
    let Connector::Stream { stream, .. } = &source.connector else {
        unreachable!();
    };
    DataSecrets::shared()
        .save(&source.id, &stream.origin().unwrap(), "tasty-token")
        .unwrap();
    let supervisor = Supervisor::default();
    supervisor.apply(std::slice::from_ref(&source), &series);
    wait_for(|| times(&series[0]).len() == 5);
    std::thread::sleep(Duration::from_millis(500));
    // In order, nothing early, and the quick aggregation asked for.
    assert_eq!(
        *log.lock().unwrap(),
        [
            "SETUP",
            "AUTH",
            "CHANNEL_REQUEST",
            "FEED_SETUP",
            "aggregation 0.1",
            "FEED_SUBSCRIPTION"
        ]
    );
    // The marker that ends the snapshot is a gap, not a row that could not be read.
    let report = supervisor.standing(&source.id).last_import.unwrap().report;
    assert_eq!((report.accepted, report.empty, report.rejected), (5, 1, 0));
    supervisor.apply(&[], &[]);
}

#[test]
fn the_same_server_refuses_what_the_old_one_burst_sent() {
    // The fake server must be as strict as Tastytrade's, or the test above proves nothing: sent as
    // one burst, as the stream did before it could wait, nothing arrives and it says why.
    use crate::model::custom::{DxFeedForm, DxFeedLength, DxFeedMarket, Secret};
    use crate::service::keychain::data_secrets::DataSecrets;
    let now = crate::clock::now_ms() / 60_000 * 60_000;
    let (url, log) = serve_tastytrade("tasty-token", vec![now - 60_000]);
    let form = DxFeedForm {
        account: true,
        address: url,
        token: Secret("tasty-token".to_owned()),
        // Its own series: every test of the process shares one store.
        symbols: "/ESH27:XCME".to_owned(),
        length: DxFeedLength::Minute,
        market: DxFeedMarket::Futures,
        ..DxFeedForm::default()
    };
    let (mut source, series) = form.build("stream-tasty-burst", now).unwrap();
    let stream = stream_of(&mut source);
    let later = std::mem::take(&mut stream.then);
    stream.send.extend(later);
    stream.after = None;
    let origin = stream.origin().unwrap();
    DataSecrets::shared()
        .save(&source.id, &origin, "tasty-token")
        .unwrap();
    let supervisor = Supervisor::default();
    supervisor.apply(std::slice::from_ref(&source), &series);
    wait_for(|| supervisor.standing(&source.id).status.state == ConnectionState::Reconnecting);
    let detail = supervisor.standing(&source.id).status.detail.unwrap();
    assert!(detail.contains("AUTH step missing"), "{detail}");
    assert!(times(&series[0]).is_empty());
    assert!(log.lock().unwrap().contains(&"CHANNEL_REQUEST".to_owned()));
    supervisor.apply(&[], &[]);
}
