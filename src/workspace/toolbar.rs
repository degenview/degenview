//! The workspace toolbar and what its buttons ask for.

use super::alerts::AlertRequest;
use super::chart::Chart;
use super::{ChartWorkspace, WorkspaceAction};
use crate::host::tradingview::Start;
use crate::i18n::tr;
use crate::model::ChartType;
use crate::store::timeframe_picker::TimeframeEdit;
use crate::ui::chart::settings::ChartSettingsState;
use crate::ui::workspace::grid::menu::{GridMenu, Linking};
use crate::ui::workspace::layout_prompts::NamePrompt;
use crate::ui::workspace::toolbar::{self, ToolbarAction};
use degenview_market_core::{DataSource, InstrumentId, Listing};
use eframe::egui;

impl ChartWorkspace {
    pub(super) fn show_toolbar(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
    ) -> Vec<WorkspaceAction> {
        let mut actions = Vec::new();
        let active_view_id = self.layout.active_view_id();
        let layout_index = self.layout_index();
        let mut save_clicked = false;
        let mut new_clicked = false;
        let mut copy_clicked = false;
        let mut rename_clicked = false;
        let mut autosave_toggled = false;
        let mut open_id: Option<u64> = None;
        let mut delete_id: Option<u64> = None;
        let layouts = &layout_index.layouts;
        let dirty = self.is_dirty();
        let autosave_on = active_view_id.is_some_and(|id| layout_index.autosave.contains(&id));
        self.follow_stored_layout();
        self.follow_shared_drawings();
        self.tick_autosave(ctx, dirty, autosave_on);
        let symbol = self
            .focused_market_chart()
            .map(super::chart::Chart::display_title);
        let hosting_note = match self.snapshot_hosting() {
            crate::host::snapshot::Hosting::Ready(_) => None,
            crate::host::snapshot::Hosting::Unavailable(reason) => Some(reason),
        };
        let snapshot_shortcut =
            |action| crate::ui::shortcut::snapshot(action).map(|shortcut| shortcut.label());
        let (pinned, hidden, favorites) = self
            .store
            .lock()
            .map(|store| {
                (
                    store.pinned_timeframes_cached(),
                    store.hidden_timeframes_cached(),
                    store.favorite_timeframes_cached(),
                )
            })
            .unwrap_or_default();
        let sources: Vec<Listing> = self
            .charts_a_pick_reaches()
            .map(|chart| InstrumentId::new(chart.source, chart.symbol.as_str()).listing())
            .collect();
        let input = toolbar::ToolbarInput {
            timeframe: self.timeframe(),
            can_pick_timeframe: self.can_pick_timeframe(),
            pinned: &pinned,
            hidden: &hidden,
            favorites: &favorites,
            sources: &sources,
            layout_name: self.layout.active_view_name().unwrap_or(tr!("Unnamed")),
            // Autosave keeps a layout clean in the user's eyes: "(unsaved)" only shows while
            // nothing is going to save it.
            unsaved: dirty && !(autosave_on && !self.layout.autosave_failed()),
            autosave: toolbar::AutosaveState {
                available: active_view_id.is_some(),
                on: autosave_on,
                failed: self.layout.autosave_failed(),
            },
            layouts,
            active_layout: active_view_id,
            watchlist_visible: self.watchlist_pane.is_visible(),
            market_flow_visible: self.market_flow.is_visible(),
            news_visible: self.news_panel.is_some(),
            doji_visible: self
                .doji
                .as_ref()
                .and_then(|doji| doji.lock().ok())
                .is_some_and(|doji| doji.is_open()),
            object_tree_visible: self.object_tree_open(),
            can_list_objects: self.object_tree_open() || self.object_tree_target().is_some(),
            symbol: symbol.as_deref(),
            chart: self
                .focused_market_chart()
                .map(|chart| toolbar::ToolbarChart {
                    id: chart.id,
                    chart_type: chart.chart.effective_chart_type(chart.source),
                    source: chart.source,
                    has_volume: chart.chart.has_volume(chart.source),
                    chart_types: !chart.source.is_line_chart(),
                    settings: chart.source != DataSource::CoinMarketCap,
                    compare: self.can_compare(chart.id),
                    indicators: chart.takes_indicators(),
                }),
            can_undo: self.history.can_undo(),
            can_redo: self.history.can_redo(),
            replay_open: self.replay.is_bar_visible(),
            can_replay: self
                .charts
                .iter()
                .any(|chart| chart.is_market() && chart.source != DataSource::CoinMarketCap),
            grid: (!self.charts.is_empty()).then(|| GridMenu {
                current: self.current_preset(),
                most: self.most_preset_charts(),
                link: (self.market_charts() > 1).then(|| Linking {
                    sync: self.sync,
                    excluded: self
                        .charts
                        .iter()
                        .filter(|chart| {
                            chart.is_market() && !chart.chart.takes_part_in_sync(chart.source)
                        })
                        .map(Chart::display_title)
                        .collect(),
                }),
            }),
            snapshot: crate::ui::workspace::snapshot_menu::SnapshotMenu {
                busy: self.snapshot_busy(),
                working: self.snapshot_working(),
                hosting_unavailable: hosting_note.as_deref(),
                shortcut: &snapshot_shortcut,
            },
            indicator_picker: &self.indicator_picker,
        };
        for action in toolbar::show(ui, &input) {
            match action {
                ToolbarAction::SetTimeframe(timeframe) => self.pick_timeframe(timeframe, ctx),
                ToolbarAction::KeepAndSetTimeframe(timeframe) => {
                    self.edit_timeframes(TimeframeEdit::Keep(timeframe));
                    self.pick_timeframe(timeframe, ctx);
                }
                ToolbarAction::EditTimeframes(edit) => self.edit_timeframes(edit),
                ToolbarAction::OpenSymbolSearch => self.open_symbol_picker(),
                ToolbarAction::SaveLayout => save_clicked = true,
                ToolbarAction::NewLayout => new_clicked = true,
                ToolbarAction::CopyLayout => copy_clicked = true,
                ToolbarAction::RenameLayout => rename_clicked = true,
                ToolbarAction::ToggleAutosave => autosave_toggled = true,
                ToolbarAction::OpenLayout(id) => open_id = Some(id),
                ToolbarAction::ImportTradingView => {
                    self.open_tradingview_import(Start::Welcome, ctx)
                }
                ToolbarAction::DeleteLayout(id) => delete_id = Some(id),
                ToolbarAction::ToggleWatchlist => {
                    self.watchlist_pane.toggle();
                }
                ToolbarAction::ToggleMarketFlow => self.market_flow.toggle(),
                ToolbarAction::ToggleNews => self.toggle_news_panel(),
                ToolbarAction::ToggleDoji => {
                    if let Some(mut doji) = self.doji.as_ref().and_then(|doji| doji.lock().ok()) {
                        doji.toggle();
                    }
                }
                ToolbarAction::ToggleObjectTree => self.toggle_object_tree(),
                ToolbarAction::OpenPortfolio => actions.push(WorkspaceAction::OpenPortfolio),
                ToolbarAction::OpenPineStudio => {
                    actions.push(WorkspaceAction::OpenPineScripts);
                }
                ToolbarAction::SetChartType(chart_type) => {
                    self.set_focused_chart_type(chart_type);
                }
                ToolbarAction::ApplyPreset(preset) => self.pick_preset(preset, ctx),
                ToolbarAction::SetSync(sync) => self.set_sync(sync, ctx),
                ToolbarAction::OpenChartSettings => self.open_focused_chart_settings(),
                ToolbarAction::ToggleReplay => self.toggle_replay(),
                ToolbarAction::CreateAlert => self.create_alert_for_focused_chart(),
                ToolbarAction::Snapshot(action) => {
                    if let Some(chart_id) = self.focused_market_chart().map(|chart| chart.id) {
                        self.begin_snapshot(ctx, chart_id, action);
                    }
                }
                ToolbarAction::SelectPortion => self.begin_portion_selection(),
                ToolbarAction::SnapshotSettings => self.snapshot.settings_requested = true,
                ToolbarAction::Undo => self.undo(ctx),
                ToolbarAction::Redo => self.redo(ctx),
                ToolbarAction::OpenIndicators => self.indicator_picker.open(),
                ToolbarAction::ApplyFavoriteIndicator(index) => {
                    if let Some(chart_id) = self.focused_market_chart().map(|chart| chart.id) {
                        let target = self.indicator_target();
                        let scripts = crate::ui::pine::script_catalog::scripts(ctx);
                        let entries = crate::model::indicators::catalog::all(&scripts[..]);
                        if let Some(entry) =
                            self.indicator_picker.favorite_entries(&entries).get(index)
                        {
                            let availability = crate::ui::chart::indicator_host::availability(
                                entry,
                                target.as_ref(),
                            );
                            if let Some(action) =
                                crate::ui::chart::indicator_host::action_for(entry, availability)
                            {
                                self.apply_indicator_action(chart_id, &action);
                            }
                        }
                    }
                }
                ToolbarAction::CompareSymbol => self.open_compare_picker(),
            }
        }

        if save_clicked {
            self.request_save(ctx);
        }
        if autosave_toggled {
            self.set_autosave(!autosave_on);
        }
        if new_clicked {
            self.request_new_layout(ctx);
        }
        if copy_clicked {
            self.open_name_prompt(NamePrompt::Copy, ctx);
        }
        if rename_clicked {
            self.open_name_prompt(NamePrompt::Rename, ctx);
        }
        if let Some(id) = open_id {
            self.request_open_saved_view(id, ctx);
        }
        if let Some(id) = delete_id {
            self.delete_saved_view(id);
        }
        self.show_layout_sheets(ctx);
        actions
    }

