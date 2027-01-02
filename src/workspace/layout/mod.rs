//! Saved layouts: the workspace's persisted form, its dirty state, and opening, saving, renaming and deleting layouts.

pub(in crate::workspace) mod autosave;
pub(in crate::workspace) mod session;

use super::chart::Chart;
use super::chart::collection::AddChartOutcome;
use super::drawing::merge_remote_markets;
use super::layout::autosave::AutosaveState;
use crate::i18n::tr;

use super::{ChartWorkspace, PersistedWorkspace, UnsavedBase};
use crate::clock::now_ms;
use crate::model::drawings::market::MarketDrawings;
use crate::model::drawings::synced::SyncedDrawing;
use crate::model::watchlist::{WatchlistInstrument, new_id};
use crate::model::{ChartConfig, ChartStudies, ChartSyncSettings, LayoutSnapshot, SavedView};
use crate::ui::workspace::layout_prompts::{
    self, NameOutcome, NamePrompt, PendingLayout, UnsavedChoice,
};
use degenview_chart_core::grid;
use degenview_market_core::{DataSource, InstrumentId, Timeframe};
use eframe::egui;

impl ChartWorkspace {
    pub fn persisted(&self) -> PersistedWorkspace {
        PersistedWorkspace {
            id: self.id,
            timeframe: self.shared_timeframe,
            watchlist_visible: self.watchlist_pane.is_visible(),
            news_visible: self.news_panel.is_some(),
            watchlist_shows_detail: self.watchlist_pane.shows_detail(),
            watchlist_heatmap: self.watchlist_pane.shows_heatmap(),
            watchlist_selected_list: self.watchlist_pane.selected_list_id(),
            charts: self.charts.iter().map(Chart::persisted).collect(),
            columns: self.columns.clone(),
            focused: self.focused,
            next_id: self.next_id,
            sync: self.sync,
            active_view: self.layout.active_view_id,
            custom_title: self.custom_title.clone(),
            link: self.link,
            unsaved: self.unsaved_base(),
            shared: self.shared.unsaved.clone(),
            start_blank: self.layout.start_blank,
        }
    }

    /// What the unsaved edits started from, for the session to keep; `None` when there are none.
    fn unsaved_base(&self) -> Option<UnsavedBase> {
        let layout = self
            .layout
            .baseline
            .as_ref()
            .filter(|_| self.fingerprint_changed())
            .cloned();
        let drawings = self.drawings_dirty().then(|| {
            self.layout
                .saved_drawings
                .iter()
                .map(|(chart, drawings)| (*chart, drawings.clone()))
                .collect()
        });
        (layout.is_some() || drawings.is_some()).then_some(UnsavedBase { layout, drawings })
    }

    /// The baseline of a tab restored from the session. Edits that were not saved stay unsaved,
    /// and what the open layout has gained since (another Mac, another tab) is merged in.
    pub(super) fn restore_baseline(&mut self, unsaved: Option<UnsavedBase>) {
        self.set_baseline();
        if let Some(UnsavedBase { layout, drawings }) = unsaved {
            if let Some(mut layout) = layout {
                self.complete_studies(&mut layout);
                self.layout.baseline = Some(layout);
            }
            if let Some(drawings) = drawings {
                self.layout.saved_drawings = drawings.into_iter().collect();
            }
        }
        self.merge_stored_layout();
    }

    /// A base stored by a build that did not compare indicators and scripts holds none. They
    /// come from the saved layout's row, which is what was saved; for a chart it does not hold,
    /// or a tab with no layout, from the chart as it is now.
    fn complete_studies(&self, base: &mut LayoutSnapshot) {
        if base.configs.iter().all(|config| config.studies.is_some()) {
            return;
        }
        let saved = self.active_view();
        let now = self.layout_snapshot();
        for config in base.configs.iter_mut().filter(|c| c.studies.is_none()) {
            let row = saved
                .iter()
                .flat_map(|view| &view.charts)
                .find(|chart| chart.id == config.id);
            config.studies = match row {
                Some(row) => {
                    let (indicators, scripts) = row.opened_studies();
                    Some(ChartStudies::new(indicators, &scripts))
                }
                None => now
                    .configs
                    .iter()
                    .find(|other| other.id == config.id)
                    .and_then(|other| other.studies.clone()),
            };
        }
    }

    pub fn layout_snapshot(&self) -> LayoutSnapshot {
        LayoutSnapshot {
            timeframe: self.shared_timeframe,
            configs: self
                .charts
                .iter()
                .map(|chart| {
                    let (indicators, scripts) = chart.studies();
                    ChartConfig {
                        id: chart.id,
                        symbol: chart.symbol.clone(),
                        source: chart.source,
                        timeframe: chart.own_timeframe,
                        scale_mode: chart.scale_mode,
                        scale_inverted: chart.scale_inverted,
                        price_autoscale: chart.chart.price_autoscale(),
                        session: chart.session,
                        appearance: chart.chart.appearance(),
                        card: chart.card,
                        overlays: chart.overlays.clone(),
                        studies: Some(ChartStudies::new(indicators, scripts)),
                    }
                })
                .collect(),
            columns: self
                .columns
                .iter()
                .map(|column| column.chart_ids().to_vec())
                .collect(),
            sizes: grid::sizes(&self.columns),
            sync: self.sync,
        }
    }

    /// Whether the tab holds anything the saved layout does not: what "(unsaved)" says, what the
    /// "save changes?" question asks about and what Autosave writes. Zoom, pane heights and
    /// folding, focus and watchlist edits do not count, nor do shared drawings, which are stored
    /// as they are made.
    pub fn is_dirty(&self) -> bool {
        self.fingerprint_changed() || self.drawings_dirty()
    }

    /// Whether the charts, their arrangement, settings or indicators differ from the last save.
    fn fingerprint_changed(&self) -> bool {
        self.layout
            .baseline
            .as_ref()
            .is_some_and(|baseline| *baseline != self.layout_snapshot())
    }

    pub fn mark_clean(&mut self) {
        self.set_baseline();
    }

    /// Records the layout as saved: its fingerprint, and the drawings it holds.
    pub(super) fn set_baseline(&mut self) {
        self.layout.baseline = Some(self.layout_snapshot());
        self.layout.saved_drawings = self
            .charts
            .iter()
            .map(|chart| (chart.id, chart.stored_drawings()))
            .collect();
    }

    /// Merges the stored layout in when the database has been written since this tab last looked.
    pub(super) fn follow_stored_layout(&mut self) {
        let stamp = self
            .store
            .lock()
            .ok()
            .and_then(|store| store.change_stamp());
        if stamp.is_none() || stamp != self.layout.seen_stamp {
            self.merge_stored_layout();
            self.layout.seen_stamp = stamp;
        }
    }

    /// Brings what the open layout's stored row holds into the live charts: another tab on the
    /// layout saved it, or iCloud Sync merged another Mac's edit into it. Loses nothing drawn here
    /// since the last save, and writes nothing back. A save does this first: a tab that wrote its
    /// own lists over the row would delete what it never saw, and sync would carry that on.
    pub fn merge_stored_layout(&mut self) {
        let Some(view) = self.active_view() else {
            return;
        };
        for saved in &view.charts {
            let Some(chart) = self.charts.iter_mut().find(|chart| chart.id == saved.id) else {
                continue;
            };
            let mut remote = saved.drawings.clone();
            // As the chart will hold them, or rows merged elsewhere would read as an edit here.
            remote.normalize();
            let base = self
                .layout
                .saved_drawings
                .get(&chart.id)
                .cloned()
                .unwrap_or_default();
            if base == remote {
                continue;
            }
            let local = chart.stored_drawings();
            let merged = merge_remote_markets(&base, &local, &remote);
            if merged != local {
                chart.set_stored_drawings(merged);
            }
            self.layout.saved_drawings.insert(chart.id, remote);
        }
    }

    /// Whether a drawing only this tab holds differs from the last save: one of a chart's own, or,
    /// on a tab with no saved layout, one shared within it.
    fn drawings_dirty(&self) -> bool {
        let none = MarketDrawings::default();
        let own = self.charts.iter().any(|chart| {
            let saved = self.layout.saved_drawings.get(&chart.id).unwrap_or(&none);
            !chart.stored_drawings_are(saved)
        });
        own || (self.layout.active_view_id.is_none() && !self.shared.unsaved.is_empty())
    }

    pub(super) fn load_saved_views(&self) -> Vec<SavedView> {
        self.store
            .lock()
            .map(|store| store.saved_views())
            .unwrap_or_default()
    }

    /// The saved layouts' menu entries; cheap enough to ask every frame.
    pub(super) fn layout_index(
        &self,
    ) -> std::sync::Arc<crate::store::chart::saved_view::LayoutIndex> {
        self.store
            .lock()
            .map(|store| store.layout_index())
            .unwrap_or_default()
    }

    pub(super) fn active_view(&self) -> Option<SavedView> {
        let id = self.layout.active_view_id?;
        self.load_saved_views()
            .into_iter()
            .find(|view| view.id == id)
    }

