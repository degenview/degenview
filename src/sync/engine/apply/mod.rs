//! Applies fetched changes to the local stores, as one transaction.
//!
//! The rules this layer enforces:
//! * Every remote row is checked against this version's own model before it is written, and a
//!   table holding a row this version cannot read is never rewritten. What cannot be applied is
//!   kept in the inbox, not dropped.
//! * Before writing, the entity is recorded as "the cloud holds exactly this", so the write is
//!   not mistaken for a local edit and echoed back. Only what a merge added on top is uploaded.
//! * An edit beats a delete, whether the delete was fetched or is still queued here, and a Mac's
//!   Favorites list is never deleted by another Mac.
//! * Nothing is acknowledged to the core until the whole batch committed.
//!
//! This file holds the batch, the working copy of the tables, the dispatch by kind and the delete
//! of a plain row. Each kind's rules are in its own file (`simple`, `asset`, `script`, `alert`,
//! `layout`, `drawing`, `synced`, `paper`, `portfolio`); `retry` looks again at what the inbox kept.

use super::core::{RemoteBatch, RemoteRecord};
use super::merge::{Outcome, Side, Stamp, conflict_copy_name, merge};
use crate::model::encoding::sha256_hex;
use crate::store::Store;
use crate::store::sync::{
    ConflictRecord, EntityLink, EntityMeta, InboxRecord, OutboxOp, row_decodes,
};
use crate::sync::engine::SyncError;
use crate::sync::record::policy::{EntityKind, Merge, category_of, merge_of, setting_is_portable};
use crate::sync::record::project::{
    Projected, canonical_json, project_row_in, project_setting, project_transaction,
};
use crate::sync::record::scripts::ScriptSink;
use crate::sync::record::{FAVORITES_ID, RecordName};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

mod alert;
mod asset;
mod drawing;
mod layout;
mod paper;
mod portfolio;
mod retry;
mod script;
mod simple;
mod synced;

/// Why a fetched record was kept in the inbox, for the reasons an update can fix.
pub const UNKNOWN_TYPE: &str = "unknown_type";
pub const NEWER_SCHEMA: &str = "newer_schema";
/// A record this version cannot make a row of. Often it is one a newer version wrote under the
/// same schema number, naming something this one does not have (a new data source).
pub const INVALID: &str = "invalid";
/// The setting naming the version that last looked at the [`INVALID`] records again.
pub const INVALID_SEEN_BY: &str = "sync.invalid_seen_by";
/// A record kept because a table holds a row this version cannot read, so it cannot be rewritten.
pub const LOCAL_UNREADABLE: &str = "local_unreadable";
/// A deletion kept for the same reason. Its payload is empty; only the name matters.
pub const DELETE_PENDING: &str = "delete_pending";
/// A transaction or drawing kept until its portfolio or layout is here.
pub const ORPHAN: &str = "orphan";

/// Who is applying, and when. Passed in so applying is deterministic under test.
#[derive(Debug, Clone)]
pub struct ApplyCtx {
    pub device_id: String,
    pub device_name: String,
    pub now_ms: i64,
    /// `YYYY-MM-DD`, for naming conflict copies.
    pub date: String,
}

/// A record kept in the inbox, ready to be applied again.
pub fn remote_from_inbox(entry: &InboxRecord) -> Option<RemoteRecord> {
    let name = RecordName::parse(&entry.record_name)?;
    let value = serde_json::from_slice::<Value>(&entry.payload).ok()?;
    Some(RemoteRecord {
        record: crate::sync::record::SyncRecord {
            name,
            schema_version: entry.schema_version,
            revision: entry.revision,
            origin_device: entry.origin_device.clone(),
            modified_ms: entry.modified_ms,
            server_modified_ms: entry.server_modified_ms,
            payload: entry.payload.clone(),
        },
        value,
        system_fields: entry.system_fields.clone().unwrap_or_default(),
    })
}

/// What changed, so live owners (the watchlist store, the template stores) can reload.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ApplyReport {
    pub tables: BTreeSet<String>,
    pub settings: BTreeSet<String>,
    pub applied: usize,
    pub kept_local: usize,
    pub inboxed: usize,
    pub conflicts: usize,
    /// Alert changes queued for whichever process owns alert evaluation.
    pub alert_commands: usize,
}

