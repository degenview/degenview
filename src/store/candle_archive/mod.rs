//! The archive of candles kept for good: a SQLite file of its own beside the app's database
//! (`candle-archive.sqlite` in the data directory), so years of half hours neither slow the app's
//! store nor go with a cache clearing, and it can be copied or kept on its own. It holds what a
//! rationed provider (Tiingo) downloaded and what its socket built since, and is market data, not
//! the person's: it never syncs.
//!
//! - `series`: one row per market and candle length, with the span downloaded of it.
//! - `candle`: the candles, keyed by series and open time.
//! - `request`: when each request to a source was made, for its hourly and daily budget. The app
//!   and its alert agent both open the file, so the budget is the account's, not a process's.
//! - `download`: how many candles each source downloaded each UTC day, for its monthly budget.

use degenview_market_core::{DataSource, Kline, Timeframe};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use std::path::Path;
use std::time::Duration;

const DAY_MS: i64 = 86_400_000;
/// The layout of the file's tables, stamped in `PRAGMA user_version`. A file kept for good outlives
/// builds: raise this when a table changes, and bring an older file up to it in `with`.
const SCHEMA_VERSION: i64 = 1;
/// How long a request is remembered: a day, the longest budget a plan counts, and a margin.
const REQUESTS_KEPT_MS: i64 = 2 * DAY_MS;

/// A market's candles of one length, as the archive files them.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct SeriesKey {
    pub source: DataSource,
    pub symbol: String,
    pub length: Timeframe,
}

/// The span `[start_ms, end_ms)` downloaded of a series.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Span {
    pub start_ms: i64,
    pub end_ms: i64,
}

pub struct CandleArchiveStore {
    connection: Connection,
}

