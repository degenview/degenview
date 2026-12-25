//! Drawings shared between charts ([`SyncedDrawing`]), one row each.
//!
//! Rows are written and removed one at a time, never as a collection: a row a newer build wrote
//! (with a scope this one does not know, say) is left where it is and holds nothing else up.

use super::Store;
use crate::model::drawings::synced::{Scope, SyncedDrawing};
use crate::sync::record::policy::EntityKind;
use rusqlite::{OptionalExtension, params};
use std::collections::HashSet;

pub const TABLE: &str = "synced_drawing";

impl Store {
    /// A counter the database itself raises on every change to the rows, whoever makes it, so a
    /// reader can ask cheaply whether to read them again.
    pub(in crate::store) fn create_synced_revision(&self) -> rusqlite::Result<()> {
        self.connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS synced_revision (n INTEGER NOT NULL);
             INSERT INTO synced_revision (n)
                SELECT 0 WHERE NOT EXISTS (SELECT 1 FROM synced_revision);",
        )?;
        for event in ["INSERT", "UPDATE", "DELETE"] {
            self.connection.execute_batch(&format!(
                "CREATE TRIGGER IF NOT EXISTS {TABLE}_{event} AFTER {event} ON {TABLE}
                 BEGIN UPDATE synced_revision SET n = n + 1; END;"
            ))?;
        }
        Ok(())
    }

    /// Changes whenever a shared drawing does.
    pub fn synced_revision(&self) -> rusqlite::Result<i64> {
        self.connection
            .prepare_cached("SELECT n FROM synced_revision")?
            .query_row([], |row| row.get(0))
    }

    /// Every shared drawing this build can read, in no particular order.
    pub fn synced_drawings(&self) -> rusqlite::Result<Vec<SyncedDrawing>> {
        let mut statement = self
            .connection
            .prepare(&format!("SELECT payload FROM {TABLE}"))?;
        let payloads = statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(payloads
            .iter()
            .filter_map(|payload| serde_json::from_str::<SyncedDrawing>(payload).ok())
            .filter(SyncedDrawing::is_sound)
            .collect())
    }

    /// The ids taken: of every row, readable or not, and of those deleted while sync was on.
    pub fn known_synced_ids(&self) -> rusqlite::Result<HashSet<u64>> {
        let mut statement = self.connection.prepare(&format!(
            "SELECT id FROM {TABLE}
             UNION SELECT sync_id FROM sync_entity WHERE entity_type = ?1 AND deleted = 1"
        ))?;
        let ids = statement
            .query_map([EntityKind::SyncedDrawing.prefix()], |row| {
                row.get::<_, String>(0)
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(ids.iter().filter_map(|id| id.parse().ok()).collect())
    }

    /// Writes `rows` over those of the same ids. With sync on, what changed is queued for upload
    /// in the same step.
    pub fn put_synced_drawings(&self, rows: &[SyncedDrawing]) -> rusqlite::Result<()> {
        self.in_transaction(|| {
            for row in rows {
                let payload = serde_json::to_string(row)
                    .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
                self.write_synced_payload(&row.id.to_string(), &payload)?;
            }
            Ok(())
        })
    }

    /// Removes the drawings `ids`. With sync on, other Macs remove them too.
    pub fn remove_synced_drawings(&self, ids: &[u64]) -> rusqlite::Result<()> {
        self.in_transaction(|| {
            for id in ids {
                self.delete_synced_payload(&id.to_string())?;
            }
            Ok(())
        })
    }

    /// Removes what is shared within `layouts`, which are gone.
    pub(in crate::store) fn remove_synced_of_layouts(
        &self,
        layouts: &HashSet<u64>,
    ) -> rusqlite::Result<()> {
        if layouts.is_empty() {
            return Ok(());
        }
        let ids: Vec<u64> = self
            .synced_drawings()?
            .into_iter()
            .filter(|row| matches!(row.scope, Scope::Layout(layout) if layouts.contains(&layout)))
            .map(|row| row.id)
            .collect();
        self.remove_synced_drawings(&ids)
    }

    /// The stored row `id`, as text.
    pub(crate) fn synced_payload(&self, id: &str) -> rusqlite::Result<Option<String>> {
        self.connection
            .query_row(
                &format!("SELECT payload FROM {TABLE} WHERE id = ?1"),
                [id],
                |row| row.get(0),
            )
            .optional()
    }

    /// Writes one row's text, queued for upload when it differs from what was there.
    pub(crate) fn write_synced_payload(&self, id: &str, payload: &str) -> rusqlite::Result<()> {
        let old = self.synced_payload(id)?;
        if old.as_deref() == Some(payload) {
            return Ok(());
        }
        self.connection.execute(
            &format!("INSERT OR REPLACE INTO {TABLE} (id, position, payload) VALUES (?1, 0, ?2)"),
            params![id, payload],
        )?;
        if self.sync_enabled() {
            let old: Vec<_> = old.into_iter().map(|old| (id.to_owned(), old)).collect();
            self.track_documents(TABLE, &old, &[(id.to_owned(), 0, payload.to_owned())])?;
        }
        Ok(())
    }

    /// Removes one row, queued as a delete.
    pub(crate) fn delete_synced_payload(&self, id: &str) -> rusqlite::Result<()> {
        let Some(old) = self.synced_payload(id)? else {
            return Ok(());
        };
        self.connection
            .execute(&format!("DELETE FROM {TABLE} WHERE id = ?1"), [id])?;
        if self.sync_enabled() {
            self.track_documents(TABLE, &[(id.to_owned(), old)], &[])?;
        }
        Ok(())
    }
}

impl crate::store::Document for SyncedDrawing {
    fn document_id(&self) -> String {
        self.id.to_string()
    }
}