pub fn apply_batch(
    store: &Store,
    scripts: &mut dyn ScriptSink,
    batch: &RemoteBatch,
    ctx: &ApplyCtx,
) -> Result<ApplyReport, SyncError> {
    store.in_transaction(|| {
        let mut work = Work::new(store, scripts, ctx);
        let mut records: Vec<&RemoteRecord> = batch.records.iter().collect();
        // Drawings in id order, so a fresh Mac stacks them in the order they were drawn.
        records.sort_by_key(|r| {
            (
                r.record.name.kind.prefix(),
                r.record.name.layout_drawing_parts().unwrap_or_default(),
                r.record.name.id.clone(),
            )
        });
        for record in records {
            work.apply_record(record)?;
        }
        // Layouts go first: a layout's drawings follow it, and a kept layout keeps its drawings.
        let mut deletions: Vec<&RecordName> = batch.deletions.iter().collect();
        // Portfolios too: a portfolio that is kept keeps its transactions.
        deletions.sort_by_key(|name| {
            (
                name.kind != EntityKind::Layout,
                name.kind != EntityKind::Portfolio,
            )
        });
        for name in deletions {
            work.apply_deletion(name)?;
        }
        work.retry_pending_deletions()?;
        work.retry_local_unreadable()?;
        work.retry_set_aside()?;
        work.retry_category_off()?;
        work.retry_orphans()?;
        work.retry_orphan_transactions()?;
        work.retry_held_ledgers()?;
        work.retry_busy_scripts()?;
        work.finish_ledgers()?;
        work.flush()?;
        work.flush_ledger_history()?;
        Ok(work.report)
    })
}

/// The local side of one entity.
struct Local {
    /// Index into the table's rows; unused for settings.
    index: usize,
    row: Value,
    projected_value: Value,
    hash: String,
    local_id: String,
}

struct Work<'a> {
    store: &'a Store,
    scripts: &'a mut dyn ScriptSink,
    ctx: &'a ApplyCtx,
    tables: HashMap<&'static str, Vec<Value>>,
    writable: HashMap<&'static str, bool>,
    dirty: BTreeSet<&'static str>,
    settings: BTreeMap<String, Option<Value>>,
    disabled: std::collections::HashSet<crate::sync::record::policy::Category>,
    report: ApplyReport,
    ids: crate::sync::record::ids::IdSpace,
    ledger: portfolio::Ledger,
}

pub fn table_of(kind: EntityKind) -> Option<&'static str> {
    match kind {
        EntityKind::Watchlist => Some("watchlist"),
        EntityKind::ChartTemplate => Some("chart_template"),
        EntityKind::EditorTheme => Some("editor_theme"),
        EntityKind::AppTheme => Some("app_theme"),
        EntityKind::DrawingTemplate => Some("drawing_template"),
        EntityKind::Layout | EntityKind::LayoutDrawing => Some("saved_view"),
        EntityKind::DrawingAsset => Some("drawing_asset"),
        EntityKind::SyncedDrawing => Some(crate::store::synced_drawing::TABLE),
        EntityKind::Alert => Some("price_alert"),
        EntityKind::Portfolio => Some("portfolio"),
        EntityKind::PortfolioTransaction => Some(portfolio::TRANSACTIONS),
        EntityKind::Setting | EntityKind::Script | EntityKind::PaperAccount => None,
    }
}

impl<'a> Work<'a> {
    fn new(store: &'a Store, scripts: &'a mut dyn ScriptSink, ctx: &'a ApplyCtx) -> Self {
        Self {
            store,
            scripts,
            ctx,
            tables: HashMap::new(),
            writable: HashMap::new(),
            dirty: BTreeSet::new(),
            settings: BTreeMap::new(),
            disabled: store.disabled_categories(),
            report: ApplyReport::default(),
            ids: store.id_space(),
            ledger: portfolio::Ledger::default(),
        }
    }

    // MARK: Table access

    /// Whether every existing row of the table is one this version can read and rewrite.
    fn table_writable(&mut self, table: &'static str) -> Result<bool, SyncError> {
        if let Some(known) = self.writable.get(table) {
            return Ok(*known);
        }
        let ok = match self.store.raw_rows(table) {
            Ok(rows) => rows.iter().all(|row| row_decodes(table, &row.to_string())),
            Err(_) => false,
        };
        self.writable.insert(table, ok);
        Ok(ok)
    }

