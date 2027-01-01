//! The workspace toolbar and what its buttons ask for.

use super::alerts::AlertRequest;
use super::chart::Chart;
use super::{ChartWorkspace, WorkspaceAction};
use crate::host::snapshot::Hosting;
use crate::host::tradingview::Start;
use crate::i18n::tr;
use crate::model::ChartType;
use crate::store::timeframe_picker::TimeframeEdit;
use crate::ui::chart::settings::ChartSettingsState;
use crate::ui::kit::timeframe_picker::TimeframePickerInput;
use crate::ui::workspace::grid::menu::{GridMenu, Linking};
use crate::ui::workspace::layout_menu::{self, AutosaveState, LayoutMenu};
use crate::ui::workspace::layout_prompts::NamePrompt;
use crate::ui::workspace::snapshot_menu::{self, SnapshotMenu};
use crate::ui::workspace::toolbar::{
    self, HistoryState, PanelsState, ReplayState, ToolbarAction, ToolbarChart, ToolbarInput,
};
use degenview_market_core::{DataSource, InstrumentId, Listing};
use eframe::egui;

impl ChartWorkspace {
    /// Draws the toolbar and the layout sheets, applies what was asked for and returns what only
    /// the app can do.
    pub(super) fn show_toolbar(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
    ) -> Vec<WorkspaceAction> {
        let index = self.layout_index();
        let active = self.layout.active_view_id();
        let dirty = self.is_dirty();
        let autosave_on = active.is_some_and(|id| index.autosave.contains(&id));
        self.follow_stored_layout();
        self.follow_shared_drawings();
        self.tick_autosave(ctx, dirty, autosave_on);
        let failed = self.layout.autosave_failed();
        let layout = LayoutMenu {
            name: self.layout.active_view_name().unwrap_or(tr!("Unnamed")),
            // Autosave keeps a layout clean in the user's eyes: "(unsaved)" only shows while
            // nothing is going to save it.
            unsaved: dirty && (!autosave_on || failed),
            autosave: AutosaveState {
                available: active.is_some(),
                on: autosave_on,
                failed,
            },
            layouts: &index.layouts,
            active,
        };
        let asked = self.draw_toolbar(ui, layout);
        let mut actions = Vec::new();
        for action in asked {
            actions.extend(self.apply_toolbar_action(action, autosave_on, ctx));
        }
        self.show_layout_sheets(ctx);
        actions
    }

    /// Draws the bar for the tab as it is now, with the open layout as `layout` says.
    fn draw_toolbar(&self, ui: &mut egui::Ui, layout: LayoutMenu) -> Vec<ToolbarAction> {
        let focused = self.focused_market_chart();
        let symbol = focused.map(Chart::display_title);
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
        let hosting_note = match self.snapshot_hosting() {
            Hosting::Ready(_) => None,
            Hosting::Unavailable(reason) => Some(reason),
        };
        let snapshot_shortcut =
            |action| crate::ui::shortcut::snapshot(action).map(|shortcut| shortcut.label());
        let input = ToolbarInput {
            symbol: symbol.as_deref(),
            chart: focused.map(|chart| ToolbarChart {
                id: chart.id,
                chart_type: chart.chart.effective_chart_type(chart.source),
                source: chart.source,
                has_volume: chart.chart.has_volume(chart.source),
                chart_types: !chart.source.is_line_chart(),
                settings: chart.source != DataSource::CoinMarketCap,
                compare: self.can_compare(chart.id),
                indicators: chart.takes_indicators(),
            }),
            timeframe: TimeframePickerInput {
                current: self.timeframe(),
                pinned: &pinned,
                hidden: &hidden,
                favorites: &favorites,
                sources: &sources,
            },
            can_pick_timeframe: self.can_pick_timeframe(),
            replay: ReplayState {
                open: self.replay.is_bar_visible(),
                available: self
                    .charts
                    .iter()
                    .any(|chart| chart.is_market() && chart.source != DataSource::CoinMarketCap),
            },
            history: HistoryState {
                can_undo: self.history.can_undo(),
                can_redo: self.history.can_redo(),
            },
            layout,
            grid: self.grid_menu(),
            snapshot: SnapshotMenu {
                busy: self.snapshot_busy(),
                working: self.snapshot_working(),
                hosting_unavailable: hosting_note.as_deref(),
                shortcut: &snapshot_shortcut,
            },
            panels: self.panels_state(),
        };
        toolbar::show(ui, &input)
    }

