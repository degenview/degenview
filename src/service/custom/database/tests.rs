//! A SQLite file as a source, end to end. A PostgreSQL server only where
//! `DEGENVIEW_TEST_POSTGRES` names one (`host:port/database`, user and password in
//! `DEGENVIEW_TEST_POSTGRES_USER` and `..._PASSWORD`).

use super::*;
use crate::service::custom::tests::{Scratch, wait_for};
use crate::service::custom::{Refusal, Supervisor};
use degenview_data::decode::Format;
use degenview_data::mapping::{Mapping, ValueColumns};
use degenview_data::time::TimeFormat;
use degenview_data_core::{ConnectionState, DataKind, MemoryStore, Range, Values};
use rusqlite::Connection;

fn database(rows: &[(i64, f64)]) -> Scratch {
    let file = Scratch::new("");
    let connection = Connection::open(file.path()).unwrap();
    connection
        .execute_batch("CREATE TABLE price (at INTEGER, value REAL)")
        .unwrap();
    add(&connection, rows);
    file
}

fn add(connection: &Connection, rows: &[(i64, f64)]) {
    for (at, value) in rows {
        connection
            .execute("INSERT INTO price VALUES (?1, ?2)", (at, value))
            .unwrap();
    }
}

fn source_of(engine: Engine, query: &str) -> (SourceDefinition, Vec<SymbolDefinition>) {
    let mut mapping = Mapping::new(
        "at",
        ValueColumns::Ticks {
            price: "value".to_owned(),
        },
    );
    mapping.time_format = TimeFormat::UnixMillis;
    let source = SourceDefinition {
        id: "db".to_owned(),
        name: "db".to_owned(),
        enabled: true,
        connector: Connector::Database {
            database: DatabaseSettings {
                engine,
                query: query.to_owned(),
                every_secs: 60,
                from_ms: None,
            },
            format: Format::Ndjson,
        },
        mapping,
        aliases: Default::default(),
    };
    let code = SymbolCode::parse("DB_PRICE").unwrap();
    (
        source,
        vec![SymbolDefinition::new(code, "db", DataKind::Ticks)],
    )
}

fn sqlite(file: &Scratch, query: &str) -> (SourceDefinition, Vec<SymbolDefinition>) {
    source_of(
        Engine::Sqlite {
            path: file.path().to_string_lossy().into_owned(),
        },
        query,
    )
}

fn held(store: &MemoryStore) -> Vec<(i64, f64)> {
    store
        .read(&SymbolCode::parse("DB_PRICE").unwrap(), Range::default())
        .unwrap()
        .iter()
        .map(|observation| match observation.values {
            Values::Tick { price } => (observation.event_ms, price),
            _ => panic!("not a price"),
        })
        .collect()
}

const SINCE: &str = "SELECT at, value FROM price WHERE at > {since_ms} ORDER BY at";

#[test]
fn a_file_is_read_and_then_only_what_is_new() {
    let file = database(&[(1_000, 1.0), (2_000, 2.0)]);
    let (source, series) = sqlite(&file, SINCE);
    let store = MemoryStore::new();
    let gate = Gate::default();
    let first = pull(&source, &series, &store, None, &gate).unwrap();
    assert_eq!((first.inserted, first.report.rejected), (2, 0));
    assert_eq!(first.sample.len(), 2);
    add(&Connection::open(file.path()).unwrap(), &[(3_000, 3.0)]);
    let second = pull(&source, &series, &store, None, &gate).unwrap();
    assert_eq!((second.inserted, second.report.rows), (1, 1));
    assert_eq!(held(&store), [(1_000, 1.0), (2_000, 2.0), (3_000, 3.0)]);
}