    fn rows(&mut self, table: &'static str) -> Result<&mut Vec<Value>, SyncError> {
        if !self.tables.contains_key(table) {
            let rows = self.store.raw_rows(table)?;
            self.tables.insert(table, rows);
        }
        Ok(self.tables.get_mut(table).expect("just inserted"))
    }

    fn row_id(row: &Value) -> String {
        match row.get("id") {
            Some(Value::String(text)) => text.clone(),
            Some(other) => other.to_string(),
            None => String::new(),
        }
    }

    fn find_local(&mut self, kind: EntityKind, sync_id: &str) -> Result<Option<Local>, SyncError> {
        if kind == EntityKind::Setting {
            let current = match self.settings.get(sync_id) {
                Some(pending) => pending.clone(),
                None => self.store.raw_setting(sync_id)?,
            };
            let Some(row) = current else { return Ok(None) };
            let Some(projected) = project_setting(sync_id, &row.to_string()) else {
                return Ok(None);
            };
            return Ok(Some(Local {
                index: 0,
                projected_value: serde_json::from_slice(&projected.payload).unwrap_or(Value::Null),
                hash: projected.hash,
                local_id: sync_id.to_string(),
                row,
            }));
        }
        // One row at a time: loading the table would read every shared drawing.
        if kind == EntityKind::SyncedDrawing {
            return self.synced_local(sync_id);
        }
        let Some(table) = table_of(kind) else {
            return Ok(None);
        };
        let ids = self.ids;
        let rows = self.rows(table)?;
        let favorites = kind == EntityKind::Watchlist && sync_id == FAVORITES_ID;
        for (index, row) in rows.iter().enumerate() {
            let id = Self::row_id(row);
            // An entity's sync id is its row id (apart from the Favorites list, found by its
            // flag), so only the matching row needs projecting. Without this, applying n records
            // would project n rows n times.
            if favorites {
                if row.get("is_favorites").and_then(Value::as_bool) != Some(true) {
                    continue;
                }
            } else if kind != EntityKind::LayoutDrawing {
                // Only portfolios have counter ids that change on the way out.
                let row_sync_id = if matches!(
                    kind,
                    EntityKind::Portfolio | EntityKind::PortfolioTransaction
                ) {
                    ids.to_global_string(&id)
                } else {
                    id.clone()
                };
                if row_sync_id != sync_id {
                    continue;
                }
            }
            let entities = if kind == EntityKind::PortfolioTransaction {
                project_transaction(ids, &id, &row.to_string())
                    .into_iter()
                    .collect()
            } else {
                project_row_in(ids, table, &id, &row.to_string())
            };
            for entity in entities {
                if entity.kind == kind && entity.sync_id == sync_id {
                    return Ok(Some(Local {
                        index,
                        projected_value: serde_json::from_slice(&entity.payload)
                            .unwrap_or(Value::Null),
                        hash: entity.hash,
                        local_id: id,
                        row: row.clone(),
                    }));
                }
            }
        }
        Ok(None)
    }

    fn put_row(
        &mut self,
        table: &'static str,
        index: Option<usize>,
        row: Value,
    ) -> Result<(), SyncError> {
        let rows = self.rows(table)?;
        match index {
            Some(index) => rows[index] = row,
            None => rows.push(row),
        }
        self.dirty.insert(table);
        self.report.tables.insert(table.to_string());
        Ok(())
    }

    fn remove_row(&mut self, table: &'static str, index: usize) -> Result<(), SyncError> {
        self.rows(table)?.remove(index);
        self.dirty.insert(table);
        self.report.tables.insert(table.to_string());
        Ok(())
    }

    fn flush(&mut self) -> Result<(), SyncError> {
        let dirty: Vec<_> = self.dirty.iter().copied().collect();
        for table in dirty {
            let rows = self.tables.get(table).cloned().unwrap_or_default();
            self.store.write_raw_rows(table, &rows)?;
        }
        for (key, value) in std::mem::take(&mut self.settings) {
            self.store.write_raw_setting(&key, value.as_ref())?;
            self.report.settings.insert(key);
        }
        Ok(())
    }

