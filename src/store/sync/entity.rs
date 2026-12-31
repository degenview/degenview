//! `sync_entity`: what the cloud is known to hold for each entity (its hash, change tag,
//! revision and agreed base payload), linked after a remote apply and tombstoned after a delete.

use crate::store::Store;
use crate::sync::record::policy::EntityKind;
use crate::sync::record::{RecordName, SyncRecord};
use rusqlite::{OptionalExtension, params};

/// What the cloud holds for an entity after a remote record was applied locally.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityLink {
    pub kind: EntityKind,
    pub sync_id: String,
    pub local_id: String,
    pub synced_hash: String,
    pub system_fields: Vec<u8>,
    pub server_modified_ms: Option<i64>,
    pub base_payload: Option<Vec<u8>>,
    pub revision: i64,
    pub origin_device: String,
    pub now_ms: i64,
}

/// Sync bookkeeping for one entity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityMeta {
    pub revision: i64,
    pub origin_device: String,
    pub synced_hash: Option<String>,
    pub system_fields: Option<Vec<u8>>,
    pub deleted: bool,
    pub deleted_ms: Option<i64>,
    /// The last payload both sides agreed on, kept for kinds that merge three ways.
    pub base_payload: Option<Vec<u8>>,
    /// When iCloud last accepted or sent this record, as this Mac saw it.
    pub cloud_modified_ms: Option<i64>,
    /// When iCloud saved the version `system_fields` tags, by its own clock. Without a tag, when it
    /// saved the last version this Mac held before the item was deleted.
    pub server_modified_ms: Option<i64>,
}

/// One version of a record as iCloud saved it: the change tag needed to save over it, and when
/// its server saved it. The two are stored together; only what was deleted keeps its time alone.
#[derive(Debug, Clone, Copy)]
pub struct CloudVersion<'a> {
    pub system_fields: &'a [u8],
    pub server_modified_ms: Option<i64>,
}

impl EntityMeta {
    /// Whether what is held here is newer than `record`, for a copy nobody has edited since it was
    /// agreed. Server time says so: revisions cannot across a deletion, as a record uploaded again
    /// counts from the start, below what a Mac that missed the deletion holds.
    pub fn holds_newer(&self, record: &SyncRecord) -> bool {
        match record.server_modified_ms {
            // Held without one, iCloud's copy of it was forgotten: nothing from there is older.
            Some(seen) => self.server_modified_ms > Some(seen),
            // No tag to read a time from: the revision is all there is.
            None => u64::try_from(self.revision).is_ok_and(|held| held > record.revision),
        }
    }
}