    /// The most recently opened (or saved) layout, or the newest one when none has been opened on
    /// this device yet (e.g. freshly imported or synced from another Mac).
    fn last_saved_view(&self) -> Option<SavedView> {
        self.load_saved_views().into_iter().max_by_key(|view| {
            (
                view.last_opened_at_ms.is_some(),
                view.last_opened_at_ms.unwrap_or(view.created_at_ms),
                view.created_at_ms,
            )
        })
    }

    /// When a market is opened into an empty unnamed tab, loads it into the last-used saved layout
    /// (mirroring TradingView) instead of a blank unnamed workspace. Returns `None` when the tab
    /// already has charts/a layout or no saved layouts exist.
    pub(in crate::workspace) fn open_in_last_layout(
        &mut self,
        instrument: &InstrumentId,
        ctx: &egui::Context,
    ) -> Option<AddChartOutcome> {
        if !self.charts.is_empty()
            || self.layout.active_view_id.is_some()
            || self.layout.start_blank
        {
            return None;
        }
        let view = self.last_saved_view()?;
        self.restore_saved_view(&view, ctx);
        let retarget = if instrument.source == DataSource::CoinMarketCap {
            // CoinMarketCap gauges neither lead nor follow normal price charts: only retarget an
            // existing gauge in the layout, never displace a price pane.
            self.charts
                .iter()
                .find(|chart| chart.is_market() && chart.source == DataSource::CoinMarketCap)
                .map(|chart| chart.id)
        } else {
            self.linked_target(instrument.source)
                .or_else(|| self.symbol_leader())
        };
        let chart_id =
            if let Some(existing) = self.charts.iter().find(|chart| {
                InstrumentId::new(chart.source, &chart.symbol).is_same_market(instrument)
            }) {
                let id = existing.id;
                self.focus_chart(id);
                if self.sync.symbol && instrument.source != DataSource::CoinMarketCap {
                    self.follow_symbol(id, ctx);
                }
                id
            } else if let Some(target_id) = retarget {
                let item = WatchlistInstrument::from_market(
                    instrument.source,
                    &instrument.symbol,
                    &instrument.symbol,
                );
                if let Some(chart) = self.charts.iter_mut().find(|chart| chart.id == target_id) {
                    chart.replace_market(&item);
                }
                self.market_changed(target_id, ctx);
                if self.sync.symbol && instrument.source != DataSource::CoinMarketCap {
                    self.follow_symbol(target_id, ctx);
                }
                target_id
            } else {
                self.add_chart_with_symbol(&instrument.symbol, instrument.source, ctx);
                self.charts.last().map_or(0, |chart| chart.id)
            };
        // Clean baseline so opening an asset in the last layout does not look unsaved or trigger
        // Autosave to overwrite the layout's saved symbol until the user makes a change.
        self.set_baseline();
        self.layout.autosave = AutosaveState::default();
        Some(AddChartOutcome {
            chart_id,
            created: true,
        })
    }

    /// The toolbar menu's "Save": save in place, or ask for a name the first time.
    pub(super) fn request_save(&mut self, ctx: &egui::Context) {
        if self.layout.active_view_id.is_some() {
            self.save_active(true);
        } else {
            self.open_name_prompt(NamePrompt::Save { then: None }, ctx);
        }
    }

    /// The Save shortcut (⌘S / Ctrl+S) and any app-level save.
    pub fn save_layout(&mut self, ctx: &egui::Context) {
        self.request_save(ctx);
    }

    pub(super) fn open_name_prompt(&mut self, prompt: NamePrompt, ctx: &egui::Context) {
        let base = self.layout.active_view_name.clone();
        self.layout.prompt_name = match prompt {
            NamePrompt::Copy => tr!(
                "{name} copy",
                name = base.as_deref().unwrap_or(tr!("My Chart"))
            ),
            NamePrompt::Rename => base.unwrap_or_default(),
            NamePrompt::Save { .. } => String::new(),
        };
        self.layout.prompt_focus = true;
        self.layout.prompt = Some(prompt);
        ctx.request_repaint();
    }

    fn close_name_prompt(&mut self) {
        self.layout.prompt = None;
        self.layout.prompt_name.clear();
    }

    /// Writes the live layout over the open one, keeping its autosave choice. A failure leaves
    /// the layout dirty; `report` says whether to interrupt with an alert (autosave only flags it).
    pub(super) fn save_active(&mut self, report: bool) -> bool {
        self.merge_stored_layout();
        let Some(existing) = self.active_view() else {
            return false;
        };
        let view = self.build_view(
            existing.id,
            existing.name.clone(),
            existing.created_at_ms,
            Some(now_ms()),
            existing.autosave,
        );
        match self.upsert_view(view) {
            Ok(()) => {
                self.mark_clean();
                self.layout.autosave = AutosaveState::default();
                true
            }
            Err(error) => {
                if report {
                    self.layout.error = Some(tr!(
                        "Couldn’t save “{layout}”: {error}",
                        layout = existing.name,
                        error = error
                    ));
                }
                false
            }
        }
    }

    /// First save of an unnamed layout (or a copy): mints a new identity.
    pub(super) fn save_named(&mut self, name: String, autosave: Option<bool>) -> bool {
        let previous = self.layout.active_view_id;
        let carried = self.shared_within(previous);
        let view = self.build_view(new_id(), name, now_ms(), Some(now_ms()), autosave);
        let (id, name) = (view.id, view.name.clone());
        match self.upsert_view(view) {
            Ok(()) => {
                self.layout.active_view_id = Some(id);
                self.layout.active_view_name = Some(name);
                self.layout.start_blank = false;
                self.share_in_new_layout(id, carried, previous.is_some());
                self.mark_clean();
                self.layout.autosave = AutosaveState::default();
                true
            }
            Err(error) => {
                self.layout.error = Some(tr!("Couldn’t save the layout: {error}", error = error));
                false
            }
        }
    }

    /// Captures the live layout into a `SavedView` (without persisting it).
    fn build_view(
        &self,
        id: u64,
        name: String,
        created_at_ms: i64,
        last_opened_at_ms: Option<i64>,
        autosave: Option<bool>,
    ) -> SavedView {
        let persisted = self.persisted();
        SavedView {
            id,
            name,
            timeframe: persisted.timeframe,
            created_at_ms,
            charts: persisted.charts,
            columns: Some(persisted.columns),
            candle_count: self
                .resolved_focused_id()
                .and_then(|id| self.charts.iter().find(|chart| chart.id == id))
                .map_or(0, |chart| chart.chart.visible_candles() as i64),
            last_opened_at_ms,
            autosave,
            sync: persisted.sync,
        }
    }

    fn upsert_view(&self, view: SavedView) -> Result<(), String> {
        let store = self.store.lock().map_err(|error| error.to_string())?;
        let mut views = store.saved_views();
        match views.iter_mut().find(|existing| existing.id == view.id) {
            // Replace in place so the layout keeps its position.
            Some(existing) => *existing = view,
            None => views.push(view),
        }
        store
            .replace_saved_views(&views)
            .map_err(|error| error.to_string())
    }

