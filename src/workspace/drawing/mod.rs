//! Drawings on a chart: what is saved, the properties dialog, templates and defaults, locking, and merging another Mac's edits.

pub(in crate::workspace) mod content;
pub(in crate::workspace) mod favorites;
pub(in crate::workspace) mod links;
pub(in crate::workspace) mod tool_rail;
pub(in crate::workspace) mod tools;

use super::ChartWorkspace;
use crate::i18n::{tr, tr_n};
use crate::model::drawings::market::MarketDrawings;
use crate::model::{Drawing, DrawingCommand};
use crate::store::drawing_template::DrawingTemplateStore;
use crate::ui::drawing::properties::{self, DrawingProperties};
use eframe::egui;
use std::collections::{BTreeSet, HashMap};
use std::time::Instant;
use tools::LockedRemoval;

/// Rulers are transient measurements: never persisted, never in undo history.
pub(super) fn is_ruler(drawing: &Drawing) -> bool {
    drawing.is_ruler()
}

/// Three-way merge of one chart's drawings by id. `base` is what this tab last saved or opened,
/// `local` what it shows now and `remote` what the layout holds after another Mac's edit. A change
/// on one side wins over no change on the other; when both changed the same drawing, this tab's
/// version wins and is saved over the other (last writer). Local order is kept, new drawings
/// from the other Mac follow in their order.
///
/// A drawing this version cannot read (a tool from a newer build) is matched by the id it was
/// stored with, since `Drawing::id` is 0 for all of them; one with no readable id is matched by
/// its content.
pub(super) fn merge_remote_drawings(
    base: &[Drawing],
    local: &[Drawing],
    remote: &[Drawing],
) -> Vec<Drawing> {
    let same = |a: &Drawing, b: &Drawing| match (a.stored_id(), b.stored_id()) {
        (0, 0) => a == b,
        (left, right) => left == right,
    };
    let find = |list: &[Drawing], like: &Drawing| list.iter().find(|d| same(d, like)).cloned();
    let mut merged = Vec::new();
    for drawing in local {
        let (old, theirs) = (find(base, drawing), find(remote, drawing));
        let local_unchanged = old.as_ref() == Some(drawing);
        match theirs {
            Some(theirs) if local_unchanged => merged.push(theirs),
            // Removed on the other Mac and untouched here.
            None if local_unchanged => {}
            _ => merged.push(drawing.clone()),
        }
    }
    for drawing in remote {
        if find(local, drawing).is_none() && find(base, drawing).is_none() {
            merged.push(drawing.clone());
        }
    }
    // What the other computer added to a group stands apart from it until now.
    crate::model::drawings::groups::normalize(&mut merged);
    merged
}

/// [`merge_remote_drawings`] for every market a chart holds drawings of.
pub(super) fn merge_remote_markets(
    base: &MarketDrawings,
    local: &MarketDrawings,
    remote: &MarketDrawings,
) -> MarketDrawings {
    let markets: BTreeSet<&str> = [base, local, remote]
        .into_iter()
        .flat_map(|drawings| drawings.sets().map(|(market, _)| market))
        .collect();
    let mut merged = MarketDrawings::default();
    for market in markets {
        merged.put(
            market,
            merge_remote_drawings(base.get(market), local.get(market), remote.get(market)),
        );
    }
    separate_ids(merged, base, remote)
}

/// Ids are unique per chart, not per market: a layout's sync records are keyed by chart and id, so
/// two drawings with one id would be one record and a drawing would be lost. Markets merge on
/// their own, so a drawing made here that takes an id a drawing of another market holds is given
/// a fresh one; the drawing that was saved or arrived keeps its id (as the sync engine does for a
/// saved local drawing). A drawing this version cannot read is never renumbered: it came from a row.
fn separate_ids(
    merged: MarketDrawings,
    base: &MarketDrawings,
    remote: &MarketDrawings,
) -> MarketDrawings {
    let mut uses: HashMap<u64, usize> = HashMap::new();
    for id in merged.all().map(Drawing::stored_id).filter(|id| *id != 0) {
        *uses.entry(id).or_default() += 1;
    }
    if uses.values().all(|count| *count == 1) {
        return merged;
    }
    let mut fresh = [&merged, base, remote]
        .into_iter()
        .filter_map(MarketDrawings::highest_id)
        .max()
        .unwrap_or(0);
    let mut separated = MarketDrawings::default();
    for (market, drawings) in merged.sets() {
        let known = |id: u64| {
            [base, remote]
                .into_iter()
                .any(|saved| saved.get(market).iter().any(|d| d.stored_id() == id))
        };
        let set = drawings
            .iter()
            .map(|drawing| {
                let id = drawing.stored_id();
                let shared = uses.get(&id).is_some_and(|count| *count > 1);
                if !shared || known(id) || matches!(drawing, Drawing::Unreadable(_)) {
                    return drawing.clone();
                }
                fresh += 1;
                drawing.clone().with_id(fresh)
            })
            .collect();
        separated.put(market, set);
    }
    separated
}