impl Store {
    /// Entities the cloud is known to hold, as `(kind, sync_id)`: confirmed uploads and applied
    /// remote records, excluding deletions.
    pub fn synced_entities(&self) -> rusqlite::Result<Vec<(EntityKind, String)>> {
        let mut statement = self.connection.prepare(
            "SELECT entity_type, sync_id FROM sync_entity WHERE deleted = 0 AND synced_hash IS NOT NULL",
        )?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows
            .into_iter()
            .filter_map(|(kind, id)| Some((EntityKind::from_prefix(&kind)?, id)))
            .collect())
    }

    /// Sync metadata for one entity.
    pub fn entity_meta(
        &self,
        kind: EntityKind,
        sync_id: &str,
    ) -> rusqlite::Result<Option<EntityMeta>> {
        self.connection
            .query_row(
                "SELECT logical_revision, origin_device, synced_hash, system_fields, deleted, deleted_ms,
                    base_payload, cloud_modified_ms, server_modified_ms
                 FROM sync_entity WHERE entity_type = ?1 AND sync_id = ?2",
                params![kind.prefix(), sync_id],
                |row| {
                    Ok(EntityMeta {
                        revision: row.get(0)?,
                        origin_device: row.get(1)?,
                        synced_hash: row.get(2)?,
                        system_fields: row.get(3)?,
                        deleted: row.get(4)?,
                        deleted_ms: row.get(5)?,
                        base_payload: row.get(6)?,
                        cloud_modified_ms: row.get(7)?,
                        server_modified_ms: row.get(8)?,
                    })
                },
            )
            .optional()
    }

    /// Whether `record_name` is held, or waits in the inbox, as iCloud saved it after
    /// `server_modified_ms`: what carries that time is then a late copy, and changes nothing. So is
    /// the very version that was deleted, or one before it: a record uploaded again is saved later.
    pub fn is_late_copy(
        &self,
        record_name: &str,
        server_modified_ms: Option<i64>,
    ) -> rusqlite::Result<bool> {
        let Some(seen) = server_modified_ms else {
            return Ok(false);
        };
        if let Some(name) = RecordName::parse(record_name)
            && self
                .entity_meta(name.kind, &name.id)?
                .and_then(|meta| {
                    let held = meta.server_modified_ms?;
                    let deleted = meta.system_fields.is_none();
                    Some(held > seen || (deleted && held == seen))
                })
                .unwrap_or(false)
        {
            return Ok(true);
        }
        self.connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM sync_inbox
             WHERE record_name = ?1 AND server_modified_ms > ?2)",
            params![record_name, seen],
            |row| row.get(0),
        )
    }

    /// Builds before server times were kept stored only a version's change tag, which carries the
    /// time: `server_modified` reads it from there.
    pub fn date_cloud_versions(
        &self,
        server_modified: impl Fn(&[u8]) -> Option<i64>,
    ) -> rusqlite::Result<()> {
        self.in_transaction(|| {
            for table in ["sync_entity", "sync_inbox"] {
                let undated = self
                    .connection
                    .prepare(&format!(
                        "SELECT rowid, system_fields FROM {table}
                         WHERE server_modified_ms IS NULL AND system_fields IS NOT NULL"
                    ))?
                    .query_map([], |row| {
                        Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                for (rowid, system_fields) in undated {
                    if let Some(ms) = server_modified(&system_fields) {
                        self.connection.execute(
                            &format!("UPDATE {table} SET server_modified_ms = ?2 WHERE rowid = ?1"),
                            params![rowid, ms],
                        )?;
                    }
                }
            }
            Ok(())
        })
    }

    /// Records the payload both sides last agreed on, for kinds that merge three ways.
    pub fn set_base_payload(
        &self,
        kind: EntityKind,
        sync_id: &str,
        payload: &[u8],
    ) -> rusqlite::Result<()> {
        self.connection.execute(
            "UPDATE sync_entity SET base_payload = ?3 WHERE entity_type = ?1 AND sync_id = ?2",
            params![kind.prefix(), sync_id, payload],
        )?;
        Ok(())
    }

    /// This Mac and iCloud turn out to hold the same content: counts as iCloud does, unless an
    /// upload is still waiting. See [`Store::link_entity`].
    pub fn adopt_revision(
        &self,
        kind: EntityKind,
        sync_id: &str,
        cloud_revision: u64,
    ) -> rusqlite::Result<()> {
        let revision = i64::try_from(cloud_revision).unwrap_or(i64::MAX - 1);
        self.connection.execute(
            "UPDATE sync_entity SET logical_revision = CASE WHEN EXISTS
                (SELECT 1 FROM sync_outbox
                 WHERE entity_type = ?1 AND sync_id = ?2 AND op = 'upsert')
                THEN MAX(logical_revision, ?3 + 1) ELSE ?3 END
             WHERE entity_type = ?1 AND sync_id = ?2",
            params![kind.prefix(), sync_id, revision],
        )?;
        Ok(())
    }

    /// This Mac is about to save over the cloud's version: takes its change tag and counts on from
    /// its revision, since a Mac with nothing but revisions to go by discards a save older than
    /// the one it holds.
    pub fn save_over(
        &self,
        kind: EntityKind,
        sync_id: &str,
        version: CloudVersion,
        cloud_revision: u64,
    ) -> rusqlite::Result<()> {
        let next = i64::try_from(cloud_revision.saturating_add(1)).unwrap_or(i64::MAX);
        self.connection.execute(
            "UPDATE sync_entity SET system_fields = ?3, logical_revision = MAX(logical_revision, ?4),
                server_modified_ms = ?5
             WHERE entity_type = ?1 AND sync_id = ?2",
            params![
                kind.prefix(),
                sync_id,
                version.system_fields,
                next,
                version.server_modified_ms
            ],
        )?;
        Ok(())
    }

    /// Keeps the cloud's change tag current without touching the outbox.
    pub fn set_system_fields(
        &self,
        kind: EntityKind,
        sync_id: &str,
        version: CloudVersion,
    ) -> rusqlite::Result<()> {
        self.connection.execute(
            "UPDATE sync_entity SET system_fields = ?3, server_modified_ms = ?4
             WHERE entity_type = ?1 AND sync_id = ?2",
            params![
                kind.prefix(),
                sync_id,
                version.system_fields,
                version.server_modified_ms
            ],
        )?;
        Ok(())
    }

    /// Forgets the cloud's change tag for one entity so the next save creates it afresh.
    pub fn clear_system_fields(&self, kind: EntityKind, sync_id: &str) -> rusqlite::Result<()> {
        self.connection.execute(
            "UPDATE sync_entity SET system_fields = NULL, server_modified_ms = NULL
             WHERE entity_type = ?1 AND sync_id = ?2",
            params![kind.prefix(), sync_id],
        )?;
        Ok(())
    }

    /// iCloud lost its keys or the zone was wiped: nothing is known to be in the cloud any more.
    pub fn forget_cloud_state(&self) -> rusqlite::Result<()> {
        self.connection.execute(
            "UPDATE sync_entity SET system_fields = NULL, server_modified_ms = NULL, synced_hash = NULL
             WHERE deleted = 0",
            [],
        )?;
        Ok(())
    }

    /// iCloud is about to list all it holds: whatever it lists is there, also what this Mac took
    /// for deleted.
    pub fn forget_deleted_versions(&self) -> rusqlite::Result<()> {
        self.connection.execute(
            "UPDATE sync_entity SET server_modified_ms = NULL WHERE system_fields IS NULL",
            [],
        )?;
        Ok(())
    }

    /// A deletion of this record that may be older than the version held: should iCloud send that
    /// version, it is no late copy.
    pub fn doubt_deletion(&self, kind: EntityKind, sync_id: &str) -> rusqlite::Result<()> {
        self.connection.execute(
            "UPDATE sync_entity SET server_modified_ms = NULL
             WHERE entity_type = ?1 AND sync_id = ?2",
            params![kind.prefix(), sync_id],
        )?;
        Ok(())
    }

    /// Records that the cloud holds exactly `link.synced_hash` for this entity, so writing that
    /// content locally is not an edit.
    pub fn link_entity(&self, link: &EntityLink) -> rusqlite::Result<()> {
        self.connection.execute(
            "INSERT INTO sync_entity
                (entity_type, sync_id, local_id, logical_revision, origin_device, synced_hash,
                 base_payload, system_fields, cloud_modified_ms, server_modified_ms, deleted, deleted_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 0, NULL)
             ON CONFLICT (entity_type, sync_id) DO UPDATE SET
                local_id = excluded.local_id,
                -- With nothing waiting, the cloud's count: edits and deletes it never saw would
                -- make the next edit from elsewhere look stale. A waiting upload will carry this
                -- Mac's count there, so that one is kept, above the cloud's: a late copy of an
                -- older version must not lower it.
                logical_revision = CASE WHEN EXISTS
                    (SELECT 1 FROM sync_outbox
                     WHERE entity_type = ?1 AND sync_id = ?2 AND op = 'upsert')
                    THEN MAX(logical_revision, excluded.logical_revision + 1)
                    ELSE excluded.logical_revision END,
                synced_hash = excluded.synced_hash,
                local_hash = excluded.synced_hash,
                base_payload = excluded.base_payload,
                system_fields = excluded.system_fields,
                cloud_modified_ms = excluded.cloud_modified_ms,
                server_modified_ms = excluded.server_modified_ms,
                deleted = 0, deleted_ms = NULL",
            params![
                link.kind.prefix(),
                link.sync_id,
                link.local_id,
                link.revision,
                link.origin_device,
                link.synced_hash,
                link.base_payload,
                link.system_fields,
                link.now_ms,
                link.server_modified_ms
            ],
        )?;
        Ok(())
    }

    /// The entity is gone locally and in the cloud. When its version was saved is kept: a copy of
    /// it can still arrive ([`Store::is_late_copy`]).
    pub fn tombstone_entity(
        &self,
        kind: EntityKind,
        sync_id: &str,
        local_id: &str,
        now_ms: i64,
    ) -> rusqlite::Result<()> {
        self.connection.execute(
            "INSERT INTO sync_entity
                (entity_type, sync_id, local_id, logical_revision, origin_device, deleted, deleted_ms)
             VALUES (?1, ?2, ?3, 1, '', 1, ?4)
             ON CONFLICT (entity_type, sync_id) DO UPDATE SET
                synced_hash = NULL, system_fields = NULL,
                base_payload = NULL, local_hash = NULL,
                deleted = 1, deleted_ms = excluded.deleted_ms",
            params![kind.prefix(), sync_id, local_id, now_ms],
        )?;
        Ok(())
    }

    /// Forgets what the cloud holds for an entity that must be uploaded again as new.
    pub fn forget_synced(&self, kind: EntityKind, sync_id: &str) -> rusqlite::Result<()> {
        self.connection.execute(
            "UPDATE sync_entity SET synced_hash = NULL, system_fields = NULL, server_modified_ms = NULL,
                base_payload = NULL, local_hash = NULL, deleted = 0, deleted_ms = NULL
             WHERE entity_type = ?1 AND sync_id = ?2",
            params![kind.prefix(), sync_id],
        )?;
        Ok(())
    }
}