    /// Edits the open layout's stored row.
    pub(super) fn update_active_view(
        &mut self,
        edit: impl FnOnce(&mut SavedView),
    ) -> Result<(), String> {
        let Some(id) = self.layout.active_view_id else {
            return Ok(());
        };
        let store = self.store.lock().map_err(|error| error.to_string())?;
        let mut views = store.saved_views();
        if let Some(view) = views.iter_mut().find(|view| view.id == id) {
            edit(view);
            store
                .replace_saved_views(&views)
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    /// The menu's "open": write an autosave layout first, ask over unsaved changes, or apply.
    pub(super) fn request_open_saved_view(&mut self, id: u64, ctx: &egui::Context) {
        self.request_pending_layout(PendingLayout::Open(id), ctx);
    }

    /// The menu's "New layout": flush autosave or ask over unsaved changes, then start a clean
    /// unnamed layout on the focused market (or empty if none).
    pub(super) fn request_new_layout(&mut self, ctx: &egui::Context) {
        self.request_pending_layout(PendingLayout::New, ctx);
    }

    fn request_pending_layout(&mut self, pending: PendingLayout, ctx: &egui::Context) {
        if self.autosave_enabled() {
            if self.flush_autosave() {
                self.apply_pending_layout(pending, ctx);
            }
        } else if self.is_dirty() {
            self.layout.pending = Some(pending);
            ctx.request_repaint();
        } else {
            self.apply_pending_layout(pending, ctx);
        }
    }

    fn apply_pending_layout(&mut self, pending: PendingLayout, ctx: &egui::Context) {
        match pending {
            PendingLayout::Open(id) => self.apply_saved_view_by_id(id, ctx),
            PendingLayout::New => self.reset_to_new_layout(ctx),
        }
    }

    fn reset_to_new_layout(&mut self, ctx: &egui::Context) {
        let kept = self.focused_market_chart().map(Chart::market_state);
        self.charts.clear();
        self.columns.clear();
        self.shared_timeframe = Timeframe::DAY_1;
        self.focused = None;
        self.replay.forget_source_chart();
        self.sync = ChartSyncSettings::default();
        self.sync_hub.reset();
        self.drop_rulers();
        self.forget_replaced_charts();
        self.layout.active_view_id = None;
        self.layout.active_view_name = None;
        self.layout.start_blank = true;
        self.drop_unsaved_shared();
        if let Some(market) = kept {
            let id = self.fresh_id();
            let mut chart = self.new_chart(id, market.symbol, market.source, ctx);
            chart.chart.set_title(market.title);
            chart.image_url = market.image_url;
            chart.pm_series = market.pm_series;
            if !chart.pm_series.is_empty() {
                chart.fetch(Timeframe::DAY_1, ctx);
            }
            self.charts.push(chart);
            self.place_in_grid(id);
            self.focused = Some(id);
        }
        self.follow_shared_drawings();
        self.set_baseline();
        self.layout.autosave = AutosaveState::default();
    }

    fn apply_saved_view_by_id(&mut self, id: u64, ctx: &egui::Context) {
        let Some(view) = self
            .load_saved_views()
            .into_iter()
            .find(|view| view.id == id)
        else {
            return;
        };
        self.apply_saved_view(&view, ctx);
    }

    /// Copies the current layout (unsaved changes included) under a new identity; the original
    /// stays as it was saved.
    fn copy_layout(&mut self, name: String) {
        let autosave = self.active_view().and_then(|view| view.autosave);
        self.save_named(name, autosave);
    }

    fn rename_layout(&mut self, name: String) {
        if self.layout.active_view_id.is_none() {
            self.save_named(name, None);
            return;
        }
        let renamed = name.clone();
        match self.update_active_view(|view| view.name = renamed) {
            Ok(()) => self.layout.active_view_name = Some(name),
            Err(error) => {
                self.layout.error = Some(tr!("Couldn’t rename the layout: {error}", error = error));
            }
        }
    }

    pub(super) fn delete_saved_view(&mut self, id: u64) {
        let open = self.layout.active_view_id == Some(id);
        // Deleting the layout removes what is shared within it; an open tab keeps its own copy.
        let carried = open.then(|| self.shared_within(Some(id)));
        let result = self
            .store
            .lock()
            .map_err(|error| error.to_string())
            .and_then(|store| {
                let mut views = store.saved_views();
                views.retain(|view| view.id != id);
                store
                    .replace_saved_views(&views)
                    .map_err(|error| error.to_string())
            });
        if let Err(error) = result {
            self.layout.error = Some(tr!("Couldn’t delete the layout: {error}", error = error));
            return;
        }
        if let Some(carried) = carried {
            self.become_unnamed(carried);
        }
        self.follow_shared_drawings();
    }

    /// The open layout is no more: the tab keeps its charts, and what was shared within the
    /// layout, and is one with no saved layout.
    pub(in crate::workspace) fn become_unnamed(&mut self, carried: Vec<SyncedDrawing>) {
        self.layout.active_view_id = None;
        self.layout.active_view_name = None;
        self.layout.autosave = AutosaveState::default();
        self.keep_as_unsaved(carried);
    }

    /// Drops everything that refers to a chart or its drawings by id. A layout's ids start over,
    /// so a selection, a pending question or an open dialog would land on another chart's.
    pub(super) fn forget_replaced_charts(&mut self) {
        self.tools.forget_charts();
        self.context.forget_charts();
        self.history.clear();
        self.script_setups.clear();
        self.selected_indicator = None;
        self.settings_chart = None;
        self.script_popover = None;
        self.overlay_popover = None;
        self.removing_chart = None;
        self.applying_preset = None;
        self.grid_resize = None;
        self.close_go_to();
    }

    /// Rebuilds the workspace's charts, grid and active-layout identity from `view`, without
    /// setting the dirty baseline or touching `last_opened_at_ms`.
    fn restore_saved_view(&mut self, view: &SavedView, ctx: &egui::Context) {
        self.charts.clear();
        for saved in &view.charts {
            self.charts
                .push(Chart::restored(saved.clone(), view.timeframe, ctx));
        }
        self.shared_timeframe = view.timeframe;
        let chart_ids: Vec<u64> = self.charts.iter().map(|chart| chart.id).collect();
        self.reserve_ids(chart_ids.iter().copied());
        self.columns = grid::resolved(view.columns.as_deref(), &chart_ids, &mut self.next_id);
        self.focused = self.charts.first().map(|chart| chart.id);
        self.replay.forget_source_chart();
        // The saved charts already carry the timeframes that go with these settings.
        self.sync = view.sync;
        self.sync_hub.reset();
        self.drop_rulers();
        self.forget_replaced_charts();
        self.layout.active_view_id = Some(view.id);
        self.layout.active_view_name = Some(view.name.clone());
        self.layout.start_blank = false;
        self.drop_unsaved_shared();
        self.follow_shared_drawings();
        self.take_library_scripts();
    }

    /// Rebuilds the workspace from a saved layout; the one place a layout is applied.
    fn apply_saved_view(&mut self, view: &SavedView, ctx: &egui::Context) {
        self.restore_saved_view(view, ctx);
        self.set_baseline();
        self.layout.autosave = AutosaveState::default();
        let _ = self.update_active_view(|opened| opened.last_opened_at_ms = Some(now_ms()));
    }

    /// The name prompt, the "save changes?" question and the error alert, one at a time.
    pub(super) fn show_layout_sheets(&mut self, ctx: &egui::Context) {
        if let Some(message) = self.layout.error.clone() {
            if layout_prompts::show_error(ctx, &message) {
                self.layout.error = None;
            }
            return;
        }
        if let Some(prompt) = self.layout.prompt {
            let mut focus = std::mem::take(&mut self.layout.prompt_focus);
            let mut name = std::mem::take(&mut self.layout.prompt_name);
            let outcome = layout_prompts::show_name(ctx, prompt, &mut name, &mut focus);
            self.layout.prompt_name = name;
            self.layout.prompt_focus = focus;
            match outcome {
                Some(NameOutcome::Confirm(name)) => {
                    self.close_name_prompt();
                    match prompt {
                        NamePrompt::Save { then } => {
                            if self.save_named(name, None)
                                && let Some(pending) = then
                            {
                                self.layout.pending = None;
                                self.apply_pending_layout(pending, ctx);
                            }
                        }
                        NamePrompt::Copy => self.copy_layout(name),
                        NamePrompt::Rename => self.rename_layout(name),
                    }
                }
                Some(NameOutcome::Cancel) => {
                    self.close_name_prompt();
                    self.layout.pending = None;
                }
                None => {}
            }
            return;
        }
        let Some(pending) = self.layout.pending else {
            return;
        };
        let name = self
            .layout
            .active_view_name
            .clone()
            .unwrap_or_else(|| tr!("Unnamed").to_owned());
        match layout_prompts::show_unsaved(ctx, &name) {
            Some(UnsavedChoice::Save) => {
                if self.layout.active_view_id.is_none() {
                    // The first save needs a name; switching follows it.
                    self.open_name_prompt(
                        NamePrompt::Save {
                            then: Some(pending),
                        },
                        ctx,
                    );
                } else if self.save_active(true) {
                    self.layout.pending = None;
                    self.apply_pending_layout(pending, ctx);
                }
            }
            Some(UnsavedChoice::Discard) => {
                self.layout.pending = None;
                self.apply_pending_layout(pending, ctx);
            }
            Some(UnsavedChoice::Cancel) => self.layout.pending = None,
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::alert::pine::PineAlertSubscription;
    use crate::model::{Drawing, DrawingCommand};
    use crate::workspace::test_support::{
        chart_with_drawings, drawing_ids, empty_workspace, rectangle, unreadable,
    };
    use degenview_market_core::lock::lock;
    use degenview_market_core::{DataSource, InstrumentId};

    /// What another Mac's edit looks like once iCloud Sync has stored it: the saved layout's
    /// drawings for one chart replaced.
    fn store_remote_drawings(workspace: &ChartWorkspace, chart: u64, drawings: Vec<Drawing>) {
        let mut views = workspace.load_saved_views();
        for view in &mut views {
            for saved in view.charts.iter_mut().filter(|saved| saved.id == chart) {
                let market = InstrumentId::new(saved.source, &saved.symbol).key();
                saved.drawings.put(&market, drawings.clone());
            }
        }
        workspace
            .store
            .lock()
            .unwrap()
            .replace_saved_views(&views)
            .unwrap();
    }

    fn live_ids(workspace: &ChartWorkspace, chart: u64) -> Vec<u64> {
        drawing_ids(workspace, chart)
    }

    #[test]
    fn unreadable_drawings_arriving_in_an_open_layout_survive_the_next_autosave() {
        let mut workspace = empty_workspace(8);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        assert!(workspace.save_named("Nico".to_owned(), Some(true)));
        store_remote_drawings(
            &workspace,
            chart,
            vec![rectangle(1, 100), unreadable(50), unreadable(51)],
        );
        workspace.merge_stored_layout();
        store_remote_drawings(
            &workspace,
            chart,
            vec![
                rectangle(1, 100),
                unreadable(50),
                unreadable(51),
                unreadable(52),
            ],
        );
        workspace.merge_stored_layout();

        let stored_ids = |drawings: &[Drawing]| -> Vec<u64> {
            drawings.iter().map(Drawing::stored_id).collect()
        };
        let live = &workspace
            .charts
            .iter()
            .find(|c| c.id == chart)
            .unwrap()
            .drawings;
        assert_eq!(stored_ids(live), [1, 50, 51, 52]);
        // Whatever the next write is, nothing the other Mac drew is dropped.
        workspace.flush_autosave();
        let saved = workspace.load_saved_views();
        let market = workspace.charts[0].drawing_market();
        assert_eq!(
            stored_ids(saved[0].charts[0].drawings.get(&market)),
            [1, 50, 51, 52]
        );
        assert!(
            workspace.chart_data(chart).unwrap().next_drawing_id > 52,
            "new drawings never reuse an id a newer build stored"
        );
    }

    #[test]
    fn a_drawing_another_mac_made_appears_in_the_open_autosave_layout_without_a_write_back() {
        let mut workspace = empty_workspace(8);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        assert!(workspace.save_named("Nico".to_owned(), Some(true)));
        assert!(!workspace.drawings_dirty());

        store_remote_drawings(
            &workspace,
            chart,
            vec![rectangle(1, 100), rectangle(7, 700)],
        );
        workspace.merge_stored_layout();

        assert_eq!(live_ids(&workspace, chart), [1, 7]);
        assert!(
            !workspace.drawings_dirty(),
            "it is already stored: nothing to save"
        );
        // The old behaviour: the next autosave wrote the tab's stale list over the other Mac's.
        assert!(workspace.flush_autosave());
        let saved = workspace.load_saved_views();
        assert_eq!(saved[0].charts[0].drawings.count(), 2);
        // The counter moved past the arrived drawing.
        assert!(workspace.chart_data(chart).unwrap().next_drawing_id > 7);
    }

    #[test]
    fn unsaved_local_drawings_survive_an_incoming_layout_and_still_get_saved() {
        let mut workspace = empty_workspace(8);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1, 2]);
        assert!(workspace.save_named("Nico".to_owned(), Some(true)));
        workspace.apply_drawing_commands(chart, vec![DrawingCommand::Add(rectangle(3, 300))]);
        assert!(workspace.drawings_dirty());

        // Meanwhile the other Mac deleted 2 and drew 7.
        store_remote_drawings(
            &workspace,
            chart,
            vec![rectangle(1, 100), rectangle(7, 700)],
        );
        workspace.merge_stored_layout();

        assert_eq!(live_ids(&workspace, chart), [1, 3, 7]);
        assert!(
            workspace.drawings_dirty(),
            "the drawing made here is still unsaved"
        );
        assert!(workspace.flush_autosave());
        let ids: Vec<u64> = workspace.load_saved_views()[0].charts[0]
            .drawings
            .all()
            .map(Drawing::id)
            .collect();
        assert_eq!(ids, [1, 3, 7]);
    }

    fn chart_on(workspace: &mut ChartWorkspace, symbol: &str) -> u64 {
        let market = InstrumentId::new(DataSource::Binance, symbol);
        workspace
            .add_chart_for(&market, &eframe::egui::Context::default())
            .chart_id
    }

    /// A tab with a chart removed: the id it had.
    fn tab_with_a_removed_chart() -> (ChartWorkspace, u64) {
        let mut workspace = empty_workspace(8);
        chart_on(&mut workspace, "BTCUSDT");
        let removed = chart_on(&mut workspace, "ETHUSDT");
        workspace.remove_chart(removed);
        (workspace, removed)
    }

    #[test]
    fn a_restart_does_not_hand_out_a_removed_charts_id_again() {
        let (workspace, removed) = tab_with_a_removed_chart();

        let mut restored = restart(&workspace);

        assert!(chart_on(&mut restored, "SOLUSDT") > removed);
    }

    #[test]
    fn an_old_tab_row_does_not_hand_out_an_id_a_script_alert_still_names() {
        let (workspace, removed) = tab_with_a_removed_chart();
        let alert: PineAlertSubscription = serde_json::from_value(serde_json::json!({
            "id": 1, "workspace_id": 8, "chart_id": removed, "instance_id": 1,
            "script_name": "S", "symbol_key": "binance:ETHUSDT", "timeframe": "1h",
            "source_hash": "h", "created_at_ms": 0,
        }))
        .expect("an alert");
        lock(&workspace.store)
            .replace_pine_subscriptions(&[alert])
            .expect("stored");
        let mut row = serde_json::to_value(workspace.persisted()).expect("encode");
        row.as_object_mut().expect("a tab row").remove("next_id");

        let mut restored = reopen(&workspace, &row.to_string());

        assert!(chart_on(&mut restored, "SOLUSDT") > removed);
    }

    #[test]
    fn opening_a_layout_does_not_hand_out_an_id_the_tab_has_used() {
        let mut workspace = empty_workspace(8);
        chart_on(&mut workspace, "BTCUSDT");
        assert!(workspace.save_named("One".to_owned(), None));
        let layout = workspace.load_saved_views()[0].clone();
        let removed = chart_on(&mut workspace, "ETHUSDT");

        workspace.apply_saved_view(&layout, &eframe::egui::Context::default());

        assert!(chart_on(&mut workspace, "SOLUSDT") > removed);
    }

    /// What a restart does: the tab row is written, read back and restored over the same store.
    fn restart(workspace: &ChartWorkspace) -> ChartWorkspace {
        let row = serde_json::to_string(&workspace.persisted()).expect("encode");
        reopen(workspace, &row)
    }

    /// Restarts from the row a build that compared no indicators or scripts would have stored.
    fn restart_from_a_base_without_studies(workspace: &ChartWorkspace) -> ChartWorkspace {
        let mut row = serde_json::to_value(workspace.persisted()).expect("encode");
        let configs = row["unsaved"]["layout"]["configs"]
            .as_array_mut()
            .expect("an unsaved layout base");
        for config in configs {
            let config = config.as_object_mut().expect("a chart config");
            config.remove("studies").expect("compared now");
        }
        reopen(workspace, &row.to_string())
    }

    fn reopen(workspace: &ChartWorkspace, row: &str) -> ChartWorkspace {
        ChartWorkspace::restored(
            serde_json::from_str(row).expect("decode"),
            workspace.watchlist.clone(),
            workspace.quote_book.clone(),
            workspace.quote_coordinator.clone(),
            workspace.store.clone(),
            &eframe::egui::Context::default(),
        )
    }

    #[test]
    fn a_bundled_indicator_updated_between_runs_leaves_no_unsaved_change() {
        let obv = crate::model::pine::bundled::find("obv").expect("bundled");
        let mut workspace = empty_workspace(8);
        chart_with_drawings(&mut workspace, "BTCUSDT", &[]);
        workspace.charts[0].chart.add_pine_instance(
            Some(crate::model::pine::bundled::script_id(obv)),
            "OBV",
            "an older release's OBV",
        );
        assert!(workspace.save_named("Nico".to_owned(), None));
        // An unsaved edit, so the session keeps what was saved, old source and all.
        workspace.charts[0].indicators.show_ema = true;

        let mut restored = restart(&workspace);

        let script = &restored.charts[0].chart.pine_instances()[0];
        assert_eq!(script.source.as_ref(), obv.source);
        assert!(restored.is_dirty(), "the edit is still unsaved");
        restored.charts[0].indicators.show_ema = false;
        assert!(!restored.is_dirty(), "the new source is no edit");
    }

    #[test]
    fn drawings_not_saved_before_a_restart_are_still_unsaved_after_it() {
        let mut workspace = empty_workspace(8);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1, 2]);
        assert!(workspace.save_named("Nico".to_owned(), Some(true)));
        workspace.apply_drawing_commands(chart, vec![DrawingCommand::Add(rectangle(3, 300))]);

        let mut restored = restart(&workspace);

        assert_eq!(live_ids(&restored, chart), [1, 2, 3]);
        assert!(restored.drawings_dirty());
        assert!(
            !restored.fingerprint_changed(),
            "the layout itself was saved"
        );
        assert!(restored.flush_autosave());
        assert_eq!(restored.load_saved_views()[0].charts[0].drawings.count(), 3);
    }

