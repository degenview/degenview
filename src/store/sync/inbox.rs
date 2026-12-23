//! `sync_inbox`: remote records kept instead of applied (a newer schema, an unknown type, an
//! orphan), to be reconsidered later.

use crate::store::Store;
use rusqlite::params;

/// The reason of a layout drawing left unapplied because it counts fewer changes than the version
/// held. Usually a late copy of an older one; it can also be another drawing an older build gave
/// the same id, so a delete made here asks iCloud what it holds before it goes.
pub const OLDER_COPY: &str = "older_copy";

/// A remote record kept in `sync_inbox` instead of being applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxRecord {
    pub record_name: String,
    pub entity_type: String,
    pub schema_version: u32,
    /// `newer_schema`, `invalid`, `unknown_type`, `orphan`, `initial_pending` or [`OLDER_COPY`].
    pub reason: String,
    pub payload: Vec<u8>,
    pub system_fields: Option<Vec<u8>>,
    pub revision: u64,
    pub origin_device: String,
    pub modified_ms: i64,
}

impl Store {
    /// Keeps a remote record that is not applied, to be reconsidered later (an update may teach
    /// this version to read it).
    pub fn put_inbox(&self, record: &InboxRecord, now_ms: i64) -> rusqlite::Result<()> {
        self.insert_inbox("REPLACE", record, now_ms)?;
        Ok(())
    }

    /// Keeps this Mac's copy of a record, unless one of it waits already: that is what iCloud
    /// sent, and newer. Whether it was kept.
    pub fn put_inbox_copy(&self, record: &InboxRecord, now_ms: i64) -> rusqlite::Result<bool> {
        Ok(self.insert_inbox("IGNORE", record, now_ms)? > 0)
    }

    fn insert_inbox(
        &self,
        on_conflict: &str,
        record: &InboxRecord,
        now_ms: i64,
    ) -> rusqlite::Result<usize> {
        self.connection.execute(
            &format!(
                "INSERT OR {on_conflict} INTO sync_inbox
                    (record_name, entity_type, schema_version, reason, payload, system_fields,
                     revision, origin_device, modified_ms, received_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)"
            ),
            params![
                record.record_name,
                record.entity_type,
                record.schema_version,
                record.reason,
                record.payload,
                record.system_fields,
                record.revision as i64,
                record.origin_device,
                record.modified_ms,
                now_ms
            ],
        )
    }

    pub fn inbox(&self) -> rusqlite::Result<Vec<InboxRecord>> {
        let mut statement = self.connection.prepare(
            "SELECT record_name, entity_type, schema_version, reason, payload, system_fields,
                revision, origin_device, modified_ms
             FROM sync_inbox ORDER BY received_ms, record_name",
        )?;
        statement
            .query_map([], |row| {
                Ok(InboxRecord {
                    record_name: row.get(0)?,
                    entity_type: row.get(1)?,
                    schema_version: row.get(2)?,
                    reason: row.get(3)?,
                    payload: row.get(4)?,
                    system_fields: row.get(5)?,
                    revision: row.get::<_, i64>(6)? as u64,
                    origin_device: row.get(7)?,
                    modified_ms: row.get(8)?,
                })
            })?
            .collect()
    }

    /// How many kept records are waiting for one of `reasons`, without reading their payloads.
    pub fn inbox_count(&self, reasons: &[&str]) -> rusqlite::Result<usize> {
        let mut total = 0;
        for reason in reasons {
            total += self.connection.query_row(
                "SELECT COUNT(*) FROM sync_inbox WHERE reason = ?1",
                [reason],
                |row| row.get::<_, i64>(0).map(|count| count as usize),
            )?;
        }
        Ok(total)
    }

    /// Drops the kept records waiting for one of `reasons` that iCloud has moved on from: since
    /// they arrived, this Mac and the cloud have agreed on that entity (a later copy applied, or
    /// an upload accepted over it). Applying one would bring back what was replaced. Revisions
    /// cannot say this: a local edit raises them before anything is sent.
    pub fn remove_superseded_inbox(&self, reasons: &[&str]) -> rusqlite::Result<()> {
        for reason in reasons {
            self.connection.execute(
                "DELETE FROM sync_inbox WHERE reason = ?1 AND EXISTS (
                    SELECT 1 FROM sync_entity AS entity
                    WHERE sync_inbox.record_name = entity.entity_type || '.' || entity.sync_id
                      AND entity.cloud_modified_ms > sync_inbox.received_ms)",
                [reason],
            )?;
        }
        Ok(())
    }

    pub fn remove_inbox(&self, record_name: &str) -> rusqlite::Result<()> {
        self.connection.execute(
            "DELETE FROM sync_inbox WHERE record_name = ?1",
            [record_name],
        )?;
        Ok(())
    }

    /// Removes a set-aside record only if it is waiting for one of `reasons`. Used when the cloud
    /// deletes a record whose name this version cannot parse: the copy it kept must not come back.
    pub fn remove_inbox_if_reason(
        &self,
        record_name: &str,
        reasons: &[&str],
    ) -> rusqlite::Result<()> {
        for reason in reasons {
            self.connection.execute(
                "DELETE FROM sync_inbox WHERE record_name = ?1 AND reason = ?2",
                params![record_name, reason],
            )?;
        }
        Ok(())
    }
}
