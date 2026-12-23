//! Drawings shared between charts, applied one row at a time: the later edit wins, and an edit
//! beats a delete. One for a layout this Mac does not hold is stored all the same: nothing shows
//! it until the layout is there.

use super::{
    EntityKind, EntityLink, LOCAL_UNREADABLE, Local, OutboxOp, RemoteRecord, Work, canonical_json,
    project_row_in, sha256_hex,
};
use crate::model::drawings::synced::{Scope, SyncedDrawing};
use crate::store::synced_drawing::TABLE;
use crate::sync::engine::SyncError;
use serde_json::Value;

const KIND: EntityKind = EntityKind::SyncedDrawing;

/// The row `value` holds, when it is one this version can show.
fn row_of(value: &Value) -> Option<SyncedDrawing> {
    serde_json::from_value::<SyncedDrawing>(value.clone())
        .ok()
        .filter(SyncedDrawing::is_sound)
}

impl Work<'_> {
    /// This Mac's row `id`, in the local and the shared form.
    pub(super) fn synced_local(&self, id: &str) -> Result<Option<Local>, SyncError> {
        let Some(payload) = self.store.synced_payload(id)? else {
            return Ok(None);
        };
        let Some(entity) = project_row_in(self.ids, TABLE, id, &payload).pop() else {
            return Ok(None);
        };
        Ok(Some(Local {
            index: 0,
            row: serde_json::from_str(&payload).unwrap_or(Value::Null),
            projected_value: serde_json::from_slice(&entity.payload).unwrap_or(Value::Null),
            hash: entity.hash,
            local_id: id.to_string(),
        }))
    }

    pub(super) fn apply_synced_drawing(&mut self, record: &RemoteRecord) -> Result<(), SyncError> {
        let id = record.record.name.id.clone();
        if row_of(&record.value).is_none_or(|row| row.id.to_string() != id) {
            return self.keep(record, "invalid");
        }
        let local = self.synced_local(&id)?;
        // A row a newer version wrote here is not one to write over.
        if local.as_ref().is_some_and(|l| row_of(&l.row).is_none()) {
            return self.keep(record, LOCAL_UNREADABLE);
        }
        let meta = self.store.entity_meta(KIND, &id)?;
        let Some(value) = self.merged_value(record, KIND, &id, meta.as_ref(), local.as_ref())?
        else {
            return Ok(());
        };
        if row_of(&value).is_none() {
            return self.keep(record, "invalid");
        }
        // Linked first, so that writing what the cloud holds is not queued back to it.
        self.store.link_entity(&EntityLink {
            kind: KIND,
            sync_id: id.clone(),
            local_id: id.clone(),
            synced_hash: sha256_hex(&canonical_json(&record.value)),
            system_fields: record.system_fields.clone(),
            server_modified_ms: record.record.server_modified_ms,
            base_payload: None,
            revision: record.record.revision as i64,
            origin_device: record.record.origin_device.clone(),
            now_ms: self.ctx.now_ms,
        })?;
        if local.is_none_or(|local| local.projected_value != value) {
            let payload = String::from_utf8_lossy(&canonical_json(&value)).into_owned();
            self.store.write_synced_payload(&id, &payload)?;
            self.report.tables.insert(TABLE.to_string());
        }
        self.report.applied += 1;
        Ok(())
    }

    pub(super) fn delete_synced_drawing(&mut self, id: &str) -> Result<(), SyncError> {
        let Some(local) = self.synced_local(id)? else {
            self.store.tombstone_entity(KIND, id, id, self.ctx.now_ms)?;
            return Ok(());
        };
        let meta = self.store.entity_meta(KIND, id)?;
        let edited_since = meta.is_none_or(|m| m.synced_hash.as_deref() != Some(&*local.hash))
            || self
                .store
                .outbox_entry(KIND, id)?
                .is_some_and(|row| row.op == OutboxOp::Upsert);
        if edited_since {
            return self.keep_synced(id);
        }
        self.drop_synced(id)
    }

    /// Sends this Mac's row back up: it is staying.
    fn keep_synced(&mut self, id: &str) -> Result<(), SyncError> {
        self.store.forget_synced(KIND, id)?;
        self.store.queue_entity_upsert(KIND, id, id)?;
        self.report.kept_local += 1;
        Ok(())
    }

    /// Removes a row another Mac removed, without telling it back.
    fn drop_synced(&mut self, id: &str) -> Result<(), SyncError> {
        self.store.tombstone_entity(KIND, id, id, self.ctx.now_ms)?;
        self.store.cancel_outbox(KIND, id)?;
        self.store.delete_synced_payload(id)?;
        self.report.tables.insert(TABLE.to_string());
        self.report.applied += 1;
        Ok(())
    }

    /// What is shared within `layout` goes with it, or stays with it.
    pub(super) fn follow_layout(&mut self, layout: &str, kept: bool) -> Result<(), SyncError> {
        let Ok(layout) = layout.parse::<u64>() else {
            return Ok(());
        };
        let ids: Vec<String> = self
            .store
            .synced_drawings()?
            .into_iter()
            .filter(|row| row.scope == Scope::Layout(layout))
            .map(|row| row.id.to_string())
            .collect();
        for id in ids {
            if kept {
                self.keep_synced(&id)?;
            } else {
                self.drop_synced(&id)?;
            }
        }
        Ok(())
    }
}