impl CandleArchiveStore {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        let connection = Connection::open(path)?;
        connection.busy_timeout(Duration::from_secs(5))?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(None, "synchronous", "NORMAL")?;
        Self::with(connection)
    }

    /// An archive that lives as long as the value: for tests.
    #[cfg(test)]
    pub fn in_memory() -> rusqlite::Result<Self> {
        Self::with(Connection::open_in_memory()?)
    }

    fn with(connection: Connection) -> rusqlite::Result<Self> {
        let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version > SCHEMA_VERSION {
            // Written by a newer DegenView, in a layout this one does not know: left as it is.
            return Err(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_SCHEMA),
                Some(format!(
                    "the file has layout {version}, this version of DegenView knows {SCHEMA_VERSION}"
                )),
            ));
        }
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS series (
                 id INTEGER PRIMARY KEY,
                 source TEXT NOT NULL,
                 symbol TEXT NOT NULL,
                 length TEXT NOT NULL,
                 covered_from INTEGER,
                 covered_to INTEGER,
                 UNIQUE (source, symbol, length)
             );
             CREATE TABLE IF NOT EXISTS candle (
                 series INTEGER NOT NULL REFERENCES series (id),
                 open_time INTEGER NOT NULL,
                 close_time INTEGER NOT NULL,
                 open REAL NOT NULL,
                 high REAL NOT NULL,
                 low REAL NOT NULL,
                 close REAL NOT NULL,
                 volume REAL NOT NULL,
                 PRIMARY KEY (series, open_time)
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS request (
                 source TEXT NOT NULL,
                 at_ms INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS request_by_time ON request (source, at_ms);
             CREATE TABLE IF NOT EXISTS download (
                 source TEXT NOT NULL,
                 day INTEGER NOT NULL,
                 candles INTEGER NOT NULL,
                 PRIMARY KEY (source, day)
             ) WITHOUT ROWID;",
        )?;
        connection.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        Ok(Self { connection })
    }

    /// The row id of `key`, if it was ever stored.
    fn series_id(&self, key: &SeriesKey) -> rusqlite::Result<Option<i64>> {
        self.connection
            .query_row(
                "SELECT id FROM series WHERE source = ?1 AND symbol = ?2 AND length = ?3",
                params![key.source.watchlist_slug(), key.symbol, key.length.label()],
                |row| row.get(0),
            )
            .optional()
    }

    /// The stored candles of `key` that open in `[start_ms, end_ms)`, the newest `max`, oldest first.
    pub fn candles(
        &self,
        key: &SeriesKey,
        start_ms: i64,
        end_ms: i64,
        max: usize,
    ) -> rusqlite::Result<Vec<Kline>> {
        let Some(id) = self.series_id(key)? else {
            return Ok(Vec::new());
        };
        let mut statement = self.connection.prepare_cached(
            "SELECT open_time, close_time, open, high, low, close, volume FROM candle
             WHERE series = ?1 AND open_time >= ?2 AND open_time < ?3
             ORDER BY open_time DESC LIMIT ?4",
        )?;
        let limit = i64::try_from(max).unwrap_or(i64::MAX);
        let mut candles = statement
            .query_map(params![id, start_ms, end_ms, limit], |row| {
                Ok(Kline {
                    open_time: row.get(0)?,
                    close_time: row.get(1)?,
                    open: row.get(2)?,
                    high: row.get(3)?,
                    low: row.get(4)?,
                    close: row.get(5)?,
                    volume: row.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        candles.reverse();
        Ok(candles)
    }

    /// Stores `candles` under `key`, each replacing a stored one of its open time, and joins
    /// `downloaded` to the span downloaded of it: their union when they meet, `downloaded` alone
    /// past a gap. One transaction.
    pub fn store(
        &mut self,
        key: &SeriesKey,
        candles: &[Kline],
        downloaded: Option<Span>,
    ) -> rusqlite::Result<()> {
        let transaction = self.connection.transaction()?;
        let id = put(&transaction, key, candles)?;
        if let Some(span) = downloaded {
            let held: (Option<i64>, Option<i64>) = transaction.query_row(
                "SELECT covered_from, covered_to FROM series WHERE id = ?1",
                params![id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            let joined = match held {
                (Some(from), Some(to)) if span.start_ms <= to && from <= span.end_ms => Span {
                    start_ms: from.min(span.start_ms),
                    end_ms: to.max(span.end_ms),
                },
                _ => span,
            };
            transaction.execute(
                "UPDATE series SET covered_from = ?2, covered_to = ?3 WHERE id = ?1",
                params![id, joined.start_ms, joined.end_ms],
            )?;
        }
        transaction.commit()
    }

    /// Replaces the candle of `key` that opens at `open_time` with what `merge` makes of the one
    /// stored and the span downloaded; `None` leaves it. The write lock is taken before they are
    /// read, so a download by the alert agent cannot land between the read and the write.
    pub fn merge(
        &mut self,
        key: &SeriesKey,
        open_time: i64,
        merge: impl FnOnce(Option<&Kline>, Option<Span>) -> Option<Kline>,
    ) -> rusqlite::Result<()> {
        let transaction =
            Transaction::new_unchecked(&self.connection, TransactionBehavior::Immediate)?;
        let held = self.candles(key, open_time, open_time.saturating_add(1), 1)?;
        if let Some(candle) = merge(held.first(), self.coverage(key)?) {
            put(&transaction, key, std::slice::from_ref(&candle))?;
        }
        transaction.commit()
    }

    /// Deletes every candle and span of `source`. What was requested and downloaded stays: the plan was spent
    /// whether or not its answers are kept. The file keeps its size until [`Self::compact`].
    pub fn delete_candles(&mut self, source: DataSource) -> rusqlite::Result<()> {
        let transaction = self.connection.transaction()?;
        let slug = source.watchlist_slug();
        transaction.execute(
            "DELETE FROM candle WHERE series IN (SELECT id FROM series WHERE source = ?1)",
            [slug],
        )?;
        transaction.execute("DELETE FROM series WHERE source = ?1", [slug])?;
        transaction.commit()
    }

    /// Gives the space of what was deleted back. It can fail where the delete did not: the disk is
    /// full, or the alert agent holds the file.
    pub fn compact(&mut self) -> rusqlite::Result<()> {
        self.connection.execute_batch("VACUUM")?;
        // The rewrite went through the write-ahead log: empty that too.
        self.connection
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
    }

    /// The span downloaded of `key`, if any.
    pub fn coverage(&self, key: &SeriesKey) -> rusqlite::Result<Option<Span>> {
        let span: Option<(Option<i64>, Option<i64>)> = self
            .connection
            .query_row(
                "SELECT covered_from, covered_to FROM series
                 WHERE source = ?1 AND symbol = ?2 AND length = ?3",
                params![key.source.watchlist_slug(), key.symbol, key.length.label()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        Ok(match span {
            Some((Some(start_ms), Some(end_ms))) => Some(Span { start_ms, end_ms }),
            _ => None,
        })
    }

    /// Records a request to `source` at `at_ms`, and forgets the ones older than any budget asks
    /// about ([`REQUESTS_KEPT_MS`]).
    pub fn record_request(&self, source: DataSource, at_ms: i64) -> rusqlite::Result<()> {
        self.connection.execute(
            "INSERT INTO request (source, at_ms) VALUES (?1, ?2)",
            params![source.watchlist_slug(), at_ms],
        )?;
        self.connection.execute(
            "DELETE FROM request WHERE at_ms < ?1",
            params![at_ms - REQUESTS_KEPT_MS],
        )?;
        Ok(())
    }

    /// The requests to `source` recorded from `since_ms` on.
    pub fn requests_since(&self, source: DataSource, since_ms: i64) -> rusqlite::Result<u64> {
        let count: i64 = self.connection.query_row(
            "SELECT COUNT(*) FROM request WHERE source = ?1 AND at_ms >= ?2",
            params![source.watchlist_slug(), since_ms],
            |row| row.get(0),
        )?;
        Ok(u64::try_from(count).unwrap_or(0))
    }

    /// Adds `candles` to what `source` downloaded on the UTC day of `at_ms`.
    pub fn record_download(
        &self,
        source: DataSource,
        at_ms: i64,
        candles: usize,
    ) -> rusqlite::Result<()> {
        self.connection.execute(
            "INSERT INTO download (source, day, candles) VALUES (?1, ?2, ?3)
             ON CONFLICT (source, day) DO UPDATE SET candles = candles + excluded.candles",
            params![
                source.watchlist_slug(),
                at_ms.div_euclid(DAY_MS),
                i64::try_from(candles).unwrap_or(i64::MAX)
            ],
        )?;
        Ok(())
    }

    /// The candles `source` downloaded on the UTC days from the one of `since_ms` on.
    pub fn downloaded_since(&self, source: DataSource, since_ms: i64) -> rusqlite::Result<u64> {
        let total: i64 = self.connection.query_row(
            "SELECT COALESCE(SUM(candles), 0) FROM download WHERE source = ?1 AND day >= ?2",
            params![source.watchlist_slug(), since_ms.div_euclid(DAY_MS)],
            |row| row.get(0),
        )?;
        Ok(u64::try_from(total).unwrap_or(0))
    }
}

/// Writes `candles` under `key`, filing the series if it is new, and answers its row id.
fn put(connection: &Connection, key: &SeriesKey, candles: &[Kline]) -> rusqlite::Result<i64> {
    connection.execute(
        "INSERT OR IGNORE INTO series (source, symbol, length) VALUES (?1, ?2, ?3)",
        params![key.source.watchlist_slug(), key.symbol, key.length.label()],
    )?;
    let id: i64 = connection.query_row(
        "SELECT id FROM series WHERE source = ?1 AND symbol = ?2 AND length = ?3",
        params![key.source.watchlist_slug(), key.symbol, key.length.label()],
        |row| row.get(0),
    )?;
    {
        let mut insert = connection.prepare_cached(
            "INSERT OR REPLACE INTO candle
             (series, open_time, close_time, open, high, low, close, volume)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )?;
        for candle in candles {
            insert.execute(params![
                id,
                candle.open_time,
                candle.close_time,
                candle.open,
                candle.high,
                candle.low,
                candle.close,
                candle.volume,
            ])?;
        }
    }
    Ok(id)
}

#[cfg(test)]
mod tests;
