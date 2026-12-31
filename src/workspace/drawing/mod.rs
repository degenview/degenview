//! Drawings on a chart: what is saved, the properties dialog, templates and defaults, locking, and merging another Mac's edits.

pub(in crate::workspace) mod content;
pub(in crate::workspace) mod favorites;
pub(in crate::workspace) mod links;
pub(in crate::workspace) mod tool_rail;
pub(in crate::workspace) mod tools;

pub(in crate::workspace) mod shared;
use super::ChartWorkspace;
use crate::i18n::{tr, tr_n};
use crate::model::drawings::market::MarketDrawings;
use crate::model::drawings::own;
use crate::model::{Drawing, DrawingCommand};
use crate::store::drawing_template::{DrawingPrefs, DrawingTemplateStore};
use crate::ui::TemplateSaveDialog;
use crate::ui::drawing::properties::{self, DrawingProperties};
use crate::workspace::chart::drawing_sets::is_shared;
use eframe::egui;
use std::collections::{BTreeSet, HashMap, HashSet};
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
    let local = &renumber_new(base, local, remote);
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
    merged
}

/// `local` with fresh ids where a drawing made here since the last save took the id of one made
/// elsewhere: builds that counted their ids give two drawings the same one. Ids are unique per
/// chart, across markets (a layout's sync records are keyed by chart and id), and the merge matches
/// by them, so without this one of the two drawings would be dropped. The drawing that was stored
/// keeps its id, as in the sync engine. A drawing this version cannot read came from a row and
/// keeps its own.
fn renumber_new(
    base: &MarketDrawings,
    local: &MarketDrawings,
    remote: &MarketDrawings,
) -> MarketDrawings {
    let saved: HashSet<(&str, u64)> = base
        .sets()
        .flat_map(|(market, set)| set.iter().map(move |d| (market, d.stored_id())))
        .collect();
    let theirs: HashMap<u64, (&str, &Drawing)> = remote
        .sets()
        .flat_map(|(market, set)| set.iter().map(move |d| (d.stored_id(), (market, d))))
        .collect();
    let mut renumbered = MarketDrawings::default();
    for (market, drawings) in local.sets() {
        let set = drawings
            .iter()
            .map(|drawing| {
                let id = drawing.stored_id();
                let taken = id != 0
                    && !saved.contains(&(market, id))
                    && !matches!(drawing, Drawing::Unreadable(_))
                    && theirs
                        .get(&id)
                        .is_some_and(|&(at, other)| at != market || other != drawing);
                if !taken {
                    return drawing.clone();
                }
                drawing.clone().with_id(own::new_id())
            })
            .collect();
        renumbered.put(market, set);
    }
    renumbered
}

/// Drawings the strip's lock and hide controls act on: everything but the transient ruler and
/// rows this version cannot read.
pub(super) fn is_lockable(drawing: &Drawing) -> bool {
    !is_ruler(drawing) && drawing.tool().is_some()
}

impl ChartWorkspace {
    /// Applies drawing commands an MCP tool planned from [`Self::chart_data`] through the same
    /// path as the pointer, so they are one undo step and are saved like any other edit.
    /// `next_free_id` is the first id the commands left unused; the chart takes those below it as
    /// used (0 when the commands mint none).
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
            chart.drawings.reserve_ids(next_free_id);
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

    /// Saves the strip's options this tab changed and takes up those chosen elsewhere: in
    /// another tab, or on another Mac. The cursor stays the tab's own; the stored one is what
    /// the next tab starts on.
    pub(super) fn sync_drawing_prefs(&mut self) {
        let (seen, mine) = (self.tools.saved_prefs, self.tools.prefs);
        let now = self.drawing_templates().sync_prefs(&seen, &mine);
        // Read again: opening the preferences for the first time also set the tab's cursor.
        let cursor = if seen == mine {
            self.tools.prefs.cursor
        } else {
            mine.cursor
        };
        self.tools.prefs = DrawingPrefs { cursor, ..now };
        self.tools.saved_prefs = self.tools.prefs;
    }