    // MARK: Inbox

    fn keep(&mut self, record: &RemoteRecord, reason: &str) -> Result<(), SyncError> {
        self.store.put_inbox(
            &InboxRecord {
                record_name: record.record.name.render(),
                entity_type: record.record.name.kind.prefix().to_string(),
                schema_version: record.record.schema_version,
                reason: reason.to_string(),
                payload: record.record.payload.clone(),
                system_fields: Some(record.system_fields.clone()),
                revision: record.record.revision,
                origin_device: record.record.origin_device.clone(),
                modified_ms: record.record.modified_ms,
                server_modified_ms: record.record.server_modified_ms,
            },
            self.ctx.now_ms,
        )?;
        self.report.inboxed += 1;
        Ok(())
    }

    // MARK: Records

    fn apply_record(&mut self, record: &RemoteRecord) -> Result<(), SyncError> {
        // A late copy of a version iCloud has since replaced says nothing: not that another Mac
        // edited what is queued for deletion here, nor what a waiting edit should be merged with.
        let name = &record.record.name;
        if self
            .store
            .is_late_copy(&name.render(), record.record.server_modified_ms)?
        {
            self.report.kept_local += 1;
            return Ok(());
        }
        self.apply_admitted(record)
    }

    /// Applies a record that waited in the inbox. It was judged when it arrived, and is not a late
    /// copy for being the version this Mac last held of something it dropped with its portfolio or
    /// layout: iCloud still holds that one. Only a version taken in since makes it out of date.
    fn apply_waiting(&mut self, record: &RemoteRecord) -> Result<(), SyncError> {
        let name = &record.record.name;
        let held = self
            .store
            .entity_meta(name.kind, &name.id)?
            .and_then(|meta| meta.server_modified_ms);
        if record
            .record
            .server_modified_ms
            .is_some_and(|seen| held > Some(seen))
        {
            self.store.remove_inbox(&name.render())?;
            self.report.kept_local += 1;
            return Ok(());
        }
        self.apply_admitted(record)
    }

    fn apply_admitted(&mut self, record: &RemoteRecord) -> Result<(), SyncError> {
        // What was kept of this record is out of date: this copy replaces it, and is kept in
        // turn if it cannot be applied either. A stale one left behind would be applied by a
        // later update over what came after it.
        self.store.remove_inbox(&record.record.name.render())?;
        // A category the user switched off waits in the inbox, to be applied if it is switched on.
        let name = &record.record.name;
        if self.disabled.contains(&category_of(name.kind, &name.id)) {
            return self.keep(record, "category_off");
        }
        if self.queued_delete_stands(record)? {
            return Ok(());
        }
        match record.record.name.kind {
            EntityKind::Watchlist
            | EntityKind::ChartTemplate
            | EntityKind::DrawingTemplate
            | EntityKind::EditorTheme
            | EntityKind::AppTheme
            | EntityKind::Portfolio
            | EntityKind::Setting => self.apply_simple(record),
            EntityKind::PortfolioTransaction => self.apply_transaction(record),
            EntityKind::Layout => self.apply_layout(record),
            EntityKind::LayoutDrawing => self.apply_drawing(record),
            EntityKind::SyncedDrawing => self.apply_synced_drawing(record),
            EntityKind::DrawingAsset => self.apply_asset(record),
            EntityKind::Alert => self.apply_alert(record),
            EntityKind::Script => self.apply_script(record),
            EntityKind::PaperAccount => self.apply_paper(record),
        }
    }

