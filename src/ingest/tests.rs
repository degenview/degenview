//! The server over loopback, with a backend of its own.

use super::backend::{Access, Backend, keep, registered, still_allowed};
use super::journal::Journal;
use super::server::Server;
use super::token;
use crate::store::Store;
use degenview_data::mapping::Mapping;
use degenview_data::push::{ApiError, MAX_BODY_BYTES, Permissions};
use degenview_data::source::{Connector, SourceDefinition};
use degenview_data_core::{
    DataKind, MemoryStore, ObservationStore, Range, StoreError, SymbolCode, SymbolDefinition,
};
use degenview_market_core::lock::lock;
use serde_json::Value;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};

struct Fake {
    sources: Mutex<Vec<Access>>,
    series: Mutex<Vec<SymbolDefinition>>,
    observations: Arc<MemoryStore>,
}

impl Backend for Fake {
    fn sources(&self) -> Vec<Access> {
        lock(&self.sources).clone()
    }

    fn series(&self) -> Arc<[SymbolDefinition]> {
        lock(&self.series).clone().into()
    }

    fn observations(&self) -> Result<Arc<dyn ObservationStore>, StoreError> {
        Ok(self.observations.clone())
    }

    fn undisturbed(&self, work: &mut dyn FnMut()) {
        work();
    }

    fn register(&self, _access: &Access, definition: SymbolDefinition) -> Result<(), ApiError> {
        let mut series = lock(&self.series);
        series.retain(|held| held.code != definition.code);
        series.push(definition);
        Ok(())
    }

    fn unregister(&self, _access: &Access, code: &SymbolCode) -> Result<(), ApiError> {
        lock(&self.series).retain(|held| held.code != *code);
        Ok(())
    }
}

struct Api {
    server: Server,
    backend: Arc<Fake>,
    journal: Arc<Journal>,
    token: String,
    off: String,
}

fn start() -> Api {
    let (token, verifier) = token::generate().unwrap();
    let (off, off_verifier) = token::generate().unwrap();
    let access = |id: &str, token_sha256: String, enabled| Access {
        id: id.to_owned(),
        token_sha256,
        enabled,
        permissions: Permissions {
            register: true,
            delete: false,
        },
    };
    let backend = Arc::new(Fake {
        sources: Mutex::new(vec![
            access("mine", verifier, true),
            access("off", off_verifier, false),
        ]),
        series: Mutex::default(),
        observations: Arc::new(MemoryStore::new()),
    });
    let journal = Arc::new(Journal::default());
    let server = Server::start(backend.clone(), journal.clone(), 0).unwrap();
    Api {
        server,
        backend,
        journal,
        token,
        off,
    }
}

/// The status, the headers and the body of the answer to a request written as it is.
fn exchange(port: u16, head: &str, body: &[u8]) -> (u16, String, Value) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let head = format!(
        "{head}Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).unwrap();
    // A server that refuses early may close before the body is through.
    let _ = stream.write_all(body);
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer);
    let answer = String::from_utf8_lossy(&answer);
    let (headers, body) = answer.split_once("\r\n\r\n").unwrap_or((&answer, ""));
    let status = headers
        .split_whitespace()
        .nth(1)
        .and_then(|status| status.parse().ok())
        .unwrap_or(0);
    (
        status,
        headers.to_lowercase(),
        serde_json::from_str(body).unwrap_or_default(),
    )
}

impl Api {
    fn head(&self, method: &str, path: &str, token: &str, more: &str) -> String {
        let port = self.server.port();
        format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\
             Authorization: Bearer {token}\r\nContent-Type: application/json\r\n{more}"
        )
    }

    fn call(&self, method: &str, path: &str, body: &str) -> (u16, Value) {
        let head = self.head(method, path, &self.token, "");
        let (status, _, body) = exchange(self.server.port(), &head, body.as_bytes());
        (status, body)
    }
}

fn code(body: &Value) -> &str {
    body["error"]["code"].as_str().unwrap_or_default()
}