    /// The chart grid menu; `None` on a tab with no chart to arrange.
    fn grid_menu(&self) -> Option<GridMenu> {
        (!self.charts.is_empty()).then(|| GridMenu {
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
        })
    }

    fn panels_state(&self) -> PanelsState {
        let object_tree = self.object_tree_open();
        PanelsState {
            doji: self
                .doji
                .as_ref()
                .and_then(|doji| doji.lock().ok())
                .is_some_and(|doji| doji.is_open()),
            market_flow: self.market_flow.is_visible(),
            news: self.news_panel.is_some(),
            object_tree,
            can_list_objects: object_tree || self.object_tree_target().is_some(),
            watchlist: self.watchlist_pane.is_visible(),
        }
    }

    /// Does what a button or a menu row of the toolbar asks for, or returns it when only the app
    /// can. `autosave_on` is what the layout menu showed.
    fn apply_toolbar_action(
        &mut self,
        action: ToolbarAction,
        autosave_on: bool,
        ctx: &egui::Context,
    ) -> Option<WorkspaceAction> {
        match action {
            ToolbarAction::SetTimeframe(timeframe) => self.pick_timeframe(timeframe, ctx),
            ToolbarAction::KeepAndSetTimeframe(timeframe) => {
                self.edit_timeframes(TimeframeEdit::Keep(timeframe));
                self.pick_timeframe(timeframe, ctx);
            }
            ToolbarAction::EditTimeframes(edit) => self.edit_timeframes(edit),
            ToolbarAction::OpenSymbolSearch => self.open_symbol_picker(),
            ToolbarAction::CompareSymbol => self.open_compare_picker(),
            ToolbarAction::SetChartType(chart_type) => {
                self.set_focused_chart_type(chart_type);
            }
            ToolbarAction::ApplyPreset(preset) => self.pick_preset(preset, ctx),
            ToolbarAction::SetSync(sync) => self.set_sync(sync, ctx),
            ToolbarAction::Layout(pick) => self.apply_layout_pick(pick, autosave_on, ctx),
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
            ToolbarAction::OpenPortfolio => return Some(WorkspaceAction::OpenPortfolio),
            ToolbarAction::OpenPineStudio => return Some(WorkspaceAction::OpenPineScripts),
            ToolbarAction::OpenIndicators => self.indicator_picker.open(),
            ToolbarAction::OpenChartSettings => self.open_focused_chart_settings(),
            ToolbarAction::ToggleReplay => self.toggle_replay(),
            ToolbarAction::CreateAlert => self.create_alert_for_focused_chart(),
            ToolbarAction::Snapshot(pick) => self.apply_snapshot_pick(pick, ctx),
            ToolbarAction::Undo => self.undo(ctx),
            ToolbarAction::Redo => self.redo(ctx),
        }
        None
    }

    fn apply_layout_pick(
        &mut self,
        pick: layout_menu::Pick,
        autosave_on: bool,
        ctx: &egui::Context,
    ) {
        use layout_menu::Pick;
        match pick {
            Pick::Save => self.request_save(ctx),
            Pick::ToggleAutosave => self.set_autosave(!autosave_on),
            Pick::New => self.request_new_layout(ctx),
            Pick::Copy => self.open_name_prompt(NamePrompt::Copy, ctx),
            Pick::Rename => self.open_name_prompt(NamePrompt::Rename, ctx),
            Pick::ImportTradingView => self.open_tradingview_import(Start::Welcome, ctx),
            Pick::Open(id) => self.request_open_saved_view(id, ctx),
            Pick::Delete(id) => self.delete_saved_view(id),
        }
    }

    fn apply_snapshot_pick(&mut self, pick: snapshot_menu::Pick, ctx: &egui::Context) {
        use snapshot_menu::Pick;
        match pick {
            Pick::Take(action) => {
                if let Some(chart_id) = self.focused_market_chart().map(|chart| chart.id) {
                    self.begin_snapshot(ctx, chart_id, action);
                }
            }
            Pick::SelectPortion => self.begin_portion_selection(),
            Pick::Configure => self.snapshot.settings_requested = true,
        }
    }

    /// Keeps a custom timeframe among the picker's chips (a preset or a pinned one changes
    /// nothing). A preference: a write that fails leaves the picker's lists as they were.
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