    /// A fetched record meets a delete queued here. As this Mac last saw it, nobody has edited
    /// it and the delete stands; changed, the edit wins and the delete is withdrawn.
    fn queued_delete_stands(&mut self, record: &RemoteRecord) -> Result<bool, SyncError> {
        let name = &record.record.name;
        if !self.store.delete_queued(name.kind, &name.id)? {
            return Ok(false);
        }
        // What a drawing or a transaction was deleted along with: its layout or portfolio.
        let parent = match name.kind {
            EntityKind::LayoutDrawing => name
                .layout_drawing_parts()
                .map(|(layout, ..)| (EntityKind::Layout, layout.to_string())),
            EntityKind::PortfolioTransaction => record
                .value
                .get("portfolio_id")
                .and_then(Value::as_u64)
                .map(|portfolio| (EntityKind::Portfolio, portfolio.to_string())),
            _ => None,
        };
        if let Some((kind, id)) = parent {
            // Alone it cannot bring back what it was deleted with.
            if self.store.delete_queued(kind, &id)? {
                return Ok(true);
            }
            if kind == EntityKind::Portfolio && self.store.revival_covers(&id, &name.id) {
                self.store.withdraw_delete(name.kind, &name.id)?;
                return Ok(false);
            }
        }
        let seen = self
            .store
            .entity_meta(name.kind, &name.id)?
            .and_then(|meta| meta.synced_hash);
        if seen == Some(sha256_hex(&canonical_json(&record.value))) {
            return Ok(true);
        }
        self.store.withdraw_delete(name.kind, &name.id)?;
        Ok(false)
    }

    /// What an entity should become when the cloud's version meets this Mac's, in the shared
    /// (not the local) form. `None` when this Mac already holds something newer.
    fn merged_value(
        &mut self,
        record: &RemoteRecord,
        kind: EntityKind,
        id: &str,
        meta: Option<&EntityMeta>,
        local: Option<&Local>,
    ) -> Result<Option<Value>, SyncError> {
        let remote_hash = sha256_hex(&canonical_json(&record.value));
        let value = match local {
            None => record.value.clone(),
            Some(local) if local.hash == remote_hash => record.value.clone(),
            Some(local) => {
                let unchanged = meta.is_some_and(|m| {
                    !m.deleted && m.synced_hash.as_deref() == Some(local.hash.as_str())
                });
                if unchanged {
                    // We already hold something newer than this record: ignore the stale one.
                    if meta.is_some_and(|m| m.holds_newer(&record.record)) {
                        self.report.kept_local += 1;
                        return Ok(None);
                    }
                    record.value.clone()
                } else {
                    let base: Option<Value> = (merge_of(kind, id) == Merge::ThreeWay)
                        .then(|| meta.and_then(|m| m.base_payload.as_deref()))
                        .flatten()
                        .and_then(|bytes| serde_json::from_slice(bytes).ok());
                    let modified = self
                        .store
                        .outbox_entry(kind, id)?
                        .map_or(self.ctx.now_ms, |row| row.queued_ms);
                    let local_stamp = Stamp::new(
                        meta.map_or(1, |m| m.revision.max(1)) as u64,
                        modified,
                        self.ctx.device_id.clone(),
                    );
                    let remote_stamp = Stamp::new(
                        record.record.revision,
                        record.record.modified_ms,
                        record.record.origin_device.clone(),
                    );
                    match merge(
                        kind,
                        base.as_ref(),
                        Side {
                            value: &local.projected_value,
                            stamp: local_stamp,
                        },
                        Side {
                            value: &record.value,
                            stamp: remote_stamp,
                        },
                    ) {
                        Outcome::Resolved(value) | Outcome::Conflict { winner: value, .. } => value,
                    }
                }
            }
        };
        Ok(Some(value))
    }

    /// A transaction or drawing that goes with its portfolio or layout although iCloud still
    /// holds it, since the Mac that deleted the parent did not have it. iCloud does not send an
    /// unchanged record again, so a copy waits in the inbox, as one that arrived before its parent
    /// does: the parent's return brings it back, and the record's own deletion drops the copy.
    fn set_aside_child(&mut self, child: &Projected) -> Result<(), SyncError> {
        let meta = self.store.entity_meta(child.kind, &child.sync_id)?;
        let Some(meta) =
            meta.filter(|meta| !meta.deleted && meta.synced_hash.as_deref() == Some(&child.hash))
        else {
            return Ok(());
        };
        let Some(name) = RecordName::new(child.kind, child.sync_id.clone()) else {
            return Ok(());
        };
        self.store.put_inbox_copy(
            &InboxRecord {
                record_name: name.render(),
                entity_type: child.kind.prefix().to_string(),
                schema_version: crate::sync::record::SCHEMA_VERSION,
                reason: ORPHAN.to_string(),
                payload: child.payload.clone(),
                system_fields: meta.system_fields,
                revision: meta.revision.max(1) as u64,
                origin_device: meta.origin_device,
                modified_ms: meta.cloud_modified_ms.unwrap_or(self.ctx.now_ms),
                server_modified_ms: meta.server_modified_ms,
            },
            self.ctx.now_ms,
        )?;
        Ok(())
    }