/// Drawings the strip's lock and hide controls act on: everything but the transient ruler and
/// rows this version cannot read.
pub(super) fn is_lockable(drawing: &Drawing) -> bool {
    !is_ruler(drawing) && drawing.tool().is_some()
}

impl ChartWorkspace {
    /// Applies drawing commands an MCP tool planned from [`Self::chart_data`] through the same
    /// path as the pointer, so they are one undo step and are saved like any other edit.
    /// `next_free_id` is the first id the commands left unused; the chart's counter moves past it
    /// (0 when the commands mint none).
    pub fn apply_planned_drawings(
        &mut self,
        chart_id: u64,
        commands: Vec<DrawingCommand>,
        next_free_id: u64,
    ) {
        if let Some(chart) = self
            .charts
            .iter_mut()
            .find(|chart| chart.id == chart_id && chart.is_market())
        {
            chart.next_drawing_id = chart.next_drawing_id.max(next_free_id);
        }
        self.apply_drawing_commands(chart_id, commands);
    }

    /// The saved drawing templates and defaults. The first call opens them and takes the strip's
    /// remembered options (magnet, keep drawing, the grouped tile's tool) from them.
    pub(super) fn drawing_templates(&mut self) -> &mut DrawingTemplateStore {
        if self.tools.templates.is_none() {
            let templates = DrawingTemplateStore::new(self.store.clone());
            let prefs = templates.prefs();
            self.tools.prefs = prefs;
            self.tools.saved_prefs = prefs;
            self.tools.cursor = prefs.cursor;
            self.tools.templates = Some(templates);
        }
        let templates = self.tools.templates.as_mut().expect("opened just above");
        templates.refresh(Instant::now());
        templates
    }

