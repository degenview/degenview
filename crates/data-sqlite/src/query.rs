//! A query of the user's own against a SQLite file of theirs, which is only ever read: the file is
//! opened read-only, and the statement may do nothing but read.

use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags, params_from_iter};
use serde_json::{Number, Value};
use std::path::Path;
use std::time::Duration;

#[derive(Debug)]
pub enum QueryError {
    /// The file could not be opened, or is not a database.
    Open(String),
    /// What the database says of the query.
    Query(String),
    /// The query does more than read.
    NotReadOnly,
    /// `keep` said to stop.
    Stopped,
}

impl std::fmt::Display for QueryError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Open(error) | Self::Query(error) => formatter.write_str(error),
            Self::NotReadOnly => formatter.write_str("the query may only read"),
            Self::Stopped => formatter.write_str("the query was stopped"),
        }
    }
}

impl std::error::Error for QueryError {}

/// How many steps of the database pass between two looks at whether to go on.
const STEPS: i32 = 10_000;

fn only_reading(context: AuthContext<'_>) -> Authorization {
    match context.action {
        AuthAction::Select
        | AuthAction::Read { .. }
        | AuthAction::Function { .. }
        | AuthAction::Recursive => Authorization::Allow,
        _ => Authorization::Deny,
    }
}

fn value(value: ValueRef<'_>) -> Value {
    match value {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(number) => number.into(),
        // JSON has no infinity: the text says what it was, and is refused as a number.
        ValueRef::Real(number) => {
            Number::from_f64(number).map_or_else(|| number.to_string().into(), Value::Number)
        }
        ValueRef::Text(text) => String::from_utf8_lossy(text).into_owned().into(),
        ValueRef::Blob(_) => "(binary)".into(),
    }
}

fn bound(value: &Value) -> rusqlite::types::Value {
    use rusqlite::types::Value as Sql;
    match value {
        Value::Number(number) => number
            .as_i64()
            .map_or_else(|| Sql::Real(number.as_f64().unwrap_or(0.0)), Sql::Integer),
        Value::String(text) => Sql::Text(text.clone()),
        Value::Bool(truth) => Sql::Integer(i64::from(*truth)),
        _ => Sql::Null,
    }
}

/// Runs `sql` with `values` for its `?N`. `row` takes the column names and one row's values at a
/// time and says whether to go on; `keep` is asked now and then while the database works, and
/// ends the query by saying no.
pub fn query(
    path: &Path,
    sql: &str,
    values: &[Value],
    mut keep: impl FnMut() -> bool + Send + 'static,
    mut row: impl FnMut(&[String], Vec<Value>) -> bool,
) -> Result<Vec<String>, QueryError> {
    // Not a URI: a path cannot ask to be opened any other way.
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    // SQLite ends some of these with the file's whole path, and they reach logs and MCP clients.
    let open = |error: rusqlite::Error| {
        let whole = path.to_string_lossy();
        let name = path.file_name().map(|name| name.to_string_lossy());
        QueryError::Open(
            error
                .to_string()
                .replace(&*whole, &name.unwrap_or_default()),
        )
    };
    let mut connection = Connection::open_with_flags(path, flags).map_err(open)?;
    connection
        .busy_timeout(Duration::from_secs(5))
        .map_err(open)?;
    connection
        .progress_handler(STEPS, Some(move || !keep()))
        .map_err(open)?;
    // Without it the query is not run at all.
    connection.authorizer(Some(only_reading)).map_err(open)?;
    let said = |error: rusqlite::Error| match error.sqlite_error_code() {
        Some(rusqlite::ErrorCode::OperationInterrupted) => QueryError::Stopped,
        Some(rusqlite::ErrorCode::AuthorizationForStatementDenied) => QueryError::NotReadOnly,
        Some(rusqlite::ErrorCode::NotADatabase) => QueryError::Open(error.to_string()),
        _ => QueryError::Query(error.to_string()),
    };
    let mut statement = connection.prepare(sql).map_err(said)?;
    let columns: Vec<String> = statement.column_names().map(str::to_owned).collect();
    let mut rows = statement
        .query(params_from_iter(values.iter().map(bound)))
        .map_err(said)?;
    while let Some(found) = rows.next().map_err(said)? {
        let values = (0..columns.len())
            .map(|index| found.get_ref(index).map(value))
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(said)?;
        if !row(&columns, values) {
            break;
        }
    }
    Ok(columns)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Scratch(std::path::PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn database(name: &str) -> Scratch {
        let path = std::env::temp_dir().join(format!(
            "degenview-query-{name}-{:?}.db",
            std::thread::current().id()
        ));
        let _ = std::fs::remove_file(&path);
        let connection = Connection::open(&path).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE t (at INTEGER, price REAL, note TEXT, raw BLOB);
                 INSERT INTO t VALUES (1, 1.5, 'a', x'00'), (2, NULL, NULL, NULL);",
            )
            .unwrap();
        Scratch(path)
    }

    fn rows(path: &Path, sql: &str, values: &[Value]) -> Result<Vec<Vec<Value>>, QueryError> {
        let mut rows = Vec::new();
        query(
            path,
            sql,
            values,
            || true,
            |_, row| {
                rows.push(row);
                true
            },
        )?;
        Ok(rows)
    }

    #[test]
    fn rows_come_with_their_names_and_values_are_bound() {
        let file = database("read");
        let mut names = Vec::new();
        let columns = query(
            &file.0,
            "SELECT at, price, raw FROM t WHERE at > ?1",
            &[json!(0)],
            || true,
            |columns, row| {
                names = columns.to_vec();
                assert_eq!(row, [json!(1), json!(1.5), json!("(binary)")]);
                false
            },
        )
        .unwrap();
        assert_eq!(columns, ["at", "price", "raw"]);
        assert_eq!(names, columns);
    }

    #[test]
    fn nothing_but_reading_is_done() {
        let file = database("write");
        for sql in [
            "DELETE FROM t",
            "UPDATE t SET at = 0",
            "CREATE TABLE u (x)",
            "ATTACH DATABASE ':memory:' AS other",
            "PRAGMA journal_mode = DELETE",
        ] {
            assert!(
                matches!(rows(&file.0, sql, &[]), Err(QueryError::NotReadOnly)),
                "{sql}"
            );
        }
        assert_eq!(
            rows(&file.0, "SELECT count(*) FROM t", &[]).unwrap()[0],
            [2]
        );
    }

    #[test]
    fn a_query_that_runs_too_long_is_stopped_and_a_wrong_file_is_said() {
        let file = database("long");
        let endless = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n)
                       SELECT count(*) FROM n";
        let stopped = query(&file.0, endless, &[], || false, |_, _| true);
        assert!(matches!(stopped, Err(QueryError::Stopped)), "{stopped:?}");
        let missing = query(
            Path::new("/nowhere/at/all.db"),
            "SELECT 1",
            &[],
            || true,
            |_, _| true,
        );
        // Which file, but not where it is: this reaches logs and MCP clients.
        match missing {
            Err(QueryError::Open(said)) => assert!(!said.contains("/nowhere"), "{said}"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            rows(&file.0, "SELECT nothing FROM t", &[]),
            Err(QueryError::Query(_))
        ));
    }
}