    fn apply_deletion(&mut self, name: &RecordName) -> Result<(), SyncError> {
        let (kind, id) = (name.kind, name.id.as_str());
        // A copy set aside is for a record that still exists: it must not come back later.
        self.store.remove_inbox(&name.render())?;
        if kind == EntityKind::Setting && !setting_is_portable(id) {
            // A setting this version keeps on the Mac is not deleted, or tracked, from iCloud.
            return Ok(());
        }
        if self.disabled.contains(&category_of(kind, id)) {
            // Not applied; if the category returns, a reconcile re-uploads anything still here.
            return Ok(());
        }
        // Deleted here too and not sent yet. It goes only after one more fetch, so what is
        // uploaded again in between is seen rather than deleted.
        if let Some(queued) = self.store.outbox_entry(kind, id)?
            && queued.op == OutboxOp::Delete
        {
            self.store.renumber_outbox(&[queued.seq])?;
        }
        match kind {
            EntityKind::Layout => return self.delete_layout(id),
            EntityKind::LayoutDrawing => return self.delete_drawing(name),
            EntityKind::SyncedDrawing => return self.delete_synced_drawing(id),
            EntityKind::Alert => return self.delete_alert(id),
            EntityKind::Script => return self.delete_script(id),
            EntityKind::PortfolioTransaction => return self.delete_transaction(name),
            EntityKind::PaperAccount => return self.delete_paper(name),
            EntityKind::DrawingAsset => return self.keep_asset(id),
            _ => {}
        }
        if let Some(table) = table_of(kind)
            && !self.table_writable(table)?
        {
            // The delete cannot be applied to a table this version cannot rewrite. Keep it, by
            // name, and apply it when the table can be read: a checkpoint that moves on must not
            // leave the item here to be uploaded again.
            self.store.put_inbox(
                &InboxRecord {
                    record_name: name.render(),
                    entity_type: kind.prefix().to_string(),
                    schema_version: crate::sync::record::SCHEMA_VERSION,
                    reason: DELETE_PENDING.to_string(),
                    payload: Vec::new(),
                    system_fields: None,
                    revision: 0,
                    origin_device: String::new(),
                    modified_ms: self.ctx.now_ms,
                    server_modified_ms: None,
                },
                self.ctx.now_ms,
            )?;
            self.report.inboxed += 1;
            return Ok(());
        }
        let meta = self.store.entity_meta(kind, id)?;
        let Some(local) = self.find_local(kind, id)? else {
            self.store.tombstone_entity(kind, id, id, self.ctx.now_ms)?;
            return Ok(());
        };
        let edited_since = meta
            .as_ref()
            .is_none_or(|m| m.synced_hash.as_deref() != Some(local.hash.as_str()))
            || self
                .store
                .outbox_entry(kind, id)?
                .is_some_and(|row| row.op == OutboxOp::Upsert);
        let is_favorites = id == FAVORITES_ID;
        // A transaction added here, which the Mac that deleted the portfolio cannot have seen, is an edit.
        let new_transactions = kind == EntityKind::Portfolio
            && match local.row.get("id").and_then(Value::as_u64) {
                Some(portfolio) => self.has_unseen_transactions(portfolio)?,
                None => false,
            };
        if edited_since || new_transactions || is_favorites {
            // An edit beats a delete: the record comes back from this Mac.
            if kind == EntityKind::Portfolio {
                self.keep_portfolio(&local);
            }
            self.store.forget_synced(kind, id)?;
            self.store.queue_entity_upsert(kind, id, &local.local_id)?;
            self.report.kept_local += 1;
            return Ok(());
        }
        self.store
            .tombstone_entity(kind, id, &local.local_id, self.ctx.now_ms)?;
        self.store.cancel_outbox(kind, id)?;
        match table_of(kind) {
            Some(table) => self.remove_row(table, local.index)?,
            None => {
                self.settings.insert(id.to_string(), None);
            }
        }
        if kind == EntityKind::Portfolio {
            self.cascade_portfolio_delete(&local)?;
        }
        self.report.applied += 1;
        Ok(())
    }
}
