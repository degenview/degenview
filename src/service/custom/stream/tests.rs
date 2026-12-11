use super::*;
use crate::service::custom::{HistoryFailure, Supervisor, library, tests::wait_for};
use degenview_data::decode::Format;
use degenview_data::mapping::{Mapping, ValueColumns};
use degenview_data::rest::{Auth, RestSettings};
use degenview_data::stream::Backfill;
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
            for message in script.sends {
                socket.send(Message::text(message)).unwrap();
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

fn script(sends: &[&str], closes: bool) -> Script {
    Script {
        reads: 1,
        sends: sends.iter().map(|&text| text.to_owned()).collect(),
        closes,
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
            stream: StreamSettings {
                url: url.to_owned(),
                send: vec!["subscribe".to_owned()],
                ..StreamSettings::default()
            },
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