    /// Makes the look the user just gave drawings the look new drawings of the same tool start
    /// with, as TradingView does: pick 4 px on a trend line and the next trend line is 4 px, with
    /// the colour, dash and the rest of what was set. It is per tool (a ray keeps its own look),
    /// reaches only drawings made afterwards and survives a restart. Measured on TradingView
    /// for the toolbar's thickness menu and the Settings dialog alike.
    ///
    /// A save failure is dropped: the drawing is restyled all the same, and the explicit
    /// "Make default" in the dialog reports such an error.
    pub(super) fn remember_restyle<'a>(&mut self, drawings: impl IntoIterator<Item = &'a Drawing>) {
        for drawing in drawings {
            let (Some(tool), Some(style)) = (drawing.tool(), drawing.style()) else {
                continue;
            };
            let _ = self.drawing_templates().remember(tool, style);
        }
    }

    /// Saves the strip's options when they changed.
    pub(super) fn save_drawing_prefs(&mut self) {
        let prefs = self.tools.prefs;
        if prefs != self.tools.saved_prefs {
            self.tools.saved_prefs = prefs;
            self.drawing_templates().set_prefs(&prefs);
        }
    }

    /// Opens the properties dialog of one drawing (replacing any other that was open).
    pub(super) fn open_drawing_properties(&mut self, chart_id: u64, drawing_id: u64) {
        // One dialog at a time: a request while one is open (a Return meant for it, say) must
        // not replace the edits in it.
        if self.tools.properties.is_some() {
            return;
        }
        self.tools.properties = self
            .charts
            .iter()
            .find(|chart| chart.id == chart_id)
            .and_then(|chart| chart.drawings.iter().find(|d| d.id() == drawing_id))
            .filter(|drawing| !drawing.locked())
            .and_then(|drawing| DrawingProperties::new(chart_id, drawing));
    }

    /// Removes a group or a selection of drawings as one undo step. When some of them are
    /// locked it asks first whether they go too, as TradingView does, unless the user has said
    /// not to be asked again.
    pub(super) fn remove_drawings(&mut self, chart_id: u64, drawings: Vec<u64>) {
        if self.locked_among(chart_id, &drawings).is_empty() {
            self.discard_drawings(chart_id, &drawings, false);
            return;
        }
        match self.drawing_templates().prefs().remove_locked {
            Some(locked_too) => self.discard_drawings(chart_id, &drawings, locked_too),
            None => {
                self.tools.locked_removal = Some(LockedRemoval {
                    chart_id,
                    drawings,
                    remember: false,
                });
            }
        }
    }

    fn locked_among(&self, chart_id: u64, drawings: &[u64]) -> Vec<u64> {
        self.charts
            .iter()
            .filter(|chart| chart.id == chart_id)
            .flat_map(|chart| &chart.drawings)
            .filter(|drawing| drawing.locked() && drawings.contains(&drawing.id()))
            .map(Drawing::id)
            .collect()
    }

    fn discard_drawings(&mut self, chart_id: u64, drawings: &[u64], locked_too: bool) {
        let kept = if locked_too {
            Vec::new()
        } else {
            self.locked_among(chart_id, drawings)
        };
        let gone: Vec<u64> = drawings
            .iter()
            .copied()
            .filter(|id| !kept.contains(id))
            .collect();
        let commands = gone.iter().copied().map(DrawingCommand::Remove).collect();
        self.apply_drawing_commands(chart_id, commands);
        for id in gone {
            self.tools.deselect(id);
        }
    }

    /// The answer about locked drawings: take them too or keep them, and whether to remember
    /// that for next time.
    pub(super) fn answer_locked_removal(&mut self, locked_too: bool) {
        let Some(removal) = self.tools.locked_removal.take() else {
            return;
        };
        if removal.remember {
            self.drawing_templates().set_remove_locked(locked_too);
        }
        self.discard_drawings(removal.chart_id, &removal.drawings, locked_too);
    }

    /// The question about the locked drawings of a removal.
    pub(super) fn confirm_locked_removal(&mut self, ctx: &egui::Context) {
        use crate::ui::kit::dialog::{self, Dialog, Outcome};
        let Some(removal) = &mut self.tools.locked_removal else {
            return;
        };
        let mut spec = Dialog::new(
            crate::ui::icons::Icon::Trash,
            crate::ui::kit::RED,
            tr!("Confirm to remove locked drawings"),
            tr!(
                "You have locked drawings on this symbol. Do you want to remove the locked drawings too?"
            ),
            tr!("Yes, remove them"),
        );
        // Closing the dialog removes nothing; keeping the locked ones is a choice of its own,
        // and Return picks neither until Tab has moved to one.
        spec.dismiss = "";
        spec.leading = Some(tr!("No, keep them"));
        spec.destructive = true;
        spec.cautious = true;
        let remember = &mut removal.remember;
        let outcome = dialog::show(ctx, egui::Id::new("remove-locked-drawings"), &spec, |ui| {
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                crate::ui::kit::switch(ui, remember, tr!("Don't show again"));
                ui.label(crate::ui::kit::text(
                    tr!("Don't show again"),
                    crate::ui::kit::size::BODY,
                    crate::ui::kit::REGULAR,
                    crate::ui::theme::text_secondary(),
                ));
            });
        });
        match outcome {
            Some(Outcome::Accepted) => self.answer_locked_removal(true),
            Some(Outcome::Leading) => self.answer_locked_removal(false),
            Some(Outcome::Dismissed) => self.tools.locked_removal = None,
            None => {}
        }
    }

    /// The alert behind "Remove all drawings".
    pub(super) fn confirm_drawings_removal(&mut self, ctx: &egui::Context) {
        let Some(chart_id) = self.tools.confirm_remove else {
            return;
        };
        let count = self
            .charts
            .iter()
            .find(|chart| chart.id == chart_id)
            .map_or(0, |chart| {
                chart.drawings.iter().filter(|d| is_lockable(d)).count()
            });
        if count == 0 {
            self.tools.confirm_remove = None;
            return;
        }
        let message = tr_n!(
            count,
            "{count} drawing will be removed from this chart. You can undo it.",
            "{count} drawings will be removed from this chart. You can undo it."
        );
        let result = crate::ui::kit::confirm(
            ctx,
            egui::Id::new("remove-drawings"),
            &crate::ui::kit::Confirm {
                icon: crate::ui::icons::Icon::Trash,
                title: tr!("Remove all drawings?"),
                message: &message,
                destructive: tr!("Remove All"),
            },
        );
        match result {
            Some(crate::ui::kit::ConfirmOutcome::Confirmed) => {
                self.tools.confirm_remove = None;
                let commands: Vec<DrawingCommand> = self
                    .charts
                    .iter()
                    .find(|chart| chart.id == chart_id)
                    .map(|chart| {
                        chart
                            .drawings
                            .iter()
                            .filter(|d| is_lockable(d))
                            .map(|d| DrawingCommand::Remove(d.id()))
                            .collect()
                    })
                    .unwrap_or_default();
                self.apply_drawing_commands(chart_id, commands);
                self.tools.selected = None;
            }
            Some(crate::ui::kit::ConfirmOutcome::Cancelled) => self.tools.confirm_remove = None,
            None => {}
        }
    }

    /// Draws the drawing's properties dialog, if one is up, and applies what it returns. The
    /// dialog goes away with its drawing or its chart.
    pub(super) fn show_drawing_properties(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.tools.properties.take() else {
            return;
        };
        let (chart_id, drawing_id) = (dialog.chart_id, dialog.draft().id());
        let exists = self
            .charts
            .iter()
            .find(|chart| chart.id == chart_id)
            .is_some_and(|chart| chart.drawings.iter().any(|d| d.id() == drawing_id));
        if !exists {
            return;
        }
        let templates = self.drawing_templates();
        let outcome = dialog.show(ctx, templates);
        if dialog.take_replace_request() {
            self.replace_picture_request(ctx, chart_id, drawing_id);
        }
        match outcome {
            properties::Outcome::Open => self.tools.properties = Some(dialog),
            properties::Outcome::Cancel => {}
            properties::Outcome::Apply(drawing) => {
                // Moving an anchor or editing the text leaves the tool's default alone.
                if dialog.has_new_look() {
                    self.remember_restyle([&*drawing]);
                }
                self.apply_drawing_commands(
                    chart_id,
                    vec![DrawingCommand::Replace {
                        id: drawing_id,
                        drawing: *drawing,
                    }],
                );
            }
        }
    }

    /// Whether any chart has a drawing to lock, and whether every one of them is locked.
    pub(super) fn drawing_lock_state(&self) -> (bool, bool) {
        let mut any = false;
        let mut all_locked = true;
        for chart in self.charts.iter().filter(|chart| chart.is_market()) {
            for drawing in chart.drawings.iter().filter(|d| is_lockable(d)) {
                any = true;
                all_locked &= drawing.locked();
            }
        }
        (any, any && all_locked)
    }

    /// Locks or unlocks every drawing on every chart of this tab. One undo step per chart,
    /// since history is kept per chart.
    pub(super) fn set_all_locked(&mut self, locked: bool) {
        let ids: Vec<u64> = self
            .charts
            .iter()
            .filter(|chart| chart.is_market())
            .map(|chart| chart.id)
            .collect();
        for id in ids {
            let Some(chart) = self.charts.iter().find(|chart| chart.id == id) else {
                continue;
            };
            let commands: Vec<DrawingCommand> = chart
                .drawings
                .iter()
                .filter(|d| is_lockable(d) && d.locked() != locked)
                .map(|drawing| {
                    let mut changed = drawing.clone();
                    changed.set_locked(locked);
                    DrawingCommand::Replace {
                        id: drawing.id(),
                        drawing: changed,
                    }
                })
                .collect();
            self.apply_drawing_commands(id, commands);
        }
    }

    /// Toggles drawing synchronization across the charts of the same market within this tab.
    /// Turning it on merges all non-ruler drawings per market (focused chart first), deduplicates
    /// identical shapes, resolves id collisions, and updates each chart in that market.
    pub(in crate::workspace) fn toggle_sync_drawings(&mut self) {
        self.sync_drawings = !self.sync_drawings;
        if !self.sync_drawings {
            return;
        }
        let mut by_market: HashMap<String, Vec<usize>> = HashMap::new();
        for (idx, chart) in self.charts.iter().enumerate() {
            if chart.is_market() {
                by_market
                    .entry(chart.drawing_market())
                    .or_default()
                    .push(idx);
            }
        }
        let mut changed_charts = Vec::new();
        for mut indices in by_market.into_values() {
            if let Some(focused) = self.focused
                && let Some(pos) = indices
                    .iter()
                    .position(|&idx| self.charts[idx].id == focused)
            {
                let focused_idx = indices.remove(pos);
                indices.insert(0, focused_idx);
            }
            let mut max_id = indices
                .iter()
                .map(|&idx| &self.charts[idx])
                .flat_map(|c| {
                    c.drawings
                        .iter()
                        .filter(|d| !is_ruler(d))
                        .map(Drawing::stored_id)
                        .chain(std::iter::once(c.next_drawing_id.saturating_sub(1)))
                })
                .max()
                .unwrap_or(0);
            let mut used_ids: std::collections::HashSet<u64> = indices
                .iter()
                .flat_map(|&idx| self.charts[idx].drawings.iter())
                .filter(|d| !is_ruler(d) && matches!(d, Drawing::Unreadable(_)))
                .map(Drawing::stored_id)
                .filter(|&id| id != 0)
                .collect();
            let mut merged: Vec<Drawing> = Vec::new();
            let mut signatures: Vec<Drawing> = Vec::new();

            for &idx in &indices {
                for drawing in self.charts[idx].drawings.iter().filter(|d| !is_ruler(d)) {
                    let sig = drawing.clone().with_id(0);
                    if signatures.contains(&sig) {
                        continue;
                    }
                    signatures.push(sig);
                    let resolved = if matches!(drawing, Drawing::Unreadable(_)) {
                        drawing.clone()
                    } else {
                        let id = drawing.stored_id();
                        if id == 0 || !used_ids.insert(id) {
                            max_id += 1;
                            used_ids.insert(max_id);
                            drawing.clone().with_id(max_id)
                        } else {
                            max_id = max_id.max(id);
                            drawing.clone()
                        }
                    };
                    merged.push(resolved);
                }
            }

            let next_id = max_id + 1;
            for &idx in &indices {
                let chart = &mut self.charts[idx];
                let current_non_rulers: Vec<&Drawing> =
                    chart.drawings.iter().filter(|d| !is_ruler(d)).collect();
                if current_non_rulers.len() != merged.len()
                    || current_non_rulers.iter().zip(&merged).any(|(a, b)| *a != b)
                {
                    changed_charts.push(chart.id);
                }
                replace_non_rulers(chart, merged.clone(), next_id);
            }
        }
        if !changed_charts.is_empty() {
            self.layout.drawings_edited();
            for chart_id in changed_charts {
                self.history.forget_drawings(chart_id);
                self.tools.forget_chart(chart_id);
            }
        }
    }

    /// Mirrors non-ruler drawings and `next_drawing_id` from `source_chart_id` to all other
    /// market charts in this tab showing the same `drawing_market()`.
    pub(in crate::workspace) fn mirror_drawings_from(&mut self, source_chart_id: u64) {
        if !self.sync_drawings {
            return;
        }
        let Some(source) = self
            .charts
            .iter()
            .find(|c| c.id == source_chart_id && c.is_market())
        else {
            return;
        };
        let market = source.drawing_market();
        let next_drawing_id = source.next_drawing_id;
        let mirrored = non_rulers(source);
        let mut overwritten = Vec::new();
        for chart in &mut self.charts {
            if chart.id != source_chart_id && chart.is_market() && chart.drawing_market() == market
            {
                replace_non_rulers(chart, mirrored.clone(), next_drawing_id);
                overwritten.push(chart.id);
            }
        }
        for chart_id in overwritten {
            self.tools.forget_chart(chart_id);
        }
    }

    /// Pulls non-ruler drawings and `next_drawing_id` into `target_chart_id` from another market
    /// chart in this tab showing the same `drawing_market()`, if sync is enabled.
    pub(in crate::workspace) fn sync_drawings_to_chart(&mut self, target_chart_id: u64) {
        if !self.sync_drawings {
            return;
        }
        let Some(target) = self
            .charts
            .iter()
            .find(|c| c.id == target_chart_id && c.is_market())
        else {
            return;
        };
        let market = target.drawing_market();
        let Some(source) = self
            .charts
            .iter()
            .find(|c| c.id != target_chart_id && c.is_market() && c.drawing_market() == market)
        else {
            return;
        };
        let next_drawing_id = source.next_drawing_id;
        let pulled = non_rulers(source);
        if let Some(target) = self.charts.iter_mut().find(|c| c.id == target_chart_id) {
            replace_non_rulers(target, pulled, next_drawing_id);
        }
    }
}