#[test]
fn what_does_not_fit_one_run_is_read_in_several_or_refused() {
    let rows: Vec<(i64, f64)> = (1..=10).map(|n| (n * 1_000, n as f64)).collect();
    let file = database(&rows);
    let gate = Gate::default();
    let (source, series) = sqlite(&file, SINCE);
    let store = MemoryStore::new();
    pull_in_runs(&source, &series, &store, None, &gate, 4).unwrap();
    assert_eq!(held(&store), rows);
    // Asking from the newest time on reads it again, and keeps it once.
    let from_on = "SELECT at, value FROM price WHERE at >= {since_ms} ORDER BY at";
    let (source, series) = sqlite(&file, from_on);
    pull_in_runs(&source, &series, &store, None, &gate, 4).unwrap();
    assert_eq!(held(&store), rows);

    let (source, series) = sqlite(&file, "SELECT at, value FROM price ORDER BY at");
    let refused = pull_in_runs(&source, &series, &MemoryStore::new(), None, &gate, 4);
    assert!(matches!(
        refused,
        Err(ImportError::Database(DatabaseError::TooManyRows))
    ));
    // However the query orders its rows, they are asked for again sorted by time.
    let newest_first = "SELECT at, value FROM price WHERE at > {since_ms} ORDER BY at DESC;";
    let (source, series) = sqlite(&file, newest_first);
    let store = MemoryStore::new();
    pull_in_runs(&source, &series, &store, None, &gate, 4).unwrap();
    assert_eq!(held(&store), rows);

    // Times written so that the database sorts them otherwise than by date.
    let as_text = "SELECT CAST(at AS TEXT) AS at, value FROM price \
                   WHERE price.at > {since_ms} -- by text";
    let (source, series) = sqlite(&file, as_text);
    let refused = pull_in_runs(&source, &series, &MemoryStore::new(), None, &gate, 4);
    assert!(matches!(
        refused,
        Err(ImportError::Database(DatabaseError::Unordered))
    ));
}

#[test]
fn rows_ordered_by_series_lose_none_when_read_in_parts() {
    let file = Scratch::new("");
    let connection = Connection::open(file.path()).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE price (name TEXT, at INTEGER, value REAL);
             INSERT INTO price VALUES ('ONE', 1000, 1), ('ONE', 3000, 3),
                                      ('TWO', 2000, 2), ('TWO', 4000, 4);",
        )
        .unwrap();
    let query = "SELECT name, at, value FROM price WHERE at > {since_ms} ORDER BY name, at";
    let (mut source, _) = sqlite(&file, query);
    source.mapping.symbol = Some("name".to_owned());
    let series: Vec<_> = ["ONE", "TWO"]
        .map(|name| SymbolDefinition::new(SymbolCode::parse(name).unwrap(), "db", DataKind::Ticks))
        .into();
    let store = MemoryStore::new();
    let imported = pull_in_runs(&source, &series, &store, None, &Gate::default(), 2).unwrap();
    assert_eq!(imported.report.rejected, 0);
    for definition in &series {
        let held = store.read(&definition.code, Range::default()).unwrap();
        assert_eq!(held.len(), 2, "{:?}", definition.code);
    }
}

#[test]
fn the_database_is_only_read_and_its_complaints_are_passed_on() {
    let file = database(&[(1_000, 1.0)]);
    let gate = Gate::default();
    for query in ["SELECT nothing FROM price", "SELECT at, at FROM price"] {
        let (source, series) = sqlite(&file, query);
        let error = pull(&source, &series, &MemoryStore::new(), None, &gate).unwrap_err();
        assert!(
            matches!(error, ImportError::Query(_) | ImportError::Database(_)),
            "{query}: {error}"
        );
    }
    let (source, series) = sqlite(&file, "DELETE FROM price");
    assert!(pull(&source, &series, &MemoryStore::new(), None, &gate).is_err());
    let (settings, _) = sqlite(&file, SINCE);
    let Connector::Database { database, .. } = &settings.connector else {
        panic!("not a database");
    };
    assert_eq!(
        sample(database, None)
            .unwrap()
            .split(|b| *b == b'\n')
            .count(),
        2
    );
}