    /// Keeps a custom timeframe among the picker's chips (a preset or a pinned one changes
    /// nothing). A preference: a write that fails leaves the chip out.
    /// A preference: a write that fails leaves the picker's lists as they were.
    pub(super) fn edit_timeframes(&self, edit: TimeframeEdit) {
        if let Ok(store) = self.store.lock() {
            let _ = store.edit_timeframes(edit);
        }
    }

    /// Gives the focused market chart `chart_type`, and no other chart. A type its market cannot
    /// draw is refused (the menu greys those rows), as is a tab with no focused market chart.
    pub(super) fn set_focused_chart_type(&mut self, chart_type: ChartType) -> bool {
        let Some(chart_id) = self.focused_market_chart().map(|chart| chart.id) else {
            return false;
        };
        matches!(self.set_chart_type_for_mcp(chart_id, chart_type), Ok(true))
    }

    /// Starts a price alert on the focused market chart's market, as the card's bell used to. A
    /// market with no price feed (a CoinMarketCap gauge) is refused.
    pub(super) fn create_alert_for_focused_chart(&mut self) {
        if let Some(chart) = self.focused_market_chart()
            && crate::ui::supports_alerts(chart.source)
        {
            self.alerts
                .request(AlertRequest::market(Self::alert_asset(chart)));
        }
    }

