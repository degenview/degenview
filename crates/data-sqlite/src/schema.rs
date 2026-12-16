//! The file's tables. The file is kept for good and outlives builds: raise [`VERSION`] when a
//! table changes and bring an older file up to it here.

use degenview_data_core::StoreError;
use rusqlite::{Connection, TransactionBehavior};

/// The layout of the tables, stamped in `PRAGMA user_version`.
pub(crate) const VERSION: i64 = 1;

const TABLES: &str = "
    CREATE TABLE IF NOT EXISTS series (
        id INTEGER PRIMARY KEY,
        code TEXT NOT NULL UNIQUE,
        revision INTEGER NOT NULL DEFAULT 0,
        count INTEGER NOT NULL DEFAULT 0,
        first_event_ms INTEGER,
        last_event_ms INTEGER,
        last_ingested_ms INTEGER
    );
    CREATE TABLE IF NOT EXISTS observation (
        series INTEGER NOT NULL REFERENCES series (id),
        available_ms INTEGER NOT NULL,
        event_ms INTEGER NOT NULL,
        key TEXT NOT NULL,
        ingested_ms INTEGER NOT NULL,
        kind INTEGER NOT NULL,
        a REAL,
        b REAL,
        c REAL,
        d REAL,
        e REAL,
        fields TEXT,
        PRIMARY KEY (series, available_ms, event_ms, key)
    ) WITHOUT ROWID;
    CREATE INDEX IF NOT EXISTS observation_by_event ON observation (series, event_ms);
    CREATE TABLE IF NOT EXISTS change (
        series INTEGER NOT NULL REFERENCES series (id),
        revision INTEGER NOT NULL,
        from_ms INTEGER NOT NULL,
        PRIMARY KEY (series, revision)
    ) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS checkpoint (
        series INTEGER PRIMARY KEY REFERENCES series (id),
        event_ms INTEGER NOT NULL
    );
";

pub(crate) fn bring_up_to_date(connection: &Connection) -> Result<(), StoreError> {
    let run = || -> rusqlite::Result<Option<i64>> {
        let transaction =
            rusqlite::Transaction::new_unchecked(connection, TransactionBehavior::Immediate)?;
        let version: i64 = transaction.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version > VERSION {
            return Ok(Some(version));
        }
        transaction.execute_batch(TABLES)?;
        transaction.pragma_update(None, "user_version", VERSION)?;
        transaction.commit()?;
        Ok(None)
    };
    match run().map_err(|error| StoreError(error.to_string()))? {
        None => Ok(()),
        Some(newer) => Err(StoreError(format!(
            "the file has layout {newer}, this version knows {VERSION}"
        ))),
    }
}
