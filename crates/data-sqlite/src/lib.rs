//! [`degenview_data_core::ObservationStore`] in a SQLite file of its own, apart from an app's
//! settings: bulk data neither slows them nor is synced or backed up with them. docs/custom-data.md.
//!
//! - `series`: one row per code, with its revision and what it covers.
//! - `observation`: every version of every observation, keyed in reading order.
//! - `change`: the earliest time each recent revision touched, so a reader refreshes only that.

mod query;
mod schema;
mod values;

pub use query::{QueryError, query};

use degenview_data_core::{
    Change, Coverage, Observation, ObservationStore, Range, Scanned, StoreError, SymbolCode,
    WriteOutcome,
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Revisions whose reach is remembered. A reader further behind reloads the series, so this
/// covers a feed that writes one observation at a time between two of a reader's looks.
const CHANGES_KEPT: u64 = 4_096;

/// What a cleared series is called until its observations are swept, before its id. No
/// [`SymbolCode`] is written like this, so nobody reads it.
const CLEARED: &str = "cleared:";

/// Observations a sweep removes at once: few enough that whoever writes meanwhile hardly waits.
const SWEPT: usize = 5_000;

/// Connections kept for the next scan.
const SPARE_KEPT: usize = 4;

pub struct SqliteStore {
    writer: Mutex<Connection>,
    /// A second connection, so that a read does not wait for an import's transaction.
    reader: Mutex<Connection>,
    /// Scans can take a while, so each has a connection to itself: a short read, which a window
    /// may be waiting for, never queues behind one.
    spare: Mutex<Vec<Connection>>,
    path: PathBuf,
}

fn failed(error: rusqlite::Error) -> StoreError {
    StoreError(error.to_string())
}

fn connect(path: &Path) -> rusqlite::Result<Connection> {
    let connection = Connection::open(path)?;
    connection.busy_timeout(Duration::from_secs(5))?;
    connection.pragma_update(None, "journal_mode", "WAL")?;
    connection.pragma_update(None, "synchronous", "NORMAL")?;
    Ok(connection)
}

fn locked(connection: &Mutex<Connection>) -> MutexGuard<'_, Connection> {
    connection.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A series' row.
struct Series {
    id: i64,
    revision: u64,
}

fn series_of(connection: &Connection, code: &SymbolCode) -> rusqlite::Result<Option<Series>> {
    connection
        .prepare_cached("SELECT id, revision FROM series WHERE code = ?1")?
        .query_row([code.as_str()], |row| {
            Ok(Series {
                id: row.get(0)?,
                revision: row.get::<_, i64>(1)?.unsigned_abs(),
            })
        })
        .optional()
}

/// Records that the series changed from `from_ms` on and returns its new revision.
fn revise(transaction: &Transaction<'_>, series: &Series, from_ms: i64) -> rusqlite::Result<u64> {
    let revision = series.revision + 1;
    let stored = i64::try_from(revision).unwrap_or(i64::MAX);
    transaction.execute(
        "UPDATE series SET revision = ?2 WHERE id = ?1",
        params![series.id, stored],
    )?;
    transaction.execute(
        "INSERT INTO change (series, revision, from_ms) VALUES (?1, ?2, ?3)",
        params![series.id, stored, from_ms],
    )?;
    transaction.execute(
        "DELETE FROM change WHERE series = ?1 AND revision <= ?2",
        params![
            series.id,
            i64::try_from(revision.saturating_sub(CHANGES_KEPT)).unwrap_or(i64::MAX)
        ],
    )?;
    Ok(revision)
}

/// Brings the series' summary up to date after observations were removed.
fn recount(transaction: &Transaction<'_>, series: i64) -> rusqlite::Result<()> {
    transaction.execute(
        "UPDATE series SET
             count = (SELECT COUNT(*) FROM observation WHERE series = ?1),
             first_event_ms = (SELECT MIN(event_ms) FROM observation WHERE series = ?1),
             last_event_ms = (SELECT MAX(event_ms) FROM observation WHERE series = ?1),
             last_ingested_ms = (SELECT MAX(ingested_ms) FROM observation WHERE series = ?1)
         WHERE id = ?1",
        [series],
    )?;
    Ok(())
}

/// Removes what describes `[from_ms, until_ms)`, and says how many observations and the earliest
/// availability among them.
fn remove(
    transaction: &Transaction<'_>,
    series: i64,
    from_ms: i64,
    until_ms: i64,
) -> rusqlite::Result<(usize, Option<i64>)> {
    let earliest: Option<i64> = transaction.query_row(
        "SELECT MIN(available_ms) FROM observation
         WHERE series = ?1 AND event_ms >= ?2 AND event_ms < ?3",
        params![series, from_ms, until_ms],
        |row| row.get(0),
    )?;
    if earliest.is_none() {
        return Ok((0, None));
    }
    let removed = transaction.execute(
        "DELETE FROM observation WHERE series = ?1 AND event_ms >= ?2 AND event_ms < ?3",
        params![series, from_ms, until_ms],
    )?;
    recount(transaction, series)?;
    Ok((removed, earliest))
}

impl SqliteStore {
    /// Opens, and creates if need be, the file at `path`. A file written by a newer build, in a
    /// layout this one does not know, is left as it is and refused.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        let writer = connect(path).map_err(failed)?;
        schema::bring_up_to_date(&writer)?;
        let reader = connect(path).map_err(failed)?;
        Ok(Self {
            writer: Mutex::new(writer),
            reader: Mutex::new(reader),
            spare: Mutex::default(),
            path: path.to_owned(),
        })
    }

    /// A number that changes whenever another connection, in this process or another, commits to
    /// the file: a cheap thing to poll before asking each series for its revision.
    pub fn data_version(&self) -> Result<i64, StoreError> {
        locked(&self.reader)
            .query_row("PRAGMA data_version", [], |row| row.get(0))
            .map_err(failed)
    }

    /// Stores `batch`, after removing what describes `instead_of` where that is given.
    fn write_batch(
        &self,
        code: &SymbolCode,
        instead_of: Option<(i64, i64)>,
        batch: &[Observation],
    ) -> rusqlite::Result<WriteOutcome> {
        let mut writer = locked(&self.writer);
        // The write lock is taken before the series is read, so that the app and its alert agent
        // cannot both hand out one revision.
        let transaction = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "INSERT OR IGNORE INTO series (code) VALUES (?1)",
            [code.as_str()],
        )?;
        let series = series_of(&transaction, code)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        let mut outcome = WriteOutcome {
            revision: series.revision,
            ..WriteOutcome::default()
        };
        let removed = match instead_of {
            Some((from_ms, until_ms)) => remove(&transaction, series.id, from_ms, until_ms)?.1,
            None => None,
        };
        // The earliest availability touched, and the span and arrival of what was added.
        let mut earliest: Option<i64> = None;
        let mut added: Option<(i64, i64)> = None;
        let mut ingested = i64::MIN;
        {
            let mut held = transaction.prepare_cached(
                "SELECT kind, a, b, c, d, e, fields FROM observation
                 WHERE series = ?1 AND available_ms = ?2 AND event_ms = ?3 AND key = ?4",
            )?;
            let mut put = transaction.prepare_cached(
                "INSERT OR REPLACE INTO observation
                     (series, available_ms, event_ms, key, ingested_ms,
                      kind, a, b, c, d, e, fields)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            )?;
            for observation in batch {
                let identity = params![
                    series.id,
                    observation.available_ms,
                    observation.event_ms,
                    observation.key
                ];
                let stored = held
                    .query_row(identity, |row| values::read(row, 0))
                    .optional()?;
                match &stored {
                    Some(stored) if *stored == observation.values => {
                        outcome.unchanged += 1;
                        continue;
                    }
                    Some(_) => outcome.replaced += 1,
                    None => {
                        outcome.inserted += 1;
                        let event = observation.event_ms;
                        added = Some(added.map_or((event, event), |(first, last)| {
                            (first.min(event), last.max(event))
                        }));
                    }
                }
                let columns = values::Columns::of(&observation.values);
                put.execute(params![
                    series.id,
                    observation.available_ms,
                    observation.event_ms,
                    observation.key,
                    observation.ingested_ms,
                    columns.kind,
                    columns.numbers[0],
                    columns.numbers[1],
                    columns.numbers[2],
                    columns.numbers[3],
                    columns.numbers[4],
                    columns.fields,
                ])?;
                let available = observation.available_ms;
                earliest = Some(earliest.map_or(available, |ms| ms.min(available)));
                ingested = ingested.max(observation.ingested_ms);
            }
        }
        if earliest.is_some() {
            if let Some((first, last)) = added {
                transaction.execute(
                    "UPDATE series SET
                         count = count + ?2,
                         first_event_ms = MIN(IFNULL(first_event_ms, ?3), ?3),
                         last_event_ms = MAX(IFNULL(last_event_ms, ?4), ?4)
                     WHERE id = ?1",
                    params![series.id, outcome.inserted as i64, first, last],
                )?;
            }
            transaction.execute(
                "UPDATE series SET last_ingested_ms = MAX(IFNULL(last_ingested_ms, ?2), ?2)
                 WHERE id = ?1",
                params![series.id, ingested],
            )?;
        }
        if let Some(from_ms) = [removed, earliest].into_iter().flatten().min() {
            outcome.revision = revise(&transaction, &series, from_ms)?;
        }
        transaction.commit()?;
        Ok(outcome)
    }

    fn read_range(&self, code: &SymbolCode, range: Range) -> rusqlite::Result<Vec<Observation>> {
        let reader = locked(&self.reader);
        let Some(series) = series_of(&reader, code)? else {
            return Ok(Vec::new());
        };
        let from = range.from_ms.unwrap_or(i64::MIN);
        // `until` is exclusive. The query takes the last time included, so that the key's order
        // finds it without passing over everything newer.
        let Some(last) = range
            .until_ms
            .map_or(Some(i64::MAX), |until| until.checked_sub(1))
        else {
            return Ok(Vec::new());
        };
        let limit = range
            .newest
            .map_or(-1, |newest| i64::try_from(newest).unwrap_or(i64::MAX));
        let mut statement = reader.prepare_cached(
            "SELECT event_ms, available_ms, ingested_ms, key, kind, a, b, c, d, e, fields
             FROM observation
             WHERE series = ?1 AND available_ms >= ?2 AND available_ms <= ?3
             ORDER BY available_ms DESC, event_ms DESC, key DESC
             LIMIT ?4",
        )?;
        let mut found = statement
            .query_map(params![series.id, from, last, limit], |row| {
                Ok(Observation {
                    event_ms: row.get(0)?,
                    available_ms: row.get(1)?,
                    ingested_ms: row.get(2)?,
                    key: row.get(3)?,
                    values: values::read(row, 4)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        found.reverse();
        Ok(found)
    }

    fn scan_range(
        &self,
        code: &SymbolCode,
        from_ms: Option<i64>,
        until_ms: Option<i64>,
        see: &mut dyn FnMut(Scanned),
    ) -> rusqlite::Result<()> {
        let spare = self
            .spare
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop();
        let connection = match spare {
            Some(connection) => connection,
            None => connect(&self.path)?,
        };
        if let Some(series) = series_of(&connection, code)?
            && let Some(last) = until_ms.map_or(Some(i64::MAX), |until| until.checked_sub(1))
        {
            let mut statement = connection.prepare_cached(
                "SELECT event_ms, available_ms, ingested_ms, kind, a, b, c, d, e, fields
                 FROM observation
                 WHERE series = ?1 AND available_ms >= ?2 AND available_ms <= ?3
                 ORDER BY available_ms, event_ms, key",
            )?;
            let from = from_ms.unwrap_or(i64::MIN);
            let mut rows = statement.query(params![series.id, from, last])?;
            while let Some(row) = rows.next()? {
                see(Scanned {
                    event_ms: row.get(0)?,
                    available_ms: row.get(1)?,
                    ingested_ms: row.get(2)?,
                    values: values::read(row, 3)?,
                });
            }
        }
        let mut spare = self.spare.lock().unwrap_or_else(PoisonError::into_inner);
        if spare.len() < SPARE_KEPT {
            spare.push(connection);
        }
        Ok(())
    }

    fn delete_range(
        &self,
        code: &SymbolCode,
        from_ms: i64,
        until_ms: i64,
    ) -> rusqlite::Result<usize> {
        let mut writer = locked(&self.writer);
        let transaction = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(series) = series_of(&transaction, code)? else {
            return Ok(0);
        };
        let (removed, Some(earliest)) = remove(&transaction, series.id, from_ms, until_ms)? else {
            return Ok(0);
        };
        revise(&transaction, &series, earliest)?;
        transaction.commit()?;
        Ok(removed)
    }

    fn clear_series(&self, code: &SymbolCode) -> rusqlite::Result<()> {
        let mut writer = locked(&self.writer);
        let transaction = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(series) = series_of(&transaction, code)? else {
            return Ok(());
        };
        transaction.execute("DELETE FROM checkpoint WHERE series = ?1", [series.id])?;
        let held: bool = transaction.query_row(
            "SELECT EXISTS (SELECT 1 FROM observation WHERE series = ?1)",
            [series.id],
            |row| row.get(0),
        )?;
        if held {
            // The observations stay with the old row, which gives up the code, and are swept
            // later. The new row goes on from its revision, or a reader would miss the change.
            transaction.execute(
                "UPDATE series SET code = ?2 || id WHERE id = ?1",
                params![series.id, CLEARED],
            )?;
            transaction.execute("INSERT INTO series (code) VALUES (?1)", [code.as_str()])?;
            let emptied = Series {
                id: transaction.last_insert_rowid(),
                revision: series.revision,
            };
            revise(&transaction, &emptied, i64::MIN)?;
        }
        transaction.commit()
    }

    fn sweep_some(&self) -> rusqlite::Result<bool> {
        let mut writer = locked(&self.writer);
        // The series is looked up under the write lock: the alert agent may sweep the same file,
        // and the id of a row it has removed can be another series' by now.
        let transaction = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let cleared: Option<i64> = transaction
            .prepare_cached("SELECT id FROM series WHERE code GLOB ?1 || '*' LIMIT 1")?
            .query_row([CLEARED], |row| row.get(0))
            .optional()?;
        let Some(series) = cleared else {
            return Ok(false);
        };
        let removed = transaction
            .prepare_cached(
                "DELETE FROM observation WHERE (series, available_ms, event_ms, key) IN (
                     SELECT series, available_ms, event_ms, key FROM observation
                     WHERE series = ?1 LIMIT ?2)",
            )?
            .execute(params![series, SWEPT as i64])?;
        if removed < SWEPT {
            transaction.execute("DELETE FROM change WHERE series = ?1", [series])?;
            transaction.execute("DELETE FROM series WHERE id = ?1", [series])?;
        }
        transaction.commit()?;
        Ok(true)
    }

    fn read_checkpoint(&self, code: &SymbolCode) -> rusqlite::Result<Option<i64>> {
        locked(&self.reader)
            .prepare_cached(
                "SELECT checkpoint.event_ms FROM checkpoint
                 JOIN series ON series.id = checkpoint.series WHERE series.code = ?1",
            )?
            .query_row([code.as_str()], |row| row.get(0))
            .optional()
    }

    fn write_checkpoint(&self, code: &SymbolCode, event_ms: i64) -> rusqlite::Result<()> {
        let mut writer = locked(&self.writer);
        let transaction = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "INSERT OR IGNORE INTO series (code) VALUES (?1)",
            [code.as_str()],
        )?;
        transaction.execute(
            "INSERT OR REPLACE INTO checkpoint (series, event_ms)
             SELECT id, ?2 FROM series WHERE code = ?1",
            params![code.as_str(), event_ms],
        )?;
        transaction.commit()
    }

    fn summary(&self, code: &SymbolCode) -> rusqlite::Result<Option<Coverage>> {
        locked(&self.reader)
            .prepare_cached(
                "SELECT first_event_ms, last_event_ms, count, last_ingested_ms
                 FROM series WHERE code = ?1 AND count > 0",
            )?
            .query_row([code.as_str()], |row| {
                Ok(Coverage {
                    first_event_ms: row.get(0)?,
                    last_event_ms: row.get(1)?,
                    count: row.get::<_, i64>(2)?.unsigned_abs(),
                    last_ingested_ms: row.get(3)?,
                })
            })
            .optional()
    }

    fn changes(&self, code: &SymbolCode, revision: u64) -> rusqlite::Result<Option<Change>> {
        let reader = locked(&self.reader);
        let Some(series) = series_of(&reader, code)? else {
            return Ok(None);
        };
        if series.revision <= revision {
            return Ok(None);
        }
        let (oldest, from_ms): (Option<i64>, Option<i64>) = reader.query_row(
            "SELECT MIN(revision), MIN(from_ms) FROM change WHERE series = ?1 AND revision > ?2",
            params![series.id, i64::try_from(revision).unwrap_or(i64::MAX)],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        // A revision after the reader's that was already forgotten could have touched anything.
        let complete = oldest.is_some_and(|oldest| oldest.unsigned_abs() == revision + 1);
        Ok(Some(Change {
            revision: series.revision,
            from_ms: from_ms.filter(|_| complete).unwrap_or(i64::MIN),
        }))
    }
}

impl ObservationStore for SqliteStore {
    fn write(&self, code: &SymbolCode, batch: &[Observation]) -> Result<WriteOutcome, StoreError> {
        self.write_batch(code, None, batch).map_err(failed)
    }

    fn replace(
        &self,
        code: &SymbolCode,
        from_ms: i64,
        until_ms: i64,
        batch: &[Observation],
    ) -> Result<WriteOutcome, StoreError> {
        self.write_batch(code, Some((from_ms, until_ms)), batch)
            .map_err(failed)
    }

    fn read(&self, code: &SymbolCode, range: Range) -> Result<Vec<Observation>, StoreError> {
        self.read_range(code, range).map_err(failed)
    }

    fn scan(
        &self,
        code: &SymbolCode,
        from_ms: Option<i64>,
        until_ms: Option<i64>,
        see: &mut dyn FnMut(Scanned),
    ) -> Result<(), StoreError> {
        self.scan_range(code, from_ms, until_ms, see)
            .map_err(failed)
    }

    fn delete(&self, code: &SymbolCode, from_ms: i64, until_ms: i64) -> Result<usize, StoreError> {
        self.delete_range(code, from_ms, until_ms).map_err(failed)
    }

    fn clear(&self, code: &SymbolCode) -> Result<(), StoreError> {
        self.clear_series(code).map_err(failed)
    }

    fn sweep(&self) -> Result<bool, StoreError> {
        self.sweep_some().map_err(failed)
    }

    fn checkpoint(&self, code: &SymbolCode) -> Result<Option<i64>, StoreError> {
        self.read_checkpoint(code).map_err(failed)
    }

    fn set_checkpoint(&self, code: &SymbolCode, event_ms: i64) -> Result<(), StoreError> {
        self.write_checkpoint(code, event_ms).map_err(failed)
    }

    fn coverage(&self, code: &SymbolCode) -> Result<Option<Coverage>, StoreError> {
        self.summary(code).map_err(failed)
    }

    fn revision(&self, code: &SymbolCode) -> Result<u64, StoreError> {
        let found = series_of(&locked(&self.reader), code).map_err(failed)?;
        Ok(found.map_or(0, |series| series.revision))
    }

    fn changed_since(
        &self,
        code: &SymbolCode,
        revision: u64,
    ) -> Result<Option<Change>, StoreError> {
        self.changes(code, revision).map_err(failed)
    }
}

#[cfg(test)]
mod tests;