fn non_rulers(chart: &super::chart::Chart) -> Vec<Drawing> {
    chart
        .drawings
        .iter()
        .filter(|d| !is_ruler(d))
        .cloned()
        .collect()
}

fn replace_non_rulers(
    chart: &mut super::chart::Chart,
    non_rulers: Vec<Drawing>,
    next_drawing_id: u64,
) {
    let rulers: Vec<Drawing> = chart
        .drawings
        .iter()
        .filter(|d| is_ruler(d))
        .cloned()
        .collect();
    chart.drawings = non_rulers;
    chart.drawings.extend(rulers);
    chart.next_drawing_id = chart.next_drawing_id.max(next_drawing_id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::PersistedWorkspace;
    use crate::workspace::test_support::{
        candle, chart_with_drawings, drawing_ids, empty_workspace, rectangle, unreadable,
    };
    use degenview_market_core::DataSource;

    #[test]
    fn drawings_planned_for_mcp_are_one_undo_step_and_keep_their_style_on_save() {
        use crate::mcp::chart::drawings::{
            AnchorSpec, McpDrawingTool, NewDrawing, PriceField, PriceSpec,
        };
        use crate::model::chart::kind::LineDash;
        let mut workspace = empty_workspace(9);
        assert!(workspace.chart_data(404).is_none());
        let chart_id = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        let minute = 60_000;
        workspace
            .charts
            .iter_mut()
            .find(|chart| chart.id == chart_id)
            .unwrap()
            .candles = (0..20)
            .map(|index| candle(1_000_000 + index * minute, 100.0 + index as f64))
            .collect();
        let data = workspace.chart_data(chart_id).expect("market chart");
        assert_eq!(data.candles.len(), 20);
        // The counter lags the stored drawing (the fixture bypassed it); minting still avoids it.
        let first_id = crate::mcp::chart::data::next_free_id(data.drawings, data.next_drawing_id);
        assert_eq!(first_id, 2);
        let anchor = |index: i64, price: PriceSpec| AnchorSpec {
            time_ms: 1_000_000 + index * minute + 5,
            price,
        };
        let mut line = NewDrawing {
            tool: McpDrawingTool::TrendLine,
            a: anchor(2, PriceSpec::Field(PriceField::Low)),
            b: Some(anchor(15, PriceSpec::Field(PriceField::High))),
            patch: Default::default(),
        };
        line.patch.dash = Some(LineDash::Dotted);
        line.patch.extend_right = Some(true);
        line.patch.color = Some([255, 193, 7, 255]);
        let zone = NewDrawing {
            tool: McpDrawingTool::Rectangle,
            a: anchor(4, PriceSpec::Value(103.0)),
            b: Some(anchor(9, PriceSpec::Value(108.0))),
            patch: Default::default(),
        };
        let planned =
            crate::mcp::chart::data::plan_add(data.drawings, data.candles, first_id, &[line, zone])
                .unwrap();
        let commands: Vec<DrawingCommand> =
            planned.iter().cloned().map(DrawingCommand::Add).collect();
        workspace.apply_planned_drawings(chart_id, commands, first_id + 2);

        assert_eq!(drawing_ids(&workspace, chart_id), [1, 2, 3]);
        assert_eq!(workspace.chart_data(chart_id).unwrap().next_drawing_id, 4);
        // Times snapped to the bars' opens, prices read from the bars.
        let anchors = planned[0].anchors();
        assert_eq!(anchors[0].time_ms, 1_000_000 + 2 * minute);
        assert_eq!(anchors[1].price, 115.0);

        // It is saved with the session, style and all, and reads back the same.
        let saved = workspace.persisted();
        let json = serde_json::to_string(&saved).unwrap();
        let reread: PersistedWorkspace = serde_json::from_str(&json).unwrap();
        let market = workspace.charts[0].drawing_market();
        let restored = reread.charts[0].drawings.get(&market).to_vec();
        assert_eq!(restored.len(), 3);
        assert_eq!(restored[1], planned[0]);
        assert_eq!(restored[1].style().unwrap().stroke.dash, LineDash::Dotted);
        assert!(restored[1].style().unwrap().extend_right);

        // One undo takes both away, one redo brings both back.
        workspace.undo(&eframe::egui::Context::default());
        assert_eq!(drawing_ids(&workspace, chart_id), [1]);
        workspace.redo(&eframe::egui::Context::default());
        assert_eq!(drawing_ids(&workspace, chart_id), [1, 2, 3]);

        // A chart that is not there changes nothing.
        workspace.apply_planned_drawings(404, vec![DrawingCommand::Remove(1)], 50);
        assert_eq!(drawing_ids(&workspace, chart_id), [1, 2, 3]);
    }

    #[test]
    fn merging_remote_drawings_keeps_each_sides_changes_and_local_wins_a_tie() {
        let d = |id: u64, at: i64| rectangle(id, at);
        let base = [d(1, 100), d(2, 200), d(3, 300)];
        // Local moved 1 and added 4. Remote deleted 2, moved 3 and added 5.
        let local = [d(1, 111), d(2, 200), d(3, 300), d(4, 400)];
        let remote = [d(1, 100), d(3, 333), d(5, 500)];
        let merged = merge_remote_drawings(&base, &local, &remote);
        assert_eq!(
            merged,
            [d(1, 111), d(3, 333), d(4, 400), d(5, 500)],
            "local move kept, remote delete and move taken, both additions kept"
        );
        // Both changed the same drawing: this tab's version wins.
        let merged = merge_remote_drawings(&[d(1, 100)], &[d(1, 111)], &[d(1, 122)]);
        assert_eq!(merged, [d(1, 111)]);
        // A drawing deleted here stays deleted even if the other Mac moved it.
        let merged = merge_remote_drawings(&[d(1, 100)], &[], &[d(1, 122)]);
        assert!(merged.is_empty());
    }

    #[test]
    fn unreadable_drawings_merge_by_their_stored_id_not_as_one_drawing() {
        let d = |id: u64, at: i64| rectangle(id, at);
        // The other Mac drew a tool this build cannot read, next to one already held.
        let merged = merge_remote_drawings(
            &[d(1, 100), unreadable(50)],
            &[d(1, 100), unreadable(50)],
            &[d(1, 100), unreadable(50), unreadable(51)],
        );
        assert_eq!(merged, [d(1, 100), unreadable(50), unreadable(51)]);
        // The other Mac deleted one of two: the other must not be duplicated or lost.
        let merged = merge_remote_drawings(
            &[unreadable(50), unreadable(51)],
            &[unreadable(50), unreadable(51)],
            &[unreadable(51)],
        );
        assert_eq!(merged, [unreadable(51)]);
        // Edited here, untouched there: this tab's version stays.
        let merged = merge_remote_drawings(
            &[d(1, 100), unreadable(50)],
            &[d(1, 111), unreadable(50)],
            &[d(1, 100), unreadable(50)],
        );
        assert_eq!(merged, [d(1, 111), unreadable(50)]);
    }

    fn filed(sets: &[(&str, Vec<Drawing>)]) -> MarketDrawings {
        let mut drawings = MarketDrawings::default();
        for (market, set) in sets {
            drawings.put(market, set.clone());
        }
        drawings
    }

    fn distinct_ids(drawings: &MarketDrawings) -> bool {
        let mut ids: Vec<u64> = drawings.all().map(Drawing::stored_id).collect();
        let all = ids.len();
        ids.sort_unstable();
        ids.dedup();
        ids.len() == all
    }

    #[test]
    fn a_drawing_made_here_that_takes_an_id_of_another_market_is_renumbered() {
        let merged = merge_remote_markets(
            &MarketDrawings::default(),
            &filed(&[("BTC", vec![rectangle(1, 100)])]),
            &filed(&[("ETH", vec![rectangle(1, 900)])]),
        );
        assert_eq!(
            merged.get("ETH"),
            [rectangle(1, 900)],
            "the one that arrived keeps its id"
        );
        let [mine] = merged.get("BTC") else {
            panic!("one drawing")
        };
        assert_ne!(mine.id(), 1);
        assert_eq!(
            mine.clone().with_id(1),
            rectangle(1, 100),
            "nothing else changed"
        );
        assert!(distinct_ids(&merged));
    }

    #[test]
    fn it_is_renumbered_even_when_the_saved_layout_held_the_id_for_another_market() {
        let saved = filed(&[("ETH", vec![rectangle(1, 900)])]);
        let merged = merge_remote_markets(
            &saved,
            &filed(&[
                ("ETH", vec![rectangle(1, 900)]),
                ("BTC", vec![rectangle(1, 100)]),
            ]),
            &saved,
        );
        assert_eq!(merged.get("ETH"), [rectangle(1, 900)]);
        assert!(distinct_ids(&merged));
        assert_eq!(merged.get("BTC").len(), 1);
    }

    #[test]
    fn several_collisions_each_get_their_own_id_and_none_collide_when_there_is_none() {
        let merged = merge_remote_markets(
            &MarketDrawings::default(),
            &filed(&[("BTC", vec![rectangle(1, 100), rectangle(2, 200)])]),
            &filed(&[("ETH", vec![rectangle(1, 900), rectangle(2, 950)])]),
        );
        assert_eq!(merged.count(), 4);
        assert!(distinct_ids(&merged));
        assert_eq!(merged.get("ETH"), [rectangle(1, 900), rectangle(2, 950)]);

        let local = filed(&[("BTC", vec![rectangle(1, 100)])]);
        let remote = filed(&[("ETH", vec![rectangle(2, 900)])]);
        let merged = merge_remote_markets(&MarketDrawings::default(), &local, &remote);
        assert_eq!(merged.get("BTC"), [rectangle(1, 100)]);
        assert_eq!(merged.get("ETH"), [rectangle(2, 900)]);
    }

    #[test]
    fn charts_keep_their_own_drawings() {
        let mut workspace = empty_workspace(11);
        let first = chart_with_drawings(&mut workspace, "BTCUSDT", &[1, 2]);
        let second = chart_with_drawings(&mut workspace, "ETHUSDT", &[7]);
        workspace.apply_drawing_commands(first, vec![DrawingCommand::Remove(1)]);
        assert_eq!(drawing_ids(&workspace, first), vec![2]);
        assert_eq!(drawing_ids(&workspace, second), vec![7]);
        // Undo goes to the chart the edit was made on.
        workspace.apply_drawing_commands(second, vec![DrawingCommand::Add(rectangle(8, 0))]);
        workspace.undo(&eframe::egui::Context::default());
        assert_eq!(drawing_ids(&workspace, second), vec![7]);
        assert_eq!(drawing_ids(&workspace, first), vec![2]);
        workspace.undo(&eframe::egui::Context::default());
        assert_eq!(drawing_ids(&workspace, first), vec![1, 2]);
    }

    #[test]
    fn lock_all_and_unlock_all_act_on_every_chart_and_report_their_state() {
        let mut workspace = empty_workspace(12);
        let first = chart_with_drawings(&mut workspace, "BTCUSDT", &[1, 2]);
        let second = chart_with_drawings(&mut workspace, "ETHUSDT", &[3]);
        assert_eq!(workspace.drawing_lock_state(), (true, false));
        workspace.set_all_locked(true);
        assert_eq!(workspace.drawing_lock_state(), (true, true));
        assert!(
            workspace
                .charts
                .iter()
                .all(|c| c.drawings.iter().all(Drawing::locked))
        );
        // One undo step per chart, since history is per chart.
        assert_eq!(workspace.history.steps(), 2);
        workspace.undo(&eframe::egui::Context::default());
        workspace.undo(&eframe::egui::Context::default());
        assert_eq!(workspace.drawing_lock_state(), (true, false));
        workspace.set_all_locked(true);
        workspace.set_all_locked(false);
        assert_eq!(workspace.drawing_lock_state(), (true, false));
        let _ = (first, second);
        // Locking nothing is not an edit.
        let mut empty = empty_workspace(13);
        chart_with_drawings(&mut empty, "BTCUSDT", &[]);
        empty.set_all_locked(true);
        assert!(!empty.history.can_undo());
        assert_eq!(empty.drawing_lock_state(), (false, false));
    }

    #[test]
    fn one_properties_dialog_at_a_time_and_none_for_a_locked_drawing() {
        let mut workspace = empty_workspace(15);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1, 2]);
        let mut locked = rectangle(2, 200);
        locked.set_locked(true);
        workspace.apply_drawing_commands(
            chart,
            vec![DrawingCommand::Replace {
                id: 2,
                drawing: locked,
            }],
        );
        workspace.open_drawing_properties(chart, 2);
        assert!(
            workspace.tools.properties.is_none(),
            "a locked drawing is not edited"
        );
        workspace.open_drawing_properties(chart, 1);
        let opened = workspace
            .tools
            .properties
            .as_ref()
            .map(|dialog| dialog.draft().id());
        assert_eq!(opened, Some(1));
        // A second request (a Return meant for the dialog) leaves the open one, and its edits.
        workspace
            .tools
            .properties
            .as_mut()
            .expect("dialog")
            .set_draft_text_for_test("edited");
        workspace.open_drawing_properties(chart, 1);
        assert_eq!(
            workspace
                .tools
                .properties
                .as_ref()
                .map(|dialog| dialog.draft().text().to_owned()),
            Some("edited".to_owned())
        );
    }

    fn ruler(id: u64) -> Drawing {
        Drawing::Ruler {
            id,
            a: crate::model::Anchor {
                time_ms: 0,
                price: 1.0,
            },
            b: crate::model::Anchor {
                time_ms: 10,
                price: 2.0,
            },
        }
    }

    /// Adds a market chart to `workspace` without the reuse `add_chart_for` does.
    fn add_chart(workspace: &mut ChartWorkspace, id: u64, symbol: &str, ctx: &egui::Context) {
        let chart = workspace.new_chart(id, symbol, DataSource::Binance, ctx);
        workspace.charts.push(chart);
    }

    #[test]
    fn sync_drawings_mirrors_add_edit_remove_within_same_market_only() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(20);
        add_chart(&mut workspace, 1, "BTCUSDT", &ctx);
        add_chart(&mut workspace, 2, "BTCUSDT", &ctx);
        add_chart(&mut workspace, 3, "ETHUSDT", &ctx);
        let (c1, c2, c3) = (1, 2, 3);

        workspace.toggle_sync_drawings();
        assert!(workspace.sync_drawings);

        // Keep a ruler on c2 to verify it is preserved across mirrors.
        workspace
            .charts
            .iter_mut()
            .find(|c| c.id == c2)
            .unwrap()
            .drawings
            .push(ruler(99));

        // Add on c1 -> mirrored to c2, not c3.
        workspace.apply_drawing_commands(c1, vec![DrawingCommand::Add(rectangle(1, 100))]);
        assert_eq!(drawing_ids(&workspace, c1), [1]);
        assert_eq!(drawing_ids(&workspace, c2), [1, 99]);
        assert!(drawing_ids(&workspace, c3).is_empty());

        // Edit on c2 -> mirrored to c1.
        workspace.apply_drawing_commands(
            c2,
            vec![DrawingCommand::Replace {
                id: 1,
                drawing: rectangle(1, 250),
            }],
        );
        assert_eq!(
            workspace
                .charts
                .iter()
                .find(|c| c.id == c1)
                .unwrap()
                .drawings[0],
            rectangle(1, 250)
        );

        // Remove on c1 -> mirrored to c2 (c2 keeps its ruler).
        workspace.apply_drawing_commands(c1, vec![DrawingCommand::Remove(1)]);
        assert!(drawing_ids(&workspace, c1).is_empty());
        assert_eq!(drawing_ids(&workspace, c2), [99]);
    }

    #[test]
    fn toggle_sync_drawings_merges_deduplicates_and_resolves_id_collisions() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(21);
        add_chart(&mut workspace, 1, "BTCUSDT", &ctx);
        add_chart(&mut workspace, 2, "BTCUSDT", &ctx);

        // c1 (not focused) has id=1 (at 100) and id=2 (at 200).
        // c2 (focused) has id=1 (at 300, collides with c1's id=1), id=5 (at 500),
        // and a duplicate of c1's at 100 with id=7.
        {
            let ch1 = workspace.charts.iter_mut().find(|c| c.id == 1).unwrap();
            ch1.drawings = vec![rectangle(1, 100), rectangle(2, 200)];
            ch1.next_drawing_id = 3;
        }
        {
            let ch2 = workspace.charts.iter_mut().find(|c| c.id == 2).unwrap();
            ch2.drawings = vec![
                rectangle(1, 300),
                rectangle(5, 500),
                rectangle(7, 100),
                ruler(88),
            ];
            ch2.next_drawing_id = 8;
        }
        workspace.focused = Some(2);

        workspace.toggle_sync_drawings();
        assert!(workspace.sync_drawings);

        // The focused c2 comes first: keeps id=1 (at 300), id=5 (at 500), id=7 (at 100).
        // c1's at 100 is deduplicated; c1's id=2 (at 200) keeps id=2.
        // All non-ruler drawings are identical on both charts, c2 keeps ruler 88,
        // and next_drawing_id is max_id + 1 = 8.
        assert_eq!(drawing_ids(&workspace, 1), [1, 5, 7, 2]);
        assert_eq!(drawing_ids(&workspace, 2), [1, 5, 7, 2, 88]);
        for chart in &workspace.charts {
            assert_eq!(chart.next_drawing_id, 8);
        }
    }
}
