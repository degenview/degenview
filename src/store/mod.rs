//! SQLite persistence for user-authored data, mirroring the Swift `AppDatabase`.
//!
//! Document tables hold ordered lists of JSON payloads keyed by a stable id; the
//! `setting` table holds single keyed values. Payloads stay JSON so nested models
//! can evolve through serde defaults instead of schema migrations.

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub mod alert;
pub mod asset_store;
pub(crate) mod backup;
pub mod candle_archive;
pub mod chart;
mod custom;
pub mod daily_change;
mod deferred;
pub mod drawing_favorites;
pub mod drawing_template;
pub mod editor_theme;
pub mod frame_cache;
pub mod identity;
pub mod indicator_picker;
pub mod language;
pub mod mcp;
pub mod moment_format;
pub mod new_tab;
#[cfg(test)]
pub(crate) mod other_writer;
pub mod paper;
pub mod pine;
pub mod portfolio;
pub mod script_settings;
pub mod scripts;
pub mod sync;
pub mod synced_drawing;
pub mod timeframe_picker;
pub mod timezone;
pub mod watchlist;
pub mod webhook;

/// A store shared with the UI thread behind a mutex.
pub type SharedStore = Arc<Mutex<Store>>;

/// Opens the app's on-disk store. A storage failure must be visible to the caller.
pub fn open_default() -> Result<SharedStore, Box<dyn std::error::Error>> {
    let dir = crate::paths::data_dir().ok_or("cannot locate the application data directory")?;
    std::fs::create_dir_all(&dir)?;
    Ok(Arc::new(Mutex::new(Store::open(
        &dir.join("degenview.sqlite"),
    )?)))
}

impl Document for crate::model::tab::session::PersistedTab {
    fn document_id(&self) -> String {
        self.id().to_string()
    }
}

/// A row in a document table: a stable id plus an ordered JSON payload.
pub trait Document {
    fn document_id(&self) -> String;
}

pub(crate) const DOCUMENT_TABLES: [&str; 17] = [
    "saved_view",
    "chart_template",
    "drawing_template",
    "editor_theme",
    "tab",
    "watchlist",
    "drawing",
    "portfolio",
    "paper_account",
    "price_alert",
    "webhook_endpoint",
    "pine_alert_subscription",
    "mcp_client",
    "drawing_asset",
    "synced_drawing",
    "data_series",
    "data_source",
];

/// A table's kept records, by document id.
pub(in crate::store) type Records = serde_json::Map<String, serde_json::Value>;

/// Whose rows a table is being replaced with.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(in crate::store) enum Writer {
    /// The app's own, read and edited here: they say how things are.
    App,
    /// Rows passed on from elsewhere, which an older build may have stripped.
    Elsewhere,
}

/// Puts back on rows what an older build dropped from them. Only on what the app reads: iCloud
/// Sync works on the stored rows, whose hashes it keeps.
fn restore_kept(kept: &Records, rows: &mut [serde_json::Value]) {
    for row in rows {
        let id = row.get("id").map(ToString::to_string).unwrap_or_default();
        if let Some(record) = kept.get(&id) {
            chart::kept_timeframes::restore(row, record);
        }
    }
}

/// A row that is JSON and not what the reader expects.
fn undecodable(error: serde_json::Error) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(error))
}

/// A setting that maps ids to entries, as [`Store::setting_entries`] finds it.
pub enum SettingEntries {
    /// Nothing is stored.
    Missing,
    /// What is stored is no map, or no JSON at all, so which ids it holds entries for is lost.
    Unreadable,
    /// The entries, still as JSON; the ids that are no numbers are left out.
    Entries(std::collections::HashMap<u64, serde_json::Value>),
}

/// A part of an open transaction (a savepoint), undone when dropped unless kept: on an error, a
/// panic caught further out, or a release that failed.
struct Part<'a> {
    connection: &'a Connection,
    kept: bool,
}

impl<'a> Part<'a> {
    fn begin(connection: &'a Connection) -> rusqlite::Result<Self> {
        connection.execute_batch("SAVEPOINT nested")?;
        Ok(Self {
            connection,
            kept: false,
        })
    }

    fn keep(mut self) -> rusqlite::Result<()> {
        self.connection.execute_batch("RELEASE nested")?;
        self.kept = true;
        Ok(())
    }
}

impl Drop for Part<'_> {
    fn drop(&mut self) {
        if !self.kept {
            // Nothing to do about a failure: SQLite may have undone the whole transaction.
            let _ = self
                .connection
                .execute_batch("ROLLBACK TO nested; RELEASE nested");
        }
    }
}

