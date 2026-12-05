//! The drawings this tab shares between charts: those of every layout and those of the open one.
//!
//! They are read from the store whenever it changed, and an edit is written at once, whether the
//! layout saves itself or not. A tab with no saved layout keeps what is shared "in the layout"
//! itself, under [`UNSAVED`], until the first save gives the layout an id.

use crate::model::drawings::synced::{Reach, Scope, SyncedDrawing};
use crate::workspace::ChartWorkspace;
use crate::workspace::chart::drawing_sets::SharedChanges;

/// The layout of a tab that has none saved.
pub(in crate::workspace) const UNSAVED: u64 = 0;

#[derive(Default)]
pub(in crate::workspace) struct SharedDrawings {
    /// How far a new drawing is shared; `None` keeps it the chart's own.
    pub(in crate::workspace) new_reach: Option<Reach>,
    /// Every row in the store, and the store's count of changes when they were read.
    stored: Vec<SyncedDrawing>,
    revision: Option<i64>,
    /// What is shared within the layout this tab has not saved.
    pub(in crate::workspace) unsaved: Vec<SyncedDrawing>,
    /// Raised on every change of the two lists.
    generation: u64,
}

impl SharedDrawings {
    pub(in crate::workspace) fn with_unsaved(unsaved: Vec<SyncedDrawing>) -> Self {
        Self {
            unsaved,
            ..Self::default()
        }
    }

    fn changed(&mut self) {
        self.generation += 1;
    }
}

impl ChartWorkspace {
    /// Puts on every chart the shared drawings it shows now. Cheap when nothing changed.
    pub fn follow_shared_drawings(&mut self) {
        if let Some(gone) = self.read_shared_drawings() {
            // Deleted by another tab or Mac. Its rows went with it; this tab keeps copies of
            // those it had read, under ids of their own, as others may keep theirs too.
            let carried = self
                .shared
                .stored
                .iter()
                .filter(|row| row.scope == Scope::Layout(gone))
                .cloned()
                .collect();
            self.become_unnamed(copied(carried));
            self.read_shared_drawings();
        }
        let layout = self.layout.active_view_id();
        let here = Scope::Layout(layout.unwrap_or(UNSAVED));
        let generation = self.shared.generation;
        for chart in self.charts.iter_mut().filter(|chart| chart.is_market()) {
            chart
                .drawings
                .share_as(layout.unwrap_or(UNSAVED), self.shared.new_reach);
            let key = Some((generation, chart.drawing_market(), layout));
            if chart.drawings.fed == key {
                continue;
            }
            let market = chart.drawing_market();
            let unsaved = layout.is_none().then_some(&self.shared.unsaved);
            chart.drawings.set_shared(
                self.shared
                    .stored
                    .iter()
                    .chain(unsaved.into_iter().flatten())
                    .filter(|row| row.market == market)
                    .filter(|row| row.scope == Scope::Global || row.scope == here),
            );
            chart.drawings.fed = key;
        }
    }

    /// Reads the rows again if the store's changed. Reads nothing, and returns the id, when the
    /// open layout is not stored any more: what is held of it is still wanted.
    fn read_shared_drawings(&mut self) -> Option<u64> {
        let store = self.store.lock().ok()?;
        if let Some(id) = self.layout.active_view_id()
            && matches!(store.has_saved_view(id), Ok(false))
        {
            return Some(id);
        }
        let revision = store.synced_revision().ok();
        if revision != self.shared.revision
            && let Ok(rows) = store.synced_drawings()
        {
            self.shared.stored = rows;
            self.shared.revision = revision;
            self.shared.changed();
        }
        None
    }

    /// Writes what an edit changed of the shared drawings, and shows it on the other charts.
    pub(in crate::workspace) fn publish_shared(&mut self, changes: SharedChanges) {
        if changes.is_empty() {
            return;
        }
        let SharedChanges {
            mut put, remove, ..
        } = changes;
        // What belongs to the unsaved layout stays in the tab.
        let (unsaved, stored): (Vec<_>, Vec<_>) = put
            .drain(..)
            .partition(|row| row.scope == Scope::Layout(UNSAVED));
        let kept = &mut self.shared.unsaved;
        kept.retain(|row| !remove.contains(&row.id) && unsaved.iter().all(|new| new.id != row.id));
        kept.extend(unsaved);
        if let Ok(store) = self.store.lock()
            && let Err(error) = store
                .put_synced_drawings(&stored)
                .and_then(|()| store.remove_synced_drawings(&remove))
        {
            self.layout.report(crate::i18n::tr!(
                "Couldn’t save the drawing: {error}",
                error = error
            ));
        }
        self.shared.changed();
        self.follow_shared_drawings();
    }

    /// What is shared within the layout `id`, as it stands: the rows a copy of the layout or a
    /// tab losing it takes along.
    pub(in crate::workspace) fn shared_within(&mut self, id: Option<u64>) -> Vec<SyncedDrawing> {
        let Some(id) = id else {
            return self.shared.unsaved.clone();
        };
        self.store
            .lock()
            .ok()
            .and_then(|store| store.synced_drawings().ok())
            .unwrap_or_default()
            .into_iter()
            .filter(|row| row.scope == Scope::Layout(id))
            .collect()
    }

    /// The tab's drawings went to the layout `id`: `carried` is what was shared within the layout
    /// they come from. A copy of a saved layout takes copies, under ids of their own; the first
    /// save of an unnamed tab takes the drawings themselves.
    pub(in crate::workspace) fn share_in_new_layout(
        &mut self,
        id: u64,
        carried: Vec<SyncedDrawing>,
        copies: bool,
    ) {
        let mut rows = if copies { copied(carried) } else { carried };
        for row in &mut rows {
            row.scope = Scope::Layout(id);
        }
        self.shared.unsaved.clear();
        if let Ok(store) = self.store.lock()
            && let Err(error) = store.put_synced_drawings(&rows)
        {
            self.layout.report(crate::i18n::tr!(
                "Couldn’t save the drawing: {error}",
                error = error
            ));
        }
        self.shared.changed();
        self.follow_shared_drawings();
    }

    /// The tab keeps what was shared within a layout that is going, as its own unsaved ones.
    pub(in crate::workspace) fn keep_as_unsaved(&mut self, rows: Vec<SyncedDrawing>) {
        self.shared.unsaved = rows
            .into_iter()
            .map(|mut row| {
                row.scope = Scope::Layout(UNSAVED);
                row
            })
            .collect();
        self.shared.changed();
    }

    /// Forgets the unnamed tab's shared drawings: the tab shows another layout now.
    pub(in crate::workspace) fn drop_unsaved_shared(&mut self) {
        self.shared.unsaved.clear();
        self.shared.changed();
    }
}

/// The drawings of `rows` again, under ids of their own. A newer version's drawing cannot be given
/// another id, and is left out.
fn copied(rows: Vec<SyncedDrawing>) -> Vec<SyncedDrawing> {
    rows.into_iter()
        .filter(|row| row.drawing.tool().is_some())
        .map(|mut row| {
            row.id = SyncedDrawing::new_id();
            row.drawing = row.drawing.with_id(row.id);
            row
        })
        .collect()
}

#[cfg(test)]
mod tests;