fn server() -> Option<(Engine, Option<String>)> {
    let address = std::env::var("DEGENVIEW_TEST_POSTGRES").ok()?;
    let (server, database) = address.split_once('/')?;
    let (host, port) = server.rsplit_once(':')?;
    let password = std::env::var("DEGENVIEW_TEST_POSTGRES_PASSWORD").ok();
    let engine = Engine::Postgres {
        host: host.to_owned(),
        port: port.parse().ok()?,
        database: database.to_owned(),
        user: std::env::var("DEGENVIEW_TEST_POSTGRES_USER").ok()?,
        password: password.is_some(),
        allow_plain: false,
    };
    Some((engine, password))
}

#[test]
fn a_postgres_server_is_read_and_never_written() {
    let Some((engine, password)) = server() else {
        return;
    };
    let query =
        "SELECT (extract(epoch FROM at) * 1000)::bigint AS at, value::numeric(10,2) AS value
                 FROM (VALUES (timestamptz '2024-03-05 00:00:00+00', 1.5),
                              (timestamptz '2024-03-06 00:00:00+00', 2.5)) AS t(at, value)
                 WHERE at > {since_iso} ORDER BY at";
    let (source, series) = source_of(engine.clone(), query);
    let store = MemoryStore::new();
    let gate = Gate::default();
    let imported = pull(&source, &series, &store, password.as_deref(), &gate).unwrap();
    assert_eq!((imported.inserted, imported.report.rejected), (2, 0));
    assert_eq!(held(&store)[0], (1_709_596_800_000, 1.5));
    // A result that does not fit one run is asked for again, sorted by the server.
    let newest_first = "SELECT (extract(epoch FROM at) * 1000)::bigint AS at, value
                 FROM (VALUES (timestamptz '2024-03-05 00:00:00+00', 1.5),
                              (timestamptz '2024-03-06 00:00:00+00', 2.5),
                              (timestamptz '2024-03-07 00:00:00+00', 3.5)) AS t(at, value)
                 WHERE at > {since_iso} ORDER BY value DESC; -- as the user likes";
    let (parts, series) = source_of(engine.clone(), newest_first);
    let all = MemoryStore::new();
    pull_in_runs(&parts, &series, &all, password.as_deref(), &gate, 2).unwrap();
    assert_eq!(held(&all).len(), 3);
    // A function that writes, which the read-only transaction refuses.
    let (writes, series) = source_of(engine.clone(), "SELECT lo_create(0) AS at");
    let refused = pull(&writes, &series, &store, password.as_deref(), &gate).unwrap_err();
    assert!(
        matches!(&refused, ImportError::Query(said) if said.contains("read-only")),
        "{refused}"
    );
    if password.is_some() {
        let (source, series) = source_of(engine, "SELECT 1 AS at, 2 AS value");
        let refused = pull(&source, &series, &store, Some("not it"), &gate).unwrap_err();
        assert!(matches!(refused, ImportError::SignIn(_)), "{refused}");
    }
}

/// The card of a source and the sheet word what went wrong from the same value, so a missing
/// password is a typed refusal that waits for the person, not the database's own words.
#[test]
fn a_missing_password_waits_for_the_person() {
    let engine = Engine::Postgres {
        host: "127.0.0.1".to_owned(),
        port: 1,
        database: "prices".to_owned(),
        user: "reader".to_owned(),
        password: true,
        allow_plain: false,
    };
    let (source, series) = source_of(engine, SINCE);
    let error = pull(
        &source,
        &series,
        &MemoryStore::new(),
        None,
        &Gate::default(),
    )
    .unwrap_err();
    assert!(
        matches!(error, ImportError::Database(DatabaseError::NoPassword)),
        "{error}"
    );
    assert!(matches!(
        Refusal::of(&error),
        Some(Refusal::Database(DatabaseError::NoPassword))
    ));
    let supervisor = Supervisor::default();
    supervisor.apply(std::slice::from_ref(&source), &series);
    supervisor.read_now(&source.id);
    wait_for(|| {
        supervisor.standing(&source.id).status.state == ConnectionState::AuthenticationFailed
    });
}