pub struct Store {
    connection: Connection,
    /// What the UI reads every frame (the saved-layout index, script alerts, webhook endpoints),
    /// rebuilt only when the database changed (see `frame_cache`).
    frame_caches: frame_cache::FrameCaches,
    /// Settings chosen and still being written (see `deferred`).
    deferred: deferred::Deferred,
}

impl Store {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        let connection = Connection::open(path)?;
        connection.busy_timeout(Duration::from_secs(5))?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        let store = Self {
            connection,
            frame_caches: Default::default(),
            deferred: Default::default(),
        };
        store.create_schema()?;
        Ok(store)
    }

    /// The connection, for a test that plants a row the app would never write.
    #[cfg(test)]
    pub(crate) fn raw_connection(&self) -> &Connection {
        &self.connection
    }

    #[cfg(test)]
    pub fn open_in_memory() -> rusqlite::Result<Self> {
        let connection = Connection::open_in_memory()?;
        connection.busy_timeout(Duration::from_secs(5))?;
        let store = Self {
            connection,
            frame_caches: Default::default(),
            deferred: Default::default(),
        };
        store.create_schema()?;
        Ok(store)
    }

    fn create_schema(&self) -> rusqlite::Result<()> {
        for table in DOCUMENT_TABLES {
            self.connection.execute_batch(&format!(
                "CREATE TABLE IF NOT EXISTS {table} (
                    id TEXT PRIMARY KEY,
                    position INTEGER NOT NULL,
                    payload TEXT NOT NULL
                );"
            ))?;
        }
        self.connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS setting (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS window_group (
                position INTEGER PRIMARY KEY,
                tab_ids TEXT NOT NULL
            );",
        )?;
        self.create_synced_revision()?;

        // Portfolio ledger. Transaction order is significant to validation, so `position`
        // preserves it; snapshots are append-only history kept in rowid order.
        self.connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS portfolio_transaction (
                id TEXT PRIMARY KEY,
                portfolio_id TEXT NOT NULL,
                timestamp INTEGER NOT NULL,
                position INTEGER NOT NULL,
                payload TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS portfolio_transaction_on_portfolio
                ON portfolio_transaction (portfolio_id, timestamp);
            CREATE TABLE IF NOT EXISTS portfolio_snapshot (
                rowid INTEGER PRIMARY KEY AUTOINCREMENT,
                portfolio_id TEXT NOT NULL,
                timestamp INTEGER NOT NULL,
                payload TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS portfolio_snapshot_on_portfolio
                ON portfolio_snapshot (portfolio_id, timestamp);",
        )?;

        // Paper trading. Collections owned by one account, kept in engine order via the rowid.
        for table in [
            "paper_order",
            "paper_fill",
            "paper_position",
            "paper_order_event",
            "paper_closed_trade",
            "paper_journal",
        ] {
            self.connection.execute_batch(&format!(
                "CREATE TABLE IF NOT EXISTS {table} (
                    rowid INTEGER PRIMARY KEY AUTOINCREMENT,
                    account_id TEXT NOT NULL,
                    payload TEXT NOT NULL
                );
                CREATE INDEX IF NOT EXISTS {table}_on_account ON {table} (account_id);"
            ))?;
        }

        // Alerts: fired events (rewritten whole on each snapshot save) and the GUI -> runtime
        // command queue (deleted once applied).
        self.connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS alert_event (
                rowid INTEGER PRIMARY KEY AUTOINCREMENT,
                alert_id TEXT NOT NULL,
                timestamp INTEGER NOT NULL,
                payload TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS alert_event_on_alert ON alert_event (alert_id);
            CREATE TABLE IF NOT EXISTS alert_command (
                id TEXT PRIMARY KEY,
                created_at INTEGER NOT NULL,
                payload TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS alert_command_on_created_at ON alert_command (created_at);",
        )?;

        // Pine deliveries are claimed before notification/webhook dispatch. `dedupe_key` is null
        // for `alert.freq_all` (every execution is distinct) and stable per subscription, call
        // site, bar, and frequency for the once-per-bar modes.
        self.connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS pine_alert_event (
                id TEXT PRIMARY KEY,
                subscription_id TEXT NOT NULL,
                dedupe_key TEXT UNIQUE,
                timestamp INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS pine_alert_event_on_subscription
                ON pine_alert_event (subscription_id, timestamp);",
        )?;

        // Webhook delivery attempts. A row is claimed (`pending`) before the request goes out,
        // and the unique key means one trigger reaches one endpoint once, even if two processes
        // both see the trigger. No URL, payload or response body is stored.
        self.connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS webhook_delivery (
                id TEXT PRIMARY KEY,
                endpoint_id TEXT NOT NULL,
                source TEXT NOT NULL,
                event_id TEXT,
                timestamp INTEGER NOT NULL,
                state TEXT NOT NULL,
                status_code INTEGER,
                duration REAL,
                error TEXT,
                UNIQUE (source, event_id, endpoint_id)
            );
            CREATE INDEX IF NOT EXISTS webhook_delivery_on_event ON webhook_delivery (event_id);",
        )?;

        // The MCP activity log: one row per tool call an agent made, local to this Mac (it is not
        // a document table and never synced). Bounded by `store::mcp::audit`.
        self.connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS mcp_audit (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                at_ms INTEGER NOT NULL,
                payload TEXT NOT NULL
            );",
        )?;

        self.create_sync_schema()
    }

    // MARK: Documents

    pub fn documents<T: DeserializeOwned>(&self, table: &str) -> Vec<T> {
        if let Some(kept) = self.kept_of(table) {
            // Lossy, as below: a row that cannot be read costs only itself.
            let mut rows: Vec<serde_json::Value> =
                self.payloads(&format!("SELECT payload FROM {table} ORDER BY position"));
            restore_kept(&kept, &mut rows);
            return rows
                .into_iter()
                .filter_map(|row| serde_json::from_value(row).ok())
                .collect();
        }
        let mut statement = self
            .connection
            .prepare(&format!("SELECT payload FROM {table} ORDER BY position"))
            .ok();
        statement
            .as_mut()
            .map(|statement| {
                statement
                    .query_map([], |row| row.get::<_, String>(0))
                    .ok()
                    .map(|rows| {
                        rows.filter_map(Result::ok)
                            .filter_map(|payload| serde_json::from_str(&payload).ok())
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .unwrap_or_default()
    }

    /// Reads a collection that will be edited and written back. A bad row must stop the edit.
    pub fn documents_strict<T: DeserializeOwned>(&self, table: &str) -> rusqlite::Result<Vec<T>> {
        if let Some(kept) = self.kept_of(table) {
            let mut rows: Vec<serde_json::Value> =
                self.payloads_strict(&format!("SELECT payload FROM {table} ORDER BY position"))?;
            restore_kept(&kept, &mut rows);
            return rows
                .into_iter()
                .map(|row| serde_json::from_value(row).map_err(undecodable))
                .collect();
        }
        self.payloads_strict(&format!("SELECT payload FROM {table} ORDER BY position"))
    }

    /// The records of `table` (`chart::kept_timeframes`), when it has any: without one its rows
    /// are read as every other table's.
    pub(in crate::store) fn kept_of(&self, table: &str) -> Option<Records> {
        if !chart::kept_timeframes::keeps(table) {
            return None;
        }
        let mut kept: Records = self.setting(chart::kept_timeframes::KEY)?;
        match kept.remove(table) {
            Some(serde_json::Value::Object(records)) => Some(records),
            _ => None,
        }
    }

    /// Records what an older build would drop from the rows of `table` as they are written.
    fn keep_timeframes(
        &self,
        table: &str,
        encoded: &[(String, i64, String)],
        writer: Writer,
    ) -> rusqlite::Result<()> {
        use chart::kept_timeframes::{KEY, Says, says};
        let previous = self.kept_of(table);
        let mut records = Records::new();
        for (id, _, payload) in encoded {
            // Most rows say nothing, and with nothing to carry over need no parsing.
            if previous.is_none() && !payload.contains("\"timeframe\":false") {
                continue;
            }
            let Ok(row) = serde_json::from_str(payload) else {
                continue;
            };
            let record = match says(&row) {
                Says::Unlinked(record) => Some(record),
                Says::Linked => None,
                Says::Nothing if writer == Writer::Elsewhere => previous
                    .as_ref()
                    .and_then(|previous| previous.get(id).cloned()),
                Says::Nothing => None,
            };
            if let Some(record) = record {
                records.insert(id.clone(), record);
            }
        }
        let mut kept: Records = self.setting(KEY).unwrap_or_default();
        if records.is_empty() {
            if kept.remove(table).is_none() {
                return Ok(());
            }
        } else {
            kept.insert(table.to_owned(), records.into());
        }
        self.set_setting(KEY, &kept)
    }

    pub fn replace_documents<T: Serialize + DeserializeOwned + Document>(
        &self,
        table: &str,
        items: &[T],
    ) -> rusqlite::Result<()> {
        self.replace_written_by(table, items, Writer::App)
    }

    /// [`Self::replace_documents`], saying whose rows these are.
    pub(in crate::store) fn replace_written_by<T: Serialize + DeserializeOwned + Document>(
        &self,
        table: &str,
        items: &[T],
        writer: Writer,
    ) -> rusqlite::Result<()> {
        let encoded: Vec<_> = items
            .iter()
            .enumerate()
            .map(|(position, item)| {
                let payload = serde_json::to_string(item)
                    .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
                Ok((item.document_id(), position as i64, payload))
            })
            .collect::<rusqlite::Result<_>>()?;
        self.in_transaction(|| {
            // Refuse to rewrite a collection containing rows this version cannot decode.
            // This also protects callers still using the lossy `documents` read. Asked with
            // the write lock held, so these are the rows that get replaced.
            self.documents_strict::<T>(table)?;
            // With sync on, the upload intent commits with the rows or not at all.
            let tracked = self.tracked_old_rows(table)?;
            self.connection
                .execute(&format!("DELETE FROM {table}"), [])?;
            let mut statement = self.connection.prepare(&format!(
                "INSERT INTO {table} (id, position, payload) VALUES (?1, ?2, ?3)"
            ))?;
            for (id, position, payload) in &encoded {
                statement.execute(rusqlite::params![id, position, payload])?;
            }
            if let Some(old) = tracked {
                self.track_documents(table, &old, &encoded)?;
            }
            if chart::kept_timeframes::keeps(table) {
                self.keep_timeframes(table, &encoded, writer)?;
            }
            Ok(())
        })
    }

    // MARK: Payload rows

    /// Decodes `payload` rows from an arbitrary query, skipping any that no longer decode.
    /// For append-only tables where one bad row must not erase the rest.
    fn payloads<T: DeserializeOwned>(&self, sql: &str) -> Vec<T> {
        let Ok(mut statement) = self.connection.prepare(sql) else {
            return Vec::new();
        };
        statement
            .query_map([], |row| row.get::<_, String>(0))
            .ok()
            .map(|rows| {
                rows.filter_map(Result::ok)
                    .filter_map(|payload| serde_json::from_str(&payload).ok())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Like `payloads`, but a row that no longer decodes fails the read. For stores that
    /// rewrite what they load, where skipping a row would erase it on the next write.
    fn payloads_strict<T: DeserializeOwned>(&self, sql: &str) -> rusqlite::Result<Vec<T>> {
        let mut statement = self.connection.prepare(sql)?;
        let payloads: Vec<String> = statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        payloads
            .into_iter()
            .map(|payload| {
                serde_json::from_str(&payload).map_err(|error| {
                    rusqlite::Error::FromSqlConversionFailure(
                        0,
                        rusqlite::types::Type::Text,
                        Box::new(error),
                    )
                })
            })
            .collect()
    }

    /// Runs `f` as one transaction: a mid-write failure rolls everything back, so a multi-table
    /// replacement (portfolio/paper/alert snapshots) never leaves a partial row set. Every write
    /// of more than one statement goes through here.
    ///
    /// The write lock is taken before anything is read. Another connection (the background alert
    /// service, a second process) may be writing: taking the lock up front waits for it up to the
    /// busy timeout, while a transaction that has read and only then writes is refused at once.
    ///
    /// Inside a transaction already open, `f` runs as a part of it that rolls back on its own.
    ///
    /// Whatever decides what the write replaces or removes is read inside `f`: before the lock,
    /// another connection can still change it.
    pub(crate) fn in_transaction<R, E: From<rusqlite::Error>>(
        &self,
        f: impl FnOnce() -> Result<R, E>,
    ) -> Result<R, E> {
        if self.connection.is_autocommit() {
            // Rolls back when dropped: on an error, a panic or a commit that failed.
            let transaction =
                Transaction::new_unchecked(&self.connection, TransactionBehavior::Immediate)?;
            let value = f()?;
            transaction.commit()?;
            return Ok(value);
        }
        let part = Part::begin(&self.connection)?;
        let value = f()?;
        part.keep()?;
        Ok(value)
    }

    // MARK: Settings

    pub fn setting<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        self.setting_strict(key).ok().flatten()
    }

    /// A missing key is distinct from a stored value this version cannot decode.
    pub fn setting_strict<T: DeserializeOwned>(&self, key: &str) -> rusqlite::Result<Option<T>> {
        let value: Option<String> = self
            .connection
            .query_row("SELECT value FROM setting WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()?;
        value
            .map(|value| {
                serde_json::from_str(&value).map_err(|error| {
                    rusqlite::Error::FromSqlConversionFailure(
                        0,
                        rusqlite::types::Type::Text,
                        Box::new(error),
                    )
                })
            })
            .transpose()
    }

    /// Reads a setting that maps ids to entries as they are stored, for what the app derives again
    /// (a retry state, not anything the person entered) and leaves each entry to be decoded by
    /// the reader: one that this version cannot read then costs only itself. Only the database
    /// failing fails the read; what is edited and written back, which a bad entry must stop, is
    /// read with [`Self::setting_strict`].
    pub fn setting_entries(&self, key: &str) -> rusqlite::Result<SettingEntries> {
        let value: Option<String> = self
            .connection
            .query_row("SELECT value FROM setting WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()?;
        let Some(value) = value else {
            return Ok(SettingEntries::Missing);
        };
        Ok(
            match serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&value) {
                Ok(entries) => SettingEntries::Entries(
                    entries
                        .into_iter()
                        .filter_map(|(id, entry)| Some((id.parse().ok()?, entry)))
                        .collect(),
                ),
                Err(_) => SettingEntries::Unreadable,
            },
        )
    }

    pub fn set_setting<T: Serialize>(&self, key: &str, value: &T) -> rusqlite::Result<()> {
        let payload = serde_json::to_string(value)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        self.write_setting(key, Some(&payload))
    }

    /// Writes or clears a setting. A portable one also queues its upload in the same savepoint.
    fn write_setting(&self, key: &str, value: Option<&str>) -> rusqlite::Result<()> {
        let tracked = sync::tracks_setting(key) && self.sync_enabled();
        if !tracked {
            return self.apply_setting(key, value);
        }
        self.in_transaction(|| {
            let old: Option<String> = self
                .connection
                .query_row("SELECT value FROM setting WHERE key = ?1", [key], |row| {
                    row.get(0)
                })
                .optional()?;
            self.apply_setting(key, value)?;
            self.track_setting(key, old.as_deref(), value)
        })
    }

    fn apply_setting(&self, key: &str, value: Option<&str>) -> rusqlite::Result<()> {
        match value {
            Some(value) => self.connection.execute(
                "INSERT OR REPLACE INTO setting (key, value) VALUES (?1, ?2)",
                rusqlite::params![key, value],
            ),
            None => self
                .connection
                .execute("DELETE FROM setting WHERE key = ?1", [key]),
        }?;
        Ok(())
    }

    pub fn remove_setting(&self, key: &str) -> rusqlite::Result<()> {
        self.write_setting(key, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use other_writer::{database, while_another_writes};
    use serde::{Deserialize, Serialize};

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Doc {
        id: String,
        name: String,
    }

    impl Document for Doc {
        fn document_id(&self) -> String {
            self.id.clone()
        }
    }

    #[test]
    fn documents_round_trip_in_order() {
        let store = Store::open_in_memory().expect("open");
        let docs = vec![
            Doc {
                id: "a".into(),
                name: "first".into(),
            },
            Doc {
                id: "b".into(),
                name: "second".into(),
            },
        ];
        store.replace_documents("tab", &docs).expect("write");
        let loaded: Vec<Doc> = store.documents("tab");
        assert_eq!(loaded, docs);
    }

    #[test]
    fn settings_round_trip_and_remove() {
        let store = Store::open_in_memory().expect("open");
        store
            .set_setting("window_frame", &"42,42,800,600")
            .expect("write");
        assert_eq!(
            store.setting::<String>("window_frame").as_deref(),
            Some("42,42,800,600")
        );
        store.remove_setting("window_frame").expect("remove");
        assert!(store.setting::<String>("window_frame").is_none());
    }

    #[test]
    fn strict_setting_distinguishes_missing_and_unreadable() {
        let store = Store::open_in_memory().expect("open");
        assert_eq!(store.setting_strict::<u64>("counter").expect("read"), None);
        store
            .connection
            .execute(
                "INSERT INTO setting (key, value) VALUES ('counter', 'bad')",
                [],
            )
            .expect("seed");
        assert!(store.setting_strict::<u64>("counter").is_err());
    }

    #[test]
    fn undecodable_rows_are_skipped() {
        let store = Store::open_in_memory().expect("open");
        store
            .connection
            .execute(
                "INSERT INTO tab (id, position, payload) VALUES ('x', 0, 'not json')",
                [],
            )
            .expect("insert bad row");
        let loaded: Vec<Doc> = store.documents("tab");
        assert!(loaded.is_empty());
    }

    #[test]
    fn replacing_documents_rolls_back_after_an_insert_error() {
        let store = Store::open_in_memory().expect("open");
        let original = Doc {
            id: "old".into(),
            name: "Original".into(),
        };
        store
            .replace_documents("tab", std::slice::from_ref(&original))
            .expect("seed");
        store
            .connection
            .execute_batch(
                "CREATE TRIGGER reject_bad_tab BEFORE INSERT ON tab
             WHEN NEW.id = 'bad' BEGIN SELECT RAISE(ABORT, 'bad row'); END;",
            )
            .expect("trigger");
        let replacement = [
            Doc {
                id: "new".into(),
                name: "New".into(),
            },
            Doc {
                id: "bad".into(),
                name: "Bad".into(),
            },
        ];
        assert!(store.replace_documents("tab", &replacement).is_err());
        assert_eq!(store.documents::<Doc>("tab"), vec![original]);
    }

    #[test]
    fn replacing_documents_preserves_unreadable_rows() {
        let store = Store::open_in_memory().expect("open");
        store
            .connection
            .execute(
                "INSERT INTO tab (id, position, payload) VALUES ('old', 0, 'not json')",
                [],
            )
            .expect("seed");
        assert!(store.documents_strict::<Doc>("tab").is_err());
        assert!(store.replace_documents::<Doc>("tab", &[]).is_err());
        let payload: String = store
            .connection
            .query_row("SELECT payload FROM tab WHERE id = 'old'", [], |row| {
                row.get(0)
            })
            .expect("old row remains");
        assert_eq!(payload, "not json");
    }

    /// A writer that reads before it writes is refused at once, busy timeout or not, unless it
    /// holds the write lock first.
    #[test]
    fn a_save_waits_for_another_writer_instead_of_failing() {
        let path = database("writers");
        let store = Store::open(&path).expect("open");
        let paper = store.paper_trading().expect("paper");
        let ledger = store.portfolio_ledger().expect("ledger");

        while_another_writes(&path, "", || store.save_paper_trading(&paper)).expect("paper");
        while_another_writes(&path, "", || store.save_portfolio_ledger(&ledger))
            .expect("portfolio");
        // A transaction that reads first, as every save with iCloud Sync on does.
        let reads_first = || {
            store.in_transaction(|| {
                store.setting::<String>("k");
                store.set_setting("k", &"v")
            })
        };
        while_another_writes(&path, "", reads_first).expect("setting");
    }

    #[test]
    fn a_row_committed_while_the_save_waited_is_validated_like_any_other() {
        let path = database("late-row");
        let store = Store::open(&path).expect("open");
        let items: Vec<Doc> = Vec::new();
        let late = "INSERT INTO saved_view (id, position, payload) VALUES ('late', 0, '{}')";

        let saved = while_another_writes(&path, late, || {
            store.replace_documents("saved_view", &items)
        });

        assert!(saved.is_err(), "a row it cannot read is never written over");
        let kept: i64 = store
            .connection
            .query_row("SELECT COUNT(*) FROM saved_view", [], |row| row.get(0))
            .expect("count");
        assert_eq!(kept, 1);
    }

    #[test]
    fn a_nested_write_that_panics_is_rolled_back_even_when_the_panic_is_caught() {
        let store = Store::open_in_memory().expect("open");
        let outer: rusqlite::Result<()> = store.in_transaction(|| {
            store.set_setting("outer", &1)?;
            let nested = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                store.in_transaction(|| -> rusqlite::Result<()> {
                    store.set_setting("inner", &1)?;
                    panic!("half way");
                })
            }));
            assert!(nested.is_err());
            Ok(())
        });
        outer.expect("outer");
        assert_eq!(store.setting::<u32>("outer"), Some(1));
        assert_eq!(store.setting::<u32>("inner"), None);
    }

    #[test]
    fn a_mid_transaction_failure_rolls_everything_back() {
        let store = Store::open_in_memory().expect("open");
        let result: rusqlite::Result<()> = store.in_transaction(|| {
            store.set_setting("half.written", &"value").expect("write");
            Err(rusqlite::Error::QueryReturnedNoRows)
        });
        assert!(result.is_err());
        assert!(
            store.setting::<String>("half.written").is_none(),
            "the write before the failure must be rolled back"
        );
    }
}
