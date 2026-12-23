//! The drawings this tab shares between charts: those of every layout and those of the open one.
//!
//! They are read from the store whenever it changed, and an edit is written at once, whether the
//! layout saves itself or not. A tab with no saved layout keeps what is shared "in the layout"
//! itself, under [`UNSAVED`], until the first save gives the layout an id.

use crate::model::drawings::synced::{Reach, Scope, SyncedDrawing};
use crate::model::{Drawing, DrawingCommand};
use crate::workspace::ChartWorkspace;
use crate::workspace::chart::drawing_sets::{SharedChanges, is_shared};
use std::collections::{HashMap, HashSet};

/// The layout of a tab that has none saved.
pub(in crate::workspace) const UNSAVED: u64 = 0;

#[derive(Default)]
pub(in crate::workspace) struct SharedDrawings {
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
        // How far a new drawing is shared is one choice for every tab.
        self.sync_drawing_prefs();
        let new_reach = self.tools.prefs.sync;
        let generation = self.shared.generation;
        for chart in self.charts.iter_mut().filter(|chart| chart.is_market()) {
            chart
                .drawings
                .share_as(layout.unwrap_or(UNSAVED), new_reach);
            let panes: Vec<u64> = chart
                .chart
                .pine_instances()
                .iter()
                .map(|instance| instance.id)
                .collect();
            chart.drawings.follow_panes(&chart.drawing_market(), &panes);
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

    /// Shares the drawings `ids` of a chart as far as `reach`, or makes them the chart's own: one
    /// undo step. A group is shared as one, so its other members go with them.
    pub(in crate::workspace) fn share_drawings(
        &mut self,
        chart_id: u64,
        ids: &[u64],
        reach: Option<Reach>,
    ) {
        self.follow_shared_drawings();
        let Some(chart) = self.charts.iter_mut().find(|chart| chart.id == chart_id) else {
            return;
        };
        let group_of = |drawing: &Drawing| drawing.filing()?.groups.first().map(|group| group.id);
        let groups: HashSet<u64> = chart
            .drawings
            .iter()
            .filter(|drawing| ids.contains(&drawing.id()))
            .filter_map(group_of)
            .collect();
        let mut next = chart.drawings.own_next_id();
        let mut commands = Vec::new();
        let mut renamed = HashMap::new();
        for drawing in chart.drawings.iter() {
            let Some(filing) = drawing.filing() else {
                continue;
            };
            let id = drawing.id();
            let asked = ids.contains(&id) || group_of(drawing).is_some_and(|g| groups.contains(&g));
            if !asked || filing.reach == reach {
                continue;
            }
            // The chart's own drawings and the shared ones are numbered apart.
            let new_id = match (is_shared(drawing), reach) {
                (false, Some(_)) => SyncedDrawing::new_id(),
                (true, None) => {
                    next += 1;
                    next - 1
                }
                _ => id,
            };
            renamed.insert(id, new_id);
            commands.push(DrawingCommand::Share { id, new_id, reach });
        }
        chart.drawings.reserve_ids(next);
        let selected: Vec<u64> = self
            .tools
            .selected_on(chart_id)
            .iter()
            .map(|id| renamed.get(id).copied().unwrap_or(*id))
            .collect();
        self.apply_drawing_commands(chart_id, commands);
        if !selected.is_empty() {
            self.tools.select(chart_id, selected);
        }
    }

    /// Writes what an edit changed of the shared drawings, and shows it on the other charts.
    pub(in crate::workspace) fn publish_shared(&mut self, changes: SharedChanges) {
        if changes.is_empty() {
            return;
        }
        let SharedChanges { put, remove, .. } = changes;
        // What belongs to the unsaved layout stays in the tab.
        let (unsaved, stored): (Vec<_>, Vec<_>) = put
            .into_iter()
            .partition(|row| row.scope == Scope::Layout(UNSAVED));
        // A drawing that changed how far it is shared can move between the tab and the store.
        let kept = &mut self.shared.unsaved;
        kept.retain(|row| {
            !remove.contains(&row.id) && unsaved.iter().chain(&stored).all(|new| new.id != row.id)
        });
        let gone: Vec<u64> = remove
            .into_iter()
            .chain(unsaved.iter().map(|row| row.id))
            .collect();
        kept.extend(unsaved);
        if let Ok(store) = self.store.lock()
            && let Err(error) = store
                .put_synced_drawings(&stored)
                .and_then(|()| store.remove_synced_drawings(&gone))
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
