use super::*;
use serde_json::json;

fn settings(engine: Engine) -> DatabaseSettings {
    DatabaseSettings {
        engine,
        query: "SELECT 1".to_owned(),
        every_secs: 60,
        from_ms: None,
    }
}

fn postgres(host: &str, allow_plain: bool) -> DatabaseSettings {
    settings(Engine::Postgres {
        host: host.to_owned(),
        port: 5432,
        database: "market".to_owned(),
        user: "reader".to_owned(),
        password: true,
        allow_plain,
    })
}

#[test]
fn one_select_is_taken_and_nothing_else() {
    for fine in [
        "select * from t",
        "  -- newest\n  WITH a AS (SELECT 1) SELECT * FROM a;",
        "(SELECT 1) UNION (SELECT 2)",
        "SELECT 'a;b' AS x, \"odd;name\", $$;$$ FROM t; -- done; really",
        "SELECT E'it\\'s; fine' FROM t",
        "/* ; */ SELECT $1",
    ] {
        assert!(Query::parse(fine).is_ok(), "{fine}");
    }
    for (query, why) in [
        ("DELETE FROM t", DatabaseError::NotASelect),
        ("", DatabaseError::NotASelect),
        ("-- SELECT\nDROP TABLE t", DatabaseError::NotASelect),
        ("SELECT 1; DELETE FROM t", DatabaseError::SeveralStatements),
        (
            "SELECT 'a\\'; DELETE FROM t",
            DatabaseError::SeveralStatements,
        ),
        ("SELECT 1;;", DatabaseError::SeveralStatements),
        (
            "SELECT * FROM t WHERE at > '{since_iso}'",
            DatabaseError::QuotedPlaceholder("{since_iso}".to_owned()),
        ),
    ] {
        assert_eq!(Query::parse(query), Err(why), "{query}");
    }
}

#[test]
fn placeholders_are_bound_or_written_as_values() {
    let query = Query::parse(
        "SELECT '{x}' FROM t WHERE at > {since_ms} AND day >= {since_iso} AND s < {until};",
    )
    .unwrap();
    assert!(query.asks_since());
    let (text, values) = query.bound(1_500, 9_000);
    assert_eq!(
        text,
        "SELECT '{x}' FROM t WHERE at > ?1 AND day >= ?2 AND s < ?3"
    );
    assert_eq!(
        values,
        [json!(1_500), json!("1970-01-01T00:00:01.5Z"), json!(9)]
    );
    assert_eq!(
        query.written(1_500, 9_000),
        "SELECT '{x}' FROM t WHERE at > 1500 AND day >= '1970-01-01T00:00:01.5Z' AND s < 9"
    );
    assert!(!Query::parse("SELECT {until}").unwrap().asks_since());
}

#[test]
fn only_this_computer_is_reached_without_encryption_unasked() {
    for local in ["localhost", "127.0.0.1", "::1", "[::1]"] {
        assert!(!postgres(local, false).encrypts(), "{local}");
    }
    assert!(postgres("db.example.com", false).encrypts());
    assert!(postgres("127.0.0.1.example.com", false).encrypts());
    assert!(!postgres("db.example.com", true).encrypts());
}

#[test]
fn what_is_incomplete_is_said_and_a_shared_setup_names_nobody() {
    for (host, why) in [
        ("", DatabaseError::Host),
        ("user@host", DatabaseError::Host),
        ("host/db", DatabaseError::Host),
    ] {
        assert_eq!(postgres(host, false).validate(), Err(why), "{host}");
    }
    let file = settings(Engine::Sqlite {
        path: "/Users/someone/market.db".to_owned(),
    });
    assert!(file.validate().is_ok());
    assert_eq!(file.stem(), "market");
    assert_eq!(file.origin(), None);
    assert!(
        !serde_json::to_string(&file.to_share())
            .unwrap()
            .contains("someone")
    );
    let server = postgres("db.example.com", false);
    assert_eq!(
        server.origin().as_deref(),
        Some("postgres://reader@db.example.com:5432")
    );
    assert!(
        !serde_json::to_string(&server.to_share())
            .unwrap()
            .contains("reader")
    );
    let text = serde_json::to_string(&server).unwrap();
    assert_eq!(
        serde_json::from_str::<DatabaseSettings>(&text).unwrap(),
        server
    );
}

#[test]
fn rows_become_lines_and_columns_must_differ() {
    let columns = vec!["at".to_owned(), "price".to_owned()];
    let mut lines = Vec::new();
    push_row(&columns, vec![json!(1), json!(null)], &mut lines);
    assert_eq!(lines, b"{\"at\":1,\"price\":null}\n");
    assert_eq!(check_columns(&columns), Ok(()));
    assert_eq!(
        check_columns(&["a".to_owned(), "a".to_owned()]),
        Err(DatabaseError::DuplicateColumn("a".to_owned()))
    );
}