    /// Asks for a name to save `drawing`'s look under.
    pub(super) fn ask_to_save_template(&mut self, drawing: &Drawing) {
        let book = self.drawing_templates().book();
        self.tools.template_save = TemplateSaveDialog::new(drawing, book);
    }

    pub(super) fn show_template_save(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.tools.template_save.take() else {
            return;
        };
        if dialog.show(ctx, self.drawing_templates()) {
            self.tools.template_save = Some(dialog);
        }
    }

    /// Opens the properties dialog of one drawing (replacing any other that was open).
    pub(super) fn open_drawing_properties(&mut self, chart_id: u64, drawing_id: u64) {
        // One dialog at a time: a request while one is open (a Return meant for it, say) must
        // not replace the edits in it.
        if self.tools.properties.is_some() {
            return;
        }
        let pinned = self.drawing_templates().prefs().keep_drawing_settings_open;
        self.tools.properties = self
            .charts
            .iter()
            .find(|chart| chart.id == chart_id)
            .and_then(|chart| chart.drawings.iter().find(|d| d.id() == drawing_id))
            .filter(|drawing| !drawing.locked())
            .and_then(|drawing| DrawingProperties::new(chart_id, drawing, pinned));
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
            .flat_map(|chart| chart.drawings.iter())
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
        let outcome = dialog::show(
            ctx,
            egui::Id::unique("remove-locked-drawings"),
            &spec,
            |ui| {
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
            },
        );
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
        let (count, shared) = self
            .charts
            .iter()
            .find(|chart| chart.id == chart_id)
            .map_or((0, 0), |chart| {
                let removed = || chart.drawings.iter().filter(|d| is_lockable(d));
                (
                    removed().count(),
                    removed().filter(|d| is_shared(d)).count(),
                )
            });
        if count == 0 {
            self.tools.confirm_remove = None;
            return;
        }
        let mut message = tr_n!(
            count,
            "{count} drawing will be removed from this chart. You can undo it.",
            "{count} drawings will be removed from this chart. You can undo it."
        );
        if shared > 0 {
            // A paragraph of its own: shared drawings go from every chart that shows them.
            message.push_str("\n\n");
            message.push_str(&tr_n!(
                shared,
                "{count} of them is synced and goes from other charts too.",
                "{count} of them are synced and go from other charts too."
            ));
        }
        let result = crate::ui::kit::confirm(
            ctx,
            egui::Id::unique("remove-drawings"),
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
        let outcome = {
            let templates = self.drawing_templates();
            dialog.show(ctx, templates)
        };
        let replace_requested = dialog.take_replace_request();
        if replace_requested {
            self.replace_picture_request(ctx, chart_id, drawing_id);
        }
        match outcome {
            properties::Outcome::Open => {
                // Remember the user's pin choice as the default for the next dialog.
                let pinned = dialog.pinned();
                let templates = self.drawing_templates();
                let current = templates.prefs();
                if current.keep_drawing_settings_open != pinned {
                    let mut next = current;
                    next.keep_drawing_settings_open = pinned;
                    let _ = templates.sync_prefs(&current, &next);
                }
                self.tools.properties = Some(dialog);
            }
            properties::Outcome::Cancel => {
                if dialog.cancel_restores_look() {
                    self.remember_stored_look(chart_id, drawing_id);
                }
            }
            properties::Outcome::Apply(drawing) => {
                let drawing = *drawing;
                // Moving an anchor or editing the text leaves the tool's default alone.
                let command = if dialog.has_new_look() {
                    DrawingCommand::Style {
                        id: drawing_id,
                        drawing,
                        remember: true,
                    }
                } else {
                    DrawingCommand::Replace {
                        id: drawing_id,
                        drawing,
                    }
                };
                self.apply_drawing_commands(chart_id, vec![command]);
            }
        }
    }

    /// Makes the look the drawing has on the chart its tool's next default.
    fn remember_stored_look(&mut self, chart_id: u64, drawing_id: u64) {
        let stored = self
            .charts
            .iter()
            .find(|chart| chart.id == chart_id)
            .and_then(|chart| chart.drawings.iter().find(|d| d.id() == drawing_id))
            .cloned();
        self.remember_restyle(&stored);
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
}

#[cfg(test)]
mod move_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Tool;
    use crate::model::drawings::template::style_for;
    use crate::workspace::PersistedWorkspace;
    use crate::workspace::test_support::{
        candle, chart_with_drawings, drawing_ids, empty_workspace, rectangle, unreadable,
    };

    #[test]
    fn drawings_planned_for_mcp_are_one_undo_step_and_keep_their_style_on_save() {
        use crate::mcp::chart::drawings::{
            AnchorSpec, McpDrawingTool, NewDrawing, PriceField, PriceSpec,
        };
        use crate::model::chart::kind::LineDash;
        let mut workspace = empty_workspace(9);
        // The chart's own drawings: how far new ones are shared is another test's.
        workspace.drawing_templates();
        workspace.tools.prefs.sync = None;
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
        let first_id = data.next_drawing_id;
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
        let planned = crate::mcp::chart::data::plan_add(
            data.drawings,
            data.candles,
            false,
            first_id,
            &[line, zone],
        )
        .unwrap();
        let commands: Vec<DrawingCommand> =
            planned.iter().cloned().map(DrawingCommand::Add).collect();
        workspace.apply_planned_drawings(chart_id, commands, first_id + 2);

        assert_eq!(
            drawing_ids(&workspace, chart_id),
            [1, first_id, first_id + 1]
        );
        let next = workspace.chart_data(chart_id).unwrap().next_drawing_id;
        assert!(next != first_id && next != first_id + 1);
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
        assert_eq!(
            drawing_ids(&workspace, chart_id),
            [1, first_id, first_id + 1]
        );

        // A chart that is not there changes nothing.
        workspace.apply_planned_drawings(404, vec![DrawingCommand::Remove(1)], 50);
        assert_eq!(
            drawing_ids(&workspace, chart_id),
            [1, first_id, first_id + 1]
        );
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

    /// Cancel takes back a look the chart showed, which on TradingView makes the drawing's own
    /// look the tool's next default.
    #[test]
    fn the_dialogs_cancel_and_ok_set_the_default_to_the_look_the_drawing_is_left_with() {
        let mut workspace = empty_workspace(17);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        let ctx = egui::Context::default();
        let original = *rectangle(1, 100).style().expect("style");
        let mut thick = original;
        thick.stroke.width = 8.0;
        let close_with = |workspace: &mut ChartWorkspace, key: Option<egui::Key>| {
            workspace.open_drawing_properties(chart, 1);
            let dialog = workspace.tools.properties.as_mut().expect("dialog");
            if let Some(key) = key {
                dialog.set_draft_style_for_test(thick);
                let press = egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                };
                for events in [Vec::new(), vec![press]] {
                    let input = egui::RawInput {
                        events,
                        ..Default::default()
                    };
                    let mut output = ctx.run_ui(input, |ui| {
                        workspace.show_drawing_properties(ui.ctx());
                    });
                    output.textures_delta.clear();
                }
                assert!(workspace.tools.properties.is_none(), "{key:?} closes it");
            }
        };
        // Another drawing of the tool made its own look the default.
        let mut other = original;
        other.stroke.width = 3.0;
        workspace
            .drawing_templates()
            .remember(Tool::Rectangle, &other)
            .expect("saved");

        close_with(&mut workspace, Some(egui::Key::Escape));
        let defaults = workspace.drawing_templates().defaults().clone();
        assert_eq!(style_for(Tool::Rectangle, &defaults), original);

        close_with(&mut workspace, Some(egui::Key::Enter));
        let defaults = workspace.drawing_templates().defaults().clone();
        assert_eq!(style_for(Tool::Rectangle, &defaults), thick);
        workspace.undo(&ctx);
        let defaults = workspace.drawing_templates().defaults().clone();
        assert_eq!(style_for(Tool::Rectangle, &defaults), original);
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

    /// A two-chart workspace driven by pointer events, as the window drives it.
    struct Grid {
        ctx: egui::Context,
        workspace: ChartWorkspace,
        paper: std::sync::Arc<std::sync::Mutex<crate::host::paper::PaperHost>>,
        time: f64,
    }

    impl Grid {
        fn new() -> Self {
            let mut workspace = empty_workspace(1);
            for symbol in ["BTCUSDT", "ETHUSDT"] {
                chart_with_drawings(&mut workspace, symbol, &[]);
            }
            for chart in &mut workspace.charts {
                chart.candles = (0..80).map(|i| candle(i * 60_000, 1.5)).collect();
                chart.loading = false;
            }
            let store = std::sync::Arc::new(std::sync::Mutex::new(
                crate::store::Store::open_in_memory().expect("in-memory store"),
            ));
            let paper = std::sync::Arc::new(std::sync::Mutex::new(
                crate::host::paper::PaperHost::load(store),
            ));
            let mut grid = Self {
                ctx: egui::Context::default(),
                workspace,
                paper,
                time: 0.0,
            };
            grid.rest();
            grid
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 0.05;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 900.0),
                )),
                time: Some(self.time),
                events,
                focused: true,
                ..Default::default()
            };
            let (workspace, paper) = (&mut self.workspace, &self.paper);
            let mut output = self.ctx.run_ui(input, |ui| {
                workspace.ui(ui, paper);
            });
            output.textures_delta.clear();
        }

        fn rest(&mut self) {
            for _ in 0..4 {
                self.frame(Vec::new());
            }
        }

        fn click(&mut self, at: egui::Pos2, modifiers: egui::Modifiers) {
            self.frame(vec![
                egui::Event::ModifiersChanged(modifiers),
                egui::Event::PointerMoved(at),
            ]);
            self.frame(Vec::new());
            for pressed in [true, false] {
                self.frame(vec![egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers,
                }]);
            }
            self.frame(vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)]);
            self.rest();
        }

        /// A point of chart `index`'s plot, `x` points right of its middle.
        fn plot(&self, index: usize, x: f32) -> egui::Pos2 {
            self.workspace.charts[index].chart.body_rect().center() + egui::vec2(x, 0.0)
        }

        fn measured(&self) -> Vec<bool> {
            self.workspace
                .charts
                .iter()
                .map(|chart| chart.chart.measure_drawing().is_some())
                .collect()
        }

        /// How many of the Ruler's measurements each chart holds.
        fn rulers(&self) -> Vec<usize> {
            let charts = self.workspace.charts.iter();
            charts
                .map(|chart| chart.drawings.iter().filter(|d| d.is_ruler()).count())
                .collect()
        }

        /// Measures on chart `index` with the Ruler in hand.
        fn rule_on(&mut self, index: usize) {
            self.click(self.plot(index, -60.0), egui::Modifiers::NONE);
            self.click(self.plot(index, 60.0), egui::Modifiers::NONE);
        }

        /// A point of chart `index`'s price axis.
        fn axis(&self, index: usize) -> egui::Pos2 {
            let card = self.workspace.charts[index].chart.snapshot_frame();
            egui::pos2(card.right() - 10.0, card.center().y)
        }

        fn measure_on(&mut self, index: usize) {
            self.click(self.plot(index, -60.0), egui::Modifiers::SHIFT);
            self.click(self.plot(index, 60.0), egui::Modifiers::NONE);
        }
    }

    #[test]
    fn one_measurement_at_a_time_across_charts_and_never_a_drawing() {
        let mut grid = Grid::new();
        grid.measure_on(0);
        assert_eq!(grid.measured(), [true, false]);
        assert!(grid.workspace.charts[0].drawings.is_empty());
        // A click on the other chart takes it off.
        grid.click(grid.plot(1, 0.0), egui::Modifiers::NONE);
        assert_eq!(grid.measured(), [false, false]);
        // So does a measurement started there.
        grid.measure_on(0);
        grid.measure_on(1);
        assert_eq!(grid.measured(), [false, true]);
    }

    #[test]
    fn one_ruler_at_a_time_across_charts_with_keep_drawing_on() {
        let mut grid = Grid::new();
        grid.workspace.tools.prefs.keep_drawing = true;
        grid.workspace.arm_tool(crate::model::Tool::Ruler);
        grid.rule_on(0);
        assert_eq!(grid.rulers(), [1, 0]);
        grid.rule_on(0);
        assert_eq!(grid.rulers(), [1, 0], "the next one replaces it");
        grid.rule_on(1);
        assert_eq!(grid.rulers(), [0, 1], "on another chart too");
        assert_eq!(
            grid.workspace.tools.active_tool(),
            crate::model::Tool::Ruler
        );
        assert_eq!(grid.workspace.history.steps(), 0);
    }

    #[test]
    fn with_keep_drawing_off_a_ruler_stays_until_the_press_that_puts_the_tool_down() {
        let mut grid = Grid::new();
        grid.workspace.tools.prefs.keep_drawing = false;
        grid.workspace.arm_tool(crate::model::Tool::Ruler);
        grid.rule_on(0);
        // The other chart's axis neither takes the measurement off nor leaves the Ruler in hand
        // without one, which would start another at the next press.
        grid.click(grid.axis(1), egui::Modifiers::NONE);
        assert_eq!(grid.rulers(), [1, 0]);
        // A press on a plot puts it down, on the other chart as on its own.
        for index in [0, 1] {
            grid.workspace.arm_tool(crate::model::Tool::Ruler);
            grid.rule_on(0);
            grid.click(grid.plot(index, 0.0), egui::Modifiers::NONE);
            assert_eq!(grid.rulers(), [0, 0], "pressed on chart {index}");
            assert_eq!(
                grid.workspace.tools.active_tool(),
                crate::model::Tool::Cursor
            );
        }
    }

    #[test]
    fn any_press_on_another_chart_takes_the_measurement_off() {
        let mut grid = Grid::new();
        // Its own price axis leaves it.
        grid.measure_on(0);
        grid.click(grid.axis(0), egui::Modifiers::NONE);
        assert_eq!(grid.measured(), [true, false]);
        // The other chart's price axis takes it off.
        grid.click(grid.axis(1), egui::Modifiers::NONE);
        assert_eq!(grid.measured(), [false, false]);
        // So does a right-click there.
        grid.measure_on(0);
        let at = grid.plot(1, 0.0);
        grid.frame(vec![egui::Event::PointerMoved(at)]);
        grid.frame(vec![egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }]);
        assert_eq!(grid.measured(), [false, false]);
    }

    #[test]
    fn what_puts_a_ruler_measurement_away_puts_the_shift_one_away_too() {
        let take: [fn(&mut ChartWorkspace); 3] = [
            |workspace| workspace.arm_tool(crate::model::Tool::TrendLine),
            |workspace| workspace.arm_zoom_in(),
            |workspace| workspace.drop_rulers(),
        ];
        for (index, take) in take.into_iter().enumerate() {
            let mut grid = Grid::new();
            grid.measure_on(0);
            take(&mut grid.workspace);
            assert_eq!(grid.measured(), [false, false], "case {index}");
        }
    }

    #[test]
    fn escape_takes_the_measurement_before_the_selection() {
        let mut grid = Grid::new();
        let chart = grid.workspace.charts[0].id;
        grid.workspace.charts[0]
            .drawings
            .shown_mut()
            .push(rectangle(1, 0));
        grid.measure_on(0);
        grid.workspace.select_drawings(chart, vec![1]);
        grid.frame(vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        assert_eq!(grid.measured(), [false, false]);
        assert_eq!(grid.workspace.tools.selected_on(chart), vec![1]);
    }
}