#[test]
fn a_program_registers_a_series_and_sends_to_it() {
    let api = start();
    let (status, body) = api.call(
        "PUT",
        "/v1/symbols/mood",
        r#"{"kind":"values","fields":["score"]}"#,
    );
    assert_eq!(
        (status, body["symbol"].as_str()),
        (201, Some("CUSTOM:MOOD"))
    );
    let (status, body) = api.call(
        "POST",
        "/v1/observations",
        r#"{"symbol":"MOOD","time":1700000000000,"value":0.82}"#,
    );
    assert_eq!((status, body["inserted"].as_u64()), (200, Some(1)));
    let held = api
        .backend
        .observations
        .read(&SymbolCode::parse("MOOD").unwrap(), Range::default())
        .unwrap();
    assert_eq!(held.len(), 1);

    let (status, body) = api.call("POST", "/v1/observations", r#"{"symbol":"MOOD","time":1}"#);
    assert_eq!((status, code(&body)), (400, "invalid_observation"));
    let (status, body) = api.call("DELETE", "/v1/symbols/mood", "");
    assert_eq!((status, code(&body)), (403, "forbidden"));
    let (status, body) = api.call("GET", "/v1/diagnostics", "");
    assert_eq!(status, 200);
    assert_eq!(body["requests"]["refused"], 2);
    assert_eq!(body["recent_refusals"][0]["code"], "invalid_observation");
    assert_eq!(api.journal.tally("mine").observations, 1);
}

#[test]
fn what_is_taken_away_while_a_body_is_on_its_way_is_not_used() {
    let api = start();
    let (status, _) = api.call(
        "PUT",
        "/v1/symbols/mood",
        r#"{"kind":"values","fields":["score"]}"#,
    );
    assert_eq!(status, 201);
    let body = r#"{"symbol":"MOOD","time":1700000000000,"value":1}"#;
    type Revoke = fn(&mut Access);
    let revocations: [(Revoke, u16, &str); 2] = [
        (
            |access| access.token_sha256 = "another".to_owned(),
            401,
            "unauthorized",
        ),
        (|access| access.enabled = false, 403, "source_disabled"),
    ];
    let allowed = lock(&api.backend.sources).clone();
    for (revoke, status, why) in revocations {
        let mut stream = TcpStream::connect(("127.0.0.1", api.server.port())).unwrap();
        let head = api.head("POST", "/v1/observations", &api.token, "");
        let head = format!(
            "{head}Content-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        stream.write_all(head.as_bytes()).unwrap();
        // The token is looked at while the body is awaited.
        std::thread::sleep(std::time::Duration::from_millis(200));
        revoke(&mut lock(&api.backend.sources)[0]);
        stream.write_all(body.as_bytes()).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        assert!(
            answer.starts_with(&format!("HTTP/1.1 {status}")),
            "{answer}"
        );
        assert!(answer.contains(why), "{answer}");
        lock(&api.backend.sources).clone_from(&allowed);
    }
    let mood = SymbolCode::parse("MOOD").unwrap();
    let held = api.backend.observations.read(&mood, Range::default());
    assert!(held.unwrap().is_empty());
}

#[test]
fn who_may_not_ask_is_told_nothing_else() {
    let api = start();
    let port = api.server.port();
    let ask = |head: &str| {
        let (status, _, body) = exchange(port, head, b"");
        (status, code(&body).to_owned())
    };
    let wrong = api.head("GET", "/v1/nowhere", "dvpush_wrong", "");
    assert_eq!(ask(&wrong), (401, "unauthorized".to_owned()));
    let none = format!("GET /v1/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n");
    assert_eq!(ask(&none), (401, "unauthorized".to_owned()));
    let off = api.head("GET", "/v1/health", &api.off, "");
    assert_eq!(ask(&off), (403, "source_disabled".to_owned()));
    let page = api.head(
        "GET",
        "/v1/health",
        &api.token,
        "Origin: https://example.com\r\n",
    );
    assert_eq!(ask(&page), (403, "origin_refused".to_owned()));
    let rebound = format!(
        "GET /v1/health HTTP/1.1\r\nHost: attacker.example:{port}\r\n\
         Authorization: Bearer {}\r\n",
        api.token
    );
    assert_eq!(ask(&rebound), (403, "bad_host".to_owned()));
    let portless = format!(
        "GET /v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {}\r\n",
        api.token
    );
    assert_eq!(ask(&portless), (200, String::new()));
    let second = api.head(
        "GET",
        "/v1/health",
        &api.token,
        "Host: attacker.example\r\n",
    );
    assert_eq!(ask(&second), (403, "bad_host".to_owned()));
    let elsewhere = api.head("GET", "http://attacker.example/v1/health", &api.token, "");
    assert_eq!(ask(&elsewhere), (403, "bad_host".to_owned()));
    let health = api.head("GET", "/v1/health", &api.token, "");
    assert_eq!(ask(&health), (200, String::new()));
}

#[test]
fn bodies_must_be_json_and_within_the_limit() {
    let api = start();
    let form = format!(
        "POST /v1/observations HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\
         Authorization: Bearer {}\r\nContent-Type: text/plain\r\n",
        api.server.port(),
        api.token
    );
    let (status, _, body) = exchange(api.server.port(), &form, b"{}");
    assert_eq!((status, code(&body)), (415, "unsupported_media_type"));
    let head = api.head("POST", "/v1/observations", &api.token, "");
    let (status, _, _) = exchange(api.server.port(), &head, &vec![b' '; MAX_BODY_BYTES + 1]);
    // The answer may be lost to the reset that cuts the rest of the body off.
    assert!(status == 413 || status == 0, "{status}");
    assert_eq!(
        api.journal.tally("mine").recent.back().unwrap().code,
        "too_large"
    );
}

#[test]
fn guessing_is_slowed_down_and_a_good_token_is_not() {
    let api = start();
    let port = api.server.port();
    let wrong = api.head("GET", "/v1/health", "dvpush_wrong", "");
    let mut last = (0, String::new());
    for _ in 0..40 {
        let (status, headers, _) = exchange(port, &wrong, b"");
        last = (status, headers);
        if status == 429 {
            break;
        }
    }
    assert_eq!(last.0, 429);
    assert!(last.1.contains("retry-after"), "{}", last.1);
    assert_eq!(api.call("GET", "/v1/health", "").0, 200);
}

#[test]
fn stopping_frees_the_port() {
    // The system may hand a freed port to another test or program before it is bound again here.
    // One that a stopped server still held would be in use every time.
    let freed = (0..10).any(|_| {
        let api = start();
        let port = api.server.port();
        drop(api.server);
        std::net::TcpListener::bind(("127.0.0.1", port)).is_ok()
    });
    assert!(freed, "a stopped server still holds its port");
}

#[test]
fn what_is_registered_is_kept_in_the_settings_database_as_the_sources_own() {
    let store = Store::open_in_memory().unwrap();
    let source = SourceDefinition {
        id: "push-1".to_owned(),
        name: "bot".to_owned(),
        enabled: true,
        connector: Connector::Push {
            token_sha256: token::verifier("dvpush_x"),
            register: true,
            delete: false,
        },
        mapping: Mapping::unused(),
        aliases: Default::default(),
    };
    store
        .save_data_catalog(std::slice::from_ref(&source), &[])
        .unwrap();
    let access = Access::of(&source).unwrap();
    assert!(access.permissions.register && !access.permissions.delete);

    let code = SymbolCode::parse("PUSHED").unwrap();
    let definition = SymbolDefinition::new(code.clone(), "push-1", DataKind::Ticks);
    let _ = keep(&store, "push-1", registered(definition.clone())).unwrap();
    assert_eq!(store.data_series(), std::slice::from_ref(&definition));
    // A source that has none left stays.
    let changed = keep(&store, "push-1", |series| series.clear()).unwrap();
    assert_eq!(changed.dropped, [code]);
    assert_eq!(store.data_sources(), std::slice::from_ref(&source));
    let gone = keep(&store, "removed", registered(definition)).unwrap_err();
    assert_eq!(gone.status, 401);

    // A change to the series is allowed by what is kept now, not by what let the request in.
    let came_with = Access::of(&source).unwrap();
    assert_eq!(
        still_allowed(&store, &came_with, |may| may.register),
        Ok(())
    );
    let less = still_allowed(&store, &came_with, |may| may.delete).unwrap_err();
    assert_eq!(less.status, 403);
    let other = Access {
        token_sha256: "another".to_owned(),
        ..came_with
    };
    let replaced = still_allowed(&store, &other, |may| may.register).unwrap_err();
    assert_eq!(replaced.status, 401);
}