    /// Opens the settings sheet of the focused market chart, as the header's title does.
    pub(super) fn open_focused_chart_settings(&mut self) {
        if let Some(chart_id) = self.focused_market_chart().map(|chart| chart.id) {
            self.settings_state = ChartSettingsState::default();
            self.settings_chart = Some(chart_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{chart_with_drawings, empty_workspace};
    use crate::model::ChartType;

    #[test]
    fn the_toolbar_chart_type_changes_the_focused_chart_alone() {
        let mut workspace = empty_workspace(1);
        let first = chart_with_drawings(&mut workspace, "BTCUSDT", &[]);
        let second = chart_with_drawings(&mut workspace, "ETHUSDT", &[]);
        let type_of = |workspace: &super::ChartWorkspace, id: u64| {
            let chart = workspace
                .charts
                .iter()
                .find(|chart| chart.id == id)
                .unwrap();
            chart.chart.effective_chart_type(chart.source)
        };
        workspace.focused = Some(second);
        assert!(workspace.set_focused_chart_type(ChartType::HeikinAshi));
        assert_eq!(type_of(&workspace, second), ChartType::HeikinAshi);
        assert_eq!(type_of(&workspace, first), ChartType::Candles);
        // The same type again changes nothing.
        assert!(!workspace.set_focused_chart_type(ChartType::HeikinAshi));
    }

    #[test]
    fn the_picker_edits_the_shared_lists() {
        use crate::store::timeframe_picker::TimeframeEdit;
        use degenview_market_core::{TimeUnit, Timeframe};
        let workspace = empty_workspace(1);
        let custom = Timeframe::new(22, TimeUnit::Minute).unwrap();
        workspace.edit_timeframes(TimeframeEdit::ToggleFavorite(custom));
        workspace.edit_timeframes(TimeframeEdit::Remove(Timeframe::HOUR_4));
        let store = workspace.store.lock().unwrap();
        assert_eq!(*store.pinned_timeframes_cached(), [custom]);
        assert_eq!(*store.favorite_timeframes_cached(), [custom]);
        assert_eq!(*store.hidden_timeframes_cached(), [Timeframe::HOUR_4]);
    }

    #[test]
    fn the_toolbar_acts_on_nothing_without_a_focused_market_chart() {
        let mut workspace = empty_workspace(1);
        assert!(!workspace.set_focused_chart_type(ChartType::Line));
        workspace.open_focused_chart_settings();
        assert_eq!(workspace.settings_chart, None);
    }

    #[test]
    fn the_toolbar_settings_button_opens_the_focused_charts_sheet() {
        let mut workspace = empty_workspace(1);
        let first = chart_with_drawings(&mut workspace, "BTCUSDT", &[]);
        let second = chart_with_drawings(&mut workspace, "ETHUSDT", &[]);
        workspace.focused = Some(first);
        workspace.open_focused_chart_settings();
        assert_eq!(workspace.settings_chart, Some(first));
        workspace.focused = Some(second);
        workspace.open_focused_chart_settings();
        assert_eq!(workspace.settings_chart, Some(second));
    }

    #[test]
    fn the_toolbar_alert_starts_an_alert_on_the_focused_market() {
        let mut workspace = empty_workspace(1);
        workspace.create_alert_for_focused_chart();
        assert!(
            workspace.alerts.take_request().is_none(),
            "no chart, no alert"
        );
        let first = chart_with_drawings(&mut workspace, "BTCUSDT", &[]);
        let second = chart_with_drawings(&mut workspace, "ETHUSDT", &[]);
        workspace.focused = Some(first);
        workspace.create_alert_for_focused_chart();
        let request = workspace.alerts.take_request().expect("a request");
        assert_eq!(request.asset.instrument.symbol, "BTCUSDT");
        workspace.focused = Some(second);
        workspace.create_alert_for_focused_chart();
        let request = workspace.alerts.take_request().expect("a request");
        assert_eq!(request.asset.instrument.symbol, "ETHUSDT");
    }
}