    #[test]
    fn a_restart_merges_unsaved_drawings_with_what_the_layout_gained_meanwhile() {
        let mut workspace = empty_workspace(8);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1, 2]);
        assert!(workspace.save_named("Nico".to_owned(), Some(true)));
        workspace.apply_drawing_commands(chart, vec![DrawingCommand::Add(rectangle(3, 300))]);
        // While the app was closed, as far as this tab knows: 2 deleted and 7 drawn.
        store_remote_drawings(
            &workspace,
            chart,
            vec![rectangle(1, 100), rectangle(7, 700)],
        );

        let restored = restart(&workspace);

        assert_eq!(live_ids(&restored, chart), [1, 3, 7]);
        assert!(restored.drawings_dirty());
    }

    #[test]
    fn a_clean_tab_restores_what_the_layout_holds_now() {
        let mut workspace = empty_workspace(8);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        assert!(workspace.save_named("Nico".to_owned(), Some(true)));
        store_remote_drawings(
            &workspace,
            chart,
            vec![rectangle(1, 100), rectangle(7, 700)],
        );

        let restored = restart(&workspace);

        assert_eq!(live_ids(&restored, chart), [1, 7]);
        assert!(!restored.drawings_dirty());
        assert!(restored.persisted().unsaved.is_none());
    }

    #[test]
    fn a_layout_change_not_saved_before_a_restart_still_asks_after_it() {
        let mut workspace = empty_workspace(8);
        chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        assert!(workspace.save_named("Nico".to_owned(), None));
        chart_with_drawings(&mut workspace, "ETHUSDT", &[]);
        assert!(workspace.is_dirty());

        let restored = restart(&workspace);

        assert!(restored.is_dirty());
    }

    fn rectangle_priced(id: u64, price: f64) -> Drawing {
        let anchors = [
            crate::model::Anchor {
                time_ms: 100,
                price,
            },
            crate::model::Anchor {
                time_ms: 110,
                price: price * 1.000_37,
            },
        ];
        let tool = crate::model::Tool::Rectangle;
        Drawing::build(tool, id, &anchors, tool.default_style()).expect("rectangle")
    }

    fn draw(workspace: &mut ChartWorkspace, chart: u64, id: u64) {
        workspace.apply_drawing_commands(chart, vec![DrawingCommand::Add(rectangle(id, 300))]);
    }

    fn draw_at(workspace: &mut ChartWorkspace, chart: u64, id: u64, left: i64) {
        workspace.apply_drawing_commands(chart, vec![DrawingCommand::Add(rectangle(id, left))]);
    }

    /// A second tab on the layout the first has open.
    fn two_tabs() -> (ChartWorkspace, ChartWorkspace, u64) {
        let mut first = empty_workspace(8);
        let chart = chart_with_drawings(&mut first, "BTCUSDT", &[1]);
        assert!(first.save_named("Nico".to_owned(), Some(true)));
        let second = restart(&first);
        (first, second, chart)
    }

    #[test]
    fn a_tab_never_saves_over_what_another_tab_saved_to_the_layout() {
        let (mut first, mut second, chart) = two_tabs();
        // Each tab hands its new drawing the next number it knows of: the same one.
        draw(&mut first, chart, 2);
        assert!(first.flush_autosave());
        draw_at(&mut second, chart, 2, 600);
        second.apply_drawing_commands(chart, vec![DrawingCommand::Add(rectangle(3, 900))]);

        assert!(second.flush_autosave());

        let stored = second.load_saved_views()[0].charts[0].drawings.clone();
        let mut ids: Vec<u64> = stored.all().map(Drawing::id).collect();
        ids.sort_unstable();
        assert_eq!(ids.len(), 4, "the first and the three new ones: {ids:?}");
        ids.dedup();
        assert_eq!(ids.len(), 4, "each under an id of its own: {ids:?}");
    }

    #[test]
    fn a_tab_shows_what_another_tab_saved_to_the_layout() {
        let (mut first, mut second, chart) = two_tabs();
        draw(&mut first, chart, 2);
        assert!(first.flush_autosave());

        second.follow_stored_layout();

        assert_eq!(live_ids(&second, chart), [1, 2]);
        assert!(!second.drawings_dirty());
    }

    #[test]
    fn undo_still_works_after_another_tab_saves_and_leaves_its_drawings() {
        let (mut first, mut second, chart) = two_tabs();
        draw(&mut second, chart, 2);
        draw_at(&mut first, chart, 3, 900);
        assert!(first.flush_autosave());
        second.follow_stored_layout();

        second.undo(&eframe::egui::Context::default());

        let mut ids = drawing_ids(&second, chart);
        ids.sort_unstable();
        assert_eq!(ids, [1, 3], "its own drawing went, the other tab's stayed");
    }

    #[test]
    fn a_tabs_own_save_is_not_a_change_to_merge_back() {
        let mut workspace = empty_workspace(8);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[]);
        assert!(workspace.save_named("Nico".to_owned(), Some(true)));
        // Prices as a pointer gives them: all of a double's digits.
        for step in 0..64u32 {
            let price = 48_123.456_789 + f64::from(step) * 0.000_137_913_7;
            let command = DrawingCommand::Add(rectangle_priced(u64::from(step) + 1, price));
            workspace.apply_drawing_commands(chart, vec![command]);
        }
        assert!(workspace.flush_autosave());

        workspace.follow_stored_layout();

        assert!(workspace.history.can_undo(), "the undo steps stay");
        assert!(!workspace.drawings_dirty());
    }

    #[test]
    fn showing_another_market_is_not_a_drawing_edit() {
        use crate::model::watchlist::WatchlistInstrument;
        let ctx = eframe::egui::Context::default();
        let mut workspace = empty_workspace(8);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1, 2]);
        assert!(workspace.save_named("Nico".to_owned(), Some(true)));
        assert!(!workspace.drawings_dirty());

        let other = WatchlistInstrument::from_market(DataSource::Binance, "ETHUSDT", "ETHUSDT");
        workspace.switch_chart(chart, &other, &ctx);
        assert!(!workspace.drawings_dirty(), "the sets moved, none changed");
        workspace.merge_stored_layout();
        assert!(!workspace.drawings_dirty());
        assert!(drawing_ids(&workspace, chart).is_empty());
    }

    #[test]
    fn a_drawing_another_mac_made_on_a_market_the_chart_is_not_showing_waits_for_it() {
        use crate::model::watchlist::WatchlistInstrument;
        let ctx = eframe::egui::Context::default();
        let mut workspace = empty_workspace(8);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        assert!(workspace.save_named("Nico".to_owned(), Some(true)));
        let other = WatchlistInstrument::from_market(DataSource::Binance, "ETHUSDT", "ETHUSDT");
        workspace.switch_chart(chart, &other, &ctx);

        // The other Mac drew 7 on ETHUSDT, the market this chart now shows, and 8 on BTCUSDT.
        let mut views = workspace.load_saved_views();
        let btc = InstrumentId::new(DataSource::Binance, "BTCUSDT").key();
        let eth = InstrumentId::new(DataSource::Binance, "ETHUSDT").key();
        views[0].charts[0]
            .drawings
            .put(&btc, vec![rectangle(1, 100), rectangle(8, 800)]);
        views[0].charts[0]
            .drawings
            .put(&eth, vec![rectangle(7, 700)]);
        workspace
            .store
            .lock()
            .unwrap()
            .replace_saved_views(&views)
            .unwrap();
        workspace.merge_stored_layout();

        assert_eq!(live_ids(&workspace, chart), [7]);
        workspace.switch_chart(
            chart,
            &WatchlistInstrument::from_market(DataSource::Binance, "BTCUSDT", "BTCUSDT"),
            &ctx,
        );
        assert_eq!(live_ids(&workspace, chart), [1, 8]);
    }

    #[test]
    fn a_drawing_made_here_and_one_that_arrived_for_another_market_never_share_an_id() {
        let mut workspace = empty_workspace(8);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[]);
        assert!(workspace.save_named("Nico".to_owned(), Some(true)));
        workspace.apply_drawing_commands(chart, vec![DrawingCommand::Add(rectangle(1, 100))]);

        // Meanwhile the other Mac drew its own number 1, on ETHUSDT.
        let mut views = workspace.load_saved_views();
        let eth = InstrumentId::new(DataSource::Binance, "ETHUSDT").key();
        views[0].charts[0]
            .drawings
            .put(&eth, vec![rectangle(1, 900)]);
        workspace
            .store
            .lock()
            .unwrap()
            .replace_saved_views(&views)
            .unwrap();
        workspace.merge_stored_layout();

        assert!(workspace.flush_autosave());
        let saved = workspace.load_saved_views();
        let drawings = &saved[0].charts[0].drawings;
        let mut ids: Vec<u64> = drawings.all().map(Drawing::stored_id).collect();
        ids.sort_unstable();
        assert_eq!(drawings.count(), 2, "both survive the write");
        ids.dedup();
        assert_eq!(ids.len(), 2, "and each has its own id: {ids:?}");
        assert!(workspace.chart_data(chart).unwrap().next_drawing_id > *ids.last().unwrap());
    }

    #[test]
    fn a_layout_nobody_changed_is_left_alone() {
        let mut workspace = empty_workspace(8);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1, 2]);
        assert!(workspace.save_named("Nico".to_owned(), Some(true)));
        workspace.apply_drawing_commands(chart, vec![DrawingCommand::Remove(1)]);
        workspace.merge_stored_layout();
        assert_eq!(
            live_ids(&workspace, chart),
            [2],
            "an unsynced local edit stays"
        );
        assert!(workspace.drawings_dirty());
    }

    #[test]
    fn drawing_edits_mark_the_layout_unsaved_until_they_are_saved_or_taken_back() {
        let mut workspace = empty_workspace(8);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        workspace.mark_clean();
        assert!(!workspace.drawings_dirty());

        let ctx = eframe::egui::Context::default();
        workspace.apply_drawing_commands(chart, vec![DrawingCommand::Add(rectangle(2, 500))]);
        assert!(workspace.is_dirty());
        assert!(!workspace.fingerprint_changed());
        workspace.undo(&ctx);
        assert!(!workspace.is_dirty(), "back to what is saved");
        workspace.redo(&ctx);
        assert!(workspace.is_dirty());
        workspace.mark_clean();
        assert!(!workspace.is_dirty(), "saving takes them in");

        workspace.undo(&ctx);
        assert!(workspace.is_dirty(), "undo changes drawings too");
    }

    #[test]
    fn a_command_that_changes_nothing_leaves_drawings_clean() {
        let mut workspace = empty_workspace(8);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        workspace.mark_clean();
        workspace.apply_drawing_commands(chart, vec![DrawingCommand::Remove(999)]);
        assert!(!workspace.drawings_dirty());
        workspace.apply_drawing_commands(chart, Vec::new());
        assert!(!workspace.drawings_dirty());
    }

    #[test]
    fn an_autosave_layout_writes_a_drawing_only_edit_and_a_manual_one_does_not() {
        let mut workspace = empty_workspace(8);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[]);
        assert!(workspace.save_named("Auto".to_owned(), Some(true)));
        assert!(workspace.autosave_enabled());
        workspace.apply_drawing_commands(chart, vec![DrawingCommand::Add(rectangle(1, 100))]);
        assert!(workspace.drawings_dirty());

        assert!(workspace.flush_autosave());
        let saved = workspace.load_saved_views();
        assert_eq!(saved.len(), 1);
        assert_eq!(
            saved[0].charts[0].drawings.count(),
            1,
            "the drawing reached the saved layout"
        );
        assert!(!workspace.drawings_dirty());

        // A layout with Autosave off writes nothing, and stays unsaved.
        let mut manual = empty_workspace(9);
        let chart = chart_with_drawings(&mut manual, "ETHUSDT", &[]);
        assert!(manual.save_named("Manual".to_owned(), Some(false)));
        manual.apply_drawing_commands(chart, vec![DrawingCommand::Add(rectangle(1, 100))]);
        assert!(manual.flush_autosave());
        assert_eq!(manual.load_saved_views()[0].charts[0].drawings.count(), 0);
        assert!(manual.is_dirty());
    }

    #[test]
    fn a_drawing_marks_a_manual_layout_unsaved_and_asks_before_another_opens() {
        let mut workspace = empty_workspace(8);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        assert!(workspace.save_named("Other".to_owned(), None));
        let other = workspace.layout.active_view_id.unwrap();
        assert!(workspace.save_named("Nico".to_owned(), None));
        assert!(!workspace.is_dirty());

        workspace.apply_drawing_commands(chart, vec![DrawingCommand::Add(rectangle(2, 500))]);
        assert!(workspace.is_dirty(), "the drawing is only in this tab");

        workspace.request_open_saved_view(other, &eframe::egui::Context::default());
        assert_eq!(
            workspace.layout.pending,
            Some(PendingLayout::Open(other)),
            "it asks first"
        );
        assert_eq!(live_ids(&workspace, chart), [1, 2], "nothing is dropped");
        assert!(
            restart(&workspace).is_dirty(),
            "still unsaved after a restart"
        );

        assert!(workspace.save_active(true));
        assert!(!workspace.is_dirty());
        assert_eq!(
            workspace.load_saved_views()[1].charts[0].drawings.count(),
            2
        );
    }

    #[test]
    fn indicators_and_scripts_mark_the_layout_unsaved_until_taken_back() {
        let mut workspace = empty_workspace(8);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[]);
        assert!(workspace.save_named("Nico".to_owned(), None));

        workspace.charts[0].indicators.show_ema = true;
        assert!(workspace.is_dirty(), "a built-in indicator was added");
        workspace.charts[0].indicators.show_ema = false;
        assert!(!workspace.is_dirty());

        let card = &mut workspace.charts[0].chart;
        let script = card.add_pine_instance(None, "Mine", "plot(close)");
        assert!(workspace.is_dirty(), "a script was added");
        assert!(workspace.save_active(true));

        let card = &mut workspace.charts[0].chart;
        card.set_pine_visible(script, false);
        assert!(workspace.is_dirty(), "its settings changed");
        assert!(
            restart(&workspace).is_dirty(),
            "still unsaved after a restart"
        );
        workspace.charts[0].chart.set_pine_visible(script, true);
        assert!(!workspace.is_dirty());

        workspace.charts[0].chart.remove_pine_instance(script);
        assert!(workspace.is_dirty(), "a script was removed");
        assert_eq!(live_ids(&workspace, chart), Vec::<u64>::new());
    }

    /// A base without them, taken as "no indicators", would match no chart that has any, and the
    /// tab would stay unsaved for good. What was saved is in the layout's row.
    #[test]
    fn a_base_stored_without_studies_takes_them_from_the_saved_layout() {
        use crate::model::chart::price_scale::PriceScaleMode;
        let mut workspace = empty_workspace(8);
        chart_with_drawings(&mut workspace, "BTCUSDT", &[]);
        workspace.charts[0].indicators.show_ema = true;
        let card = &mut workspace.charts[0].chart;
        card.add_pine_instance(None, "Mine", "plot(close)");
        assert!(workspace.save_named("Nico".to_owned(), None));
        let saved_mode = workspace.charts[0].scale_mode;

        workspace.charts[0].scale_mode = PriceScaleMode::Logarithmic;
        let mut restored = restart_from_a_base_without_studies(&workspace);
        assert!(restored.is_dirty());
        restored.charts[0].scale_mode = saved_mode;
        assert!(!restored.is_dirty(), "the only edit was taken back");

        // An indicator the older build changed without marking it is still not in the layout.
        workspace.charts[0].indicators.show_volume = true;
        let mut restored = restart_from_a_base_without_studies(&workspace);
        restored.charts[0].scale_mode = saved_mode;
        assert!(restored.is_dirty());
        restored.charts[0].indicators.show_volume = false;
        assert!(!restored.is_dirty());
    }

    #[test]
    fn folding_or_resizing_a_script_pane_is_not_an_edit() {
        let mut workspace = empty_workspace(8);
        chart_with_drawings(&mut workspace, "BTCUSDT", &[]);
        let card = &mut workspace.charts[0].chart;
        card.add_pine_instance(None, "Mine", "plot(close)");
        assert!(workspace.save_named("Nico".to_owned(), None));

        let card = &mut workspace.charts[0].chart;
        let mut instances = card.pine_instances().to_vec();
        instances[0].pane.collapsed = true;
        instances[0].pane.share = Some(0.3);
        card.set_pine_instances(instances);

        assert!(!workspace.is_dirty());
    }

    #[test]
    fn the_session_saves_every_drawing_and_restores_the_same_ones() {
        let mut workspace = empty_workspace(14);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1, 2, 3]);
        let mut locked = rectangle(2, 200);
        locked.set_locked(true);
        workspace.apply_drawing_commands(
            chart,
            vec![DrawingCommand::Replace {
                id: 2,
                drawing: locked,
            }],
        );
        let saved = workspace.persisted();
        let json = serde_json::to_string(&saved).unwrap();
        let reopened: PersistedWorkspace = serde_json::from_str(&json).unwrap();
        assert_eq!(reopened, saved);
        let market = workspace.charts[0].drawing_market();
        assert_eq!(reopened.charts[0].drawings.count(), 3);
        assert!(reopened.charts[0].drawings.get(&market)[1].locked());
    }

    #[test]
    fn watchlist_shows_detail_defaults_to_visible_for_old_tabs() {
        let workspace = empty_workspace(42);
        let row = r#"{"id":42,"timeframe":"Hour","watchlist_visible":true,"charts":[],"columns":[],"focused":null}"#;

        let restored = reopen(&workspace, row);

        assert!(restored.watchlist_pane.shows_detail());
        assert_eq!(restored.watchlist_pane.selected_list_id(), None);
        assert_eq!(restart(&restored).persisted(), restored.persisted());
    }

    #[test]
    fn watchlist_picks_persist_independently_across_restart_and_rename() {
        let mut first = empty_workspace(42);
        chart_with_drawings(&mut first, "BTCUSDT", &[]);
        assert!(first.save_named("Named".to_owned(), None));
        let saved_views = first.load_saved_views();
        let mut second = ChartWorkspace::empty(
            43,
            first.timeframe(),
            first.watchlist.clone(),
            first.quote_book.clone(),
            first.quote_coordinator.clone(),
            first.store.clone(),
        );
        first.watchlist_pane.set_visible(true);
        second.watchlist_pane.set_visible(false);
        let (first_id, second_id) = {
            let mut store = lock(&first.watchlist);
            let first_id = store.create_list("First", None).unwrap();
            let second_id = store.create_list("Second", None).unwrap();
            first.watchlist_pane.select_list(first_id);
            second.watchlist_pane.select_list(second_id);
            store.rename_list(first_id, "Renamed").unwrap();
            (first_id, second_id)
        };

        assert!(!first.is_dirty());
        assert_eq!(first.persisted().watchlist_selected_list, Some(first_id));
        assert_eq!(second.persisted().watchlist_selected_list, Some(second_id));
        let first = restart(&first);
        let second = restart(&second);

        assert_eq!(first.watchlist_pane.selected_list_id(), Some(first_id));
        assert_eq!(second.watchlist_pane.selected_list_id(), Some(second_id));
        assert!(first.watchlist_pane.is_visible());
        assert!(!second.watchlist_pane.is_visible());
        assert!(!first.is_dirty());
        assert_eq!(first.load_saved_views(), saved_views);
    }

    #[test]
    fn a_tab_whose_picked_watchlist_is_gone_shows_favorites_and_keeps_the_pick() {
        let mut workspace = empty_workspace(42);
        let (selected, favorites) = {
            let mut store = lock(&workspace.watchlist);
            let selected = store.create_list("Selected", None).unwrap();
            let favorites = store
                .lists()
                .iter()
                .find(|list| list.is_favorites)
                .unwrap()
                .id;
            workspace.watchlist_pane.select_list(selected);
            (selected, favorites)
        };
        let row = serde_json::to_string(&workspace.persisted()).unwrap();
        assert!(lock(&workspace.watchlist).delete_list(selected).unwrap());

        let restored = reopen(&workspace, &row);

        let store = lock(&restored.watchlist);
        let shown = restored.watchlist_pane.shown_list(store.lists());
        assert_eq!(shown.map(|list| list.id), Some(favorites));
        assert_eq!(restored.persisted().watchlist_selected_list, Some(selected));
    }

    #[test]
    fn the_news_panel_is_open_again_after_a_restart() {
        let mut workspace = empty_workspace(43);
        assert!(!restart(&workspace).persisted().news_visible);
        workspace.toggle_news_panel();
        assert!(restart(&workspace).persisted().news_visible);
    }

    #[test]
    fn watchlist_shows_detail_persists_across_restart() {
        for shows_detail in [true, false] {
            let mut workspace = empty_workspace(42);
            workspace.watchlist_pane.set_visible(true);
            workspace.watchlist_pane.set_shows_detail(shows_detail);
            workspace.watchlist_pane.set_shows_heatmap(!shows_detail);

            let restored = restart(&workspace);

            assert_eq!(restored.watchlist_pane.shows_detail(), shows_detail);
            assert_eq!(restored.watchlist_pane.shows_heatmap(), !shows_detail);
            assert!(restored.watchlist_pane.is_visible());
        }
    }

    #[test]
    fn opening_an_asset_on_an_empty_tab_loads_into_the_last_used_layout() {
        let ctx = egui::Context::default();
        let mut first_tab = empty_workspace(1);
        first_tab.shared_timeframe = Timeframe::HOUR_4;
        let btc = chart_with_drawings(&mut first_tab, "BTCUSDT", &[]);
        first_tab.charts[0].indicators.show_ema = true;
        assert!(first_tab.save_named("Older".to_owned(), None));
        let older_id = first_tab.layout.active_view_id.unwrap();

        // Save a second layout, then bump the first layout's last_opened_at_ms so it is newest.
        first_tab.shared_timeframe = Timeframe::MINUTE_15;
        first_tab.charts[0].indicators.show_ema = false;
        assert!(first_tab.save_named("Newer".to_owned(), Some(true)));
        let newer_id = first_tab.layout.active_view_id.unwrap();
        {
            let store = lock(&first_tab.store);
            let mut views = store.saved_views();
            for view in &mut views {
                if view.id == older_id {
                    view.last_opened_at_ms = Some(5_000);
                } else if view.id == newer_id {
                    view.last_opened_at_ms = Some(1_000);
                }
            }
            store.replace_saved_views(&views).unwrap();
        }

        // Open a fresh empty tab sharing the same store and pick SOLUSDT.
        let mut fresh = ChartWorkspace::empty(
            2,
            Timeframe::DAY_1,
            std::sync::Arc::clone(&first_tab.watchlist),
            first_tab.quote_book.clone(),
            first_tab.quote_coordinator.clone(),
            first_tab.store.clone(),
        );
        let outcome = fresh.add_chart_for(&InstrumentId::new(DataSource::Binance, "SOLUSDT"), &ctx);
        assert!(outcome.created);
        assert_eq!(fresh.layout.active_view_id, Some(older_id));
        assert_eq!(fresh.layout.active_view_name.as_deref(), Some("Older"));
        assert_eq!(fresh.shared_timeframe, Timeframe::HOUR_4);
        assert_eq!(fresh.charts.len(), 1);
        assert_eq!(fresh.charts[0].symbol, "SOLUSDT");
        assert!(fresh.charts[0].indicators.show_ema);
        assert!(
            !fresh.is_dirty(),
            "opening into the last layout starts clean"
        );
        // The stored layout keeps its saved symbol until the user edits and saves.
        let stored_older = first_tab
            .load_saved_views()
            .into_iter()
            .find(|view| view.id == older_id)
            .unwrap();
        assert_eq!(stored_older.charts[0].symbol, "BTCUSDT");
        assert_eq!(btc, 1);
    }

    #[test]
    fn opening_an_asset_falls_back_to_most_recently_created_when_none_was_opened() {
        let ctx = egui::Context::default();
        let mut tab = empty_workspace(1);
        chart_with_drawings(&mut tab, "BTCUSDT", &[]);
        tab.shared_timeframe = Timeframe::HOUR_1;
        assert!(tab.save_named("Imported A".to_owned(), None));
        let a_id = tab.layout.active_view_id.unwrap();
        tab.shared_timeframe = Timeframe::HOUR_4;
        assert!(tab.save_named("Imported B".to_owned(), None));
        let b_id = tab.layout.active_view_id.unwrap();
        {
            let store = lock(&tab.store);
            let mut views = store.saved_views();
            for view in &mut views {
                view.last_opened_at_ms = None;
                view.created_at_ms = if view.id == a_id { 100 } else { 200 };
            }
            store.replace_saved_views(&views).unwrap();
        }

        let mut fresh = ChartWorkspace::empty(
            2,
            Timeframe::DAY_1,
            std::sync::Arc::clone(&tab.watchlist),
            tab.quote_book.clone(),
            tab.quote_coordinator.clone(),
            tab.store.clone(),
        );
        fresh.add_chart_for(&InstrumentId::new(DataSource::Binance, "ETHUSDT"), &ctx);
        assert_eq!(fresh.layout.active_view_id, Some(b_id));
        assert_eq!(fresh.shared_timeframe, Timeframe::HOUR_4);
        assert_eq!(fresh.charts[0].symbol, "ETHUSDT");
    }

    #[test]
    fn opening_an_asset_into_a_linked_multi_chart_layout_updates_every_linked_pane() {
        let ctx = egui::Context::default();
        let mut tab = empty_workspace(1);
        chart_with_drawings(&mut tab, "BTCUSDT", &[]);
        chart_with_drawings(&mut tab, "ETHUSDT", &[]);
        tab.sync.symbol = true;
        assert!(tab.save_named("Multi".to_owned(), None));

        let mut fresh = ChartWorkspace::empty(
            2,
            Timeframe::DAY_1,
            std::sync::Arc::clone(&tab.watchlist),
            tab.quote_book.clone(),
            tab.quote_coordinator.clone(),
            tab.store.clone(),
        );
        fresh.add_chart_for(&InstrumentId::new(DataSource::Binance, "SOLUSDT"), &ctx);
        assert_eq!(fresh.charts.len(), 2);
        assert_eq!(fresh.charts[0].symbol, "SOLUSDT");
        assert_eq!(fresh.charts[1].symbol, "SOLUSDT");
        assert!(!fresh.is_dirty());
    }

    #[test]
    fn a_layout_saved_on_a_gauge_opens_with_the_indicators_that_wait() {
        use crate::model::watchlist::WatchlistInstrument;
        let ctx = egui::Context::default();
        let mut tab = empty_workspace(1);
        let chart = chart_with_drawings(&mut tab, "BTCUSDT", &[]);
        tab.charts[0].indicators.show_ema = true;
        tab.charts[0]
            .chart
            .add_pine_instance(None, "Mine", "plot(close)");
        let had = tab.charts[0].indicators;
        let gauge = WatchlistInstrument::from_market(
            DataSource::CoinMarketCap,
            "fear-greed",
            "Fear & Greed",
        );
        assert!(tab.switch_chart(chart, &gauge, &ctx));
        assert!(tab.save_named("Gauges".to_owned(), None));
        let view = tab.load_saved_views().remove(0);

        // Another tab of the same store, as a later launch is.
        let mut opened = empty_workspace(2);
        opened.store = tab.store.clone();
        opened.apply_saved_view(&view, &ctx);
        assert_eq!(opened.charts[0].source, DataSource::CoinMarketCap);
        assert!(opened.charts[0].chart.pine_instances().is_empty());
        assert!(!opened.is_dirty());
        let bitcoin = WatchlistInstrument::from_market(DataSource::Binance, "BTCUSDT", "BTCUSDT");
        assert!(opened.switch_chart(chart, &bitcoin, &ctx));
        assert_eq!(opened.charts[0].indicators, had);
        assert_eq!(opened.charts[0].chart.pine_instances().len(), 1);
    }

    #[test]
    fn opening_a_watchlist_item_in_a_new_tab_uses_the_last_layout() {
        let ctx = egui::Context::default();
        let mut tab = empty_workspace(1);
        tab.shared_timeframe = Timeframe::HOUR_4;
        chart_with_drawings(&mut tab, "BTCUSDT", &[]);
        tab.charts[0].indicators.show_ema = true;
        tab.charts[0]
            .chart
            .add_pine_instance(None, "My Script", "plot(close)");
        let obv = crate::model::pine::bundled::find("obv").expect("bundled");
        tab.charts[0].chart.add_pine_instance(
            Some(crate::model::pine::bundled::script_id(obv)),
            "OBV",
            "an older release's OBV",
        );
        assert!(tab.save_named("Swing".to_owned(), None));
        let swing_id = tab.layout.active_view_id.unwrap();

        let item = WatchlistInstrument::from_market(DataSource::Binance, "SOLUSDT", "SOLUSDT");
        let opened = ChartWorkspace::new_for_watchlist(
            2,
            &item,
            std::sync::Arc::clone(&tab.watchlist),
            tab.quote_book.clone(),
            tab.quote_coordinator.clone(),
            tab.store.clone(),
            &ctx,
        );
        assert_eq!(opened.layout.active_view_id, Some(swing_id));
        assert_eq!(opened.shared_timeframe, Timeframe::HOUR_4);
        assert_eq!(opened.charts.len(), 1);
        assert_eq!(opened.charts[0].symbol, "SOLUSDT");
        assert!(opened.charts[0].indicators.show_ema);
        let scripts = opened.charts[0].chart.pine_instances();
        assert_eq!(scripts.len(), 2);
        assert_eq!(
            scripts[1].source.as_ref(),
            obv.source,
            "the app's, not the copy"
        );
        assert!(!opened.is_dirty());
    }

    #[test]
    fn new_layout_resets_to_an_unnamed_clean_chart_on_the_focused_market() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(8);
        workspace.shared_timeframe = Timeframe::HOUR_4;
        let btc = chart_with_drawings(&mut workspace, "BTCUSDT", &[]);
        let eth = chart_with_drawings(&mut workspace, "ETHUSDT", &[]);
        workspace.charts[0].indicators.show_ema = true;
        workspace.focused = Some(eth);
        assert!(workspace.save_named("Busy".to_owned(), None));
        assert_eq!(btc, 1);

        workspace.request_new_layout(&ctx);
        assert_eq!(workspace.layout.active_view_id, None);
        assert_eq!(workspace.layout.active_view_name, None);
        assert_eq!(workspace.shared_timeframe, Timeframe::DAY_1);
        assert_eq!(workspace.charts.len(), 1);
        assert_eq!(workspace.charts[0].symbol, "ETHUSDT");
        assert!(!workspace.charts[0].indicators.show_ema);
        assert!(!workspace.is_dirty());
    }

    #[test]
    fn new_layout_asks_before_discarding_unsaved_changes() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(8);
        chart_with_drawings(&mut workspace, "BTCUSDT", &[]);
        assert!(workspace.save_named("Manual".to_owned(), None));
        workspace.charts[0].indicators.show_ema = true;
        assert!(workspace.is_dirty());

        workspace.request_new_layout(&ctx);
        assert_eq!(workspace.layout.pending, Some(PendingLayout::New));
        assert!(workspace.layout.active_view_id.is_some());
    }

    #[test]
    fn new_layout_with_no_focused_market_keeps_the_next_asset_unnamed() {
        let ctx = egui::Context::default();
        let mut saved = empty_workspace(1);
        saved.shared_timeframe = Timeframe::HOUR_4;
        chart_with_drawings(&mut saved, "BTCUSDT", &[]);
        saved.charts[0].indicators.show_ema = true;
        assert!(saved.save_named("Swing".to_owned(), None));

        // On an empty tab (no focused market), choosing New layout opts out of the last layout
        // so the next picked asset starts in a clean unnamed workspace instead of reloading Swing.
        let mut fresh = ChartWorkspace::empty(
            2,
            Timeframe::DAY_1,
            std::sync::Arc::clone(&saved.watchlist),
            saved.quote_book.clone(),
            saved.quote_coordinator.clone(),
            saved.store.clone(),
        );
        fresh.request_new_layout(&ctx);
        fresh.add_chart_for(&InstrumentId::new(DataSource::Binance, "SOLUSDT"), &ctx);
        assert_eq!(fresh.layout.active_view_id, None);
        assert_eq!(fresh.layout.active_view_name, None);
        assert_eq!(fresh.shared_timeframe, Timeframe::DAY_1);
        assert_eq!(fresh.charts.len(), 1);
        assert_eq!(fresh.charts[0].symbol, "SOLUSDT");
        assert!(!fresh.charts[0].indicators.show_ema);
    }

    #[test]
    fn new_layout_choice_on_an_empty_tab_survives_a_restart() {
        let ctx = egui::Context::default();
        let mut saved = empty_workspace(1);
        saved.shared_timeframe = Timeframe::HOUR_4;
        chart_with_drawings(&mut saved, "BTCUSDT", &[]);
        saved.charts[0].indicators.show_ema = true;
        assert!(saved.save_named("Swing".to_owned(), None));

        let mut fresh = ChartWorkspace::empty(
            2,
            Timeframe::DAY_1,
            std::sync::Arc::clone(&saved.watchlist),
            saved.quote_book.clone(),
            saved.quote_coordinator.clone(),
            saved.store.clone(),
        );
        fresh.request_new_layout(&ctx);
        let mut restored = restart(&fresh);
        restored.add_chart_for(&InstrumentId::new(DataSource::Binance, "SOLUSDT"), &ctx);
        assert_eq!(restored.layout.active_view_id, None);
        assert_eq!(restored.shared_timeframe, Timeframe::DAY_1);
        assert_eq!(restored.charts.len(), 1);
        assert_eq!(restored.charts[0].symbol, "SOLUSDT");
        assert!(!restored.charts[0].indicators.show_ema);
    }

    #[test]
    fn adding_a_chart_to_a_linked_workspace_leaves_existing_panes_alone() {
        use degenview_market::venue::search::SearchResult;
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(1);
        workspace.add_chart_with_symbol("BTCUSDT", DataSource::Binance, &ctx);
        workspace.add_chart_with_symbol("BTCUSDT", DataSource::Binance, &ctx);
        workspace.sync.symbol = true;
        assert!(workspace.save_named("Linked".to_owned(), None));

        workspace.add_from_search(
            &SearchResult::new(DataSource::Binance, "ETHUSDT", "ETHUSDT"),
            &ctx,
        );
        let symbols: Vec<&str> = workspace.charts.iter().map(|c| c.symbol.as_str()).collect();
        assert_eq!(symbols, ["BTCUSDT", "BTCUSDT", "ETHUSDT"]);

        let sol = WatchlistInstrument::from_market(DataSource::Binance, "SOLUSDT", "SOLUSDT");
        workspace.add_chart_from_instrument(&sol, &ctx);
        let symbols: Vec<&str> = workspace.charts.iter().map(|c| c.symbol.as_str()).collect();
        assert_eq!(symbols, ["BTCUSDT", "BTCUSDT", "ETHUSDT", "SOLUSDT"]);
    }

    #[test]
    fn opening_a_coinmarketcap_gauge_on_an_empty_tab_keeps_linked_price_panes() {
        let ctx = egui::Context::default();
        let mut tab = empty_workspace(1);
        chart_with_drawings(&mut tab, "BTCUSDT", &[]);
        chart_with_drawings(&mut tab, "ETHUSDT", &[]);
        tab.sync.symbol = true;
        assert!(tab.save_named("Linked".to_owned(), None));

        let mut fresh = ChartWorkspace::empty(
            2,
            Timeframe::DAY_1,
            std::sync::Arc::clone(&tab.watchlist),
            tab.quote_book.clone(),
            tab.quote_coordinator.clone(),
            tab.store.clone(),
        );
        let gauge = InstrumentId::new(DataSource::CoinMarketCap, "fear-greed");
        let outcome = fresh.add_chart_for(&gauge, &ctx);
        assert!(outcome.created);
        assert_eq!(fresh.charts.len(), 3);
        assert_eq!(fresh.charts[0].symbol, "BTCUSDT");
        assert_eq!(fresh.charts[1].symbol, "ETHUSDT");
        assert_eq!(fresh.charts[2].source, DataSource::CoinMarketCap);
        assert_eq!(fresh.charts[2].symbol, "fear-greed");
        assert_eq!(fresh.focused, Some(outcome.chart_id));
        assert!(!fresh.is_dirty());
    }
}

#[cfg(test)]
mod timeframe_fuzz;
