//! What the cards ask for while they are drawn, and the order it is done in once all of them are.
//! Drawing a card changes that chart and what carries navigation between charts
//! ([`super::navigation`]), nothing else of the workspace.

use super::drag::Dropped;
use super::drawings::DrawingRequests;
use super::navigation::Navigated;
use super::picks::Picked;
use super::pointer::PointerNotes;
use super::trading::TradeRequests;
use super::watchlists::{ListRequests, Lists};
use crate::host::paper::PaperHost;
use crate::ui::chart::indicator_action;
use crate::ui::chart::settings::ChartSettingsState;
use crate::ui::{ChartCardAction, ErrorAction};
use crate::workspace::ChartWorkspace;
use eframe::egui;

/// What a card asked to have done to its chart.
pub(super) enum ChartCommand {
    Focus(u64),
    Settings(u64),
    Remove(u64),
    Indicator(u64, indicator_action::Action),
    /// A button of a chart's error card.
    Recover(u64, ErrorAction),
}

#[derive(Default)]
pub(super) struct CardRequests {
    pub(super) navigated: Navigated,
    pub(super) lists: ListRequests,
    /// Done in the order they were asked for.
    pub(super) commands: Vec<ChartCommand>,
    pub(super) pointer: PointerNotes,
    pub(super) picked: Picked,
    pub(super) drawings: DrawingRequests,
    /// A click on an empty part of a plot lets go of the selected indicator.
    pub(super) deselect_indicator: bool,
    pub(super) trades: TradeRequests,
    /// The chart whose card was pressed: its plot, axes, panes or header.
    pub(super) pressed: Option<u64>,
}

impl CardRequests {
    /// Takes what the header of chart `chart_id` asked for.
    pub(super) fn collect(&mut self, chart_id: u64, action: &ChartCardAction) {
        let asked = [
            (action.focus_requested, ChartCommand::Focus(chart_id)),
            (action.remove_requested, ChartCommand::Remove(chart_id)),
            (action.settings_requested, ChartCommand::Settings(chart_id)),
        ];
        self.commands.extend(
            asked
                .into_iter()
                .filter(|(asked, _)| *asked)
                .map(|(_, command)| command),
        );
        self.lists.collect(chart_id, action);
    }
}

impl ChartWorkspace {
    /// Does what the cards asked for. The order is behaviour: the chart clicked is the focused one
    /// before its menu opens or its order starts; a drawing is stored before it is selected and
    /// its tool put down; and a drawing's menu acts on the selection its click made.
    pub(super) fn apply_requests(
        &mut self,
        ctx: &egui::Context,
        requests: CardRequests,
        dropped: Option<Dropped>,
        lists: &Lists,
        paper_host: &mut PaperHost,
    ) {
        self.change_lists(requests.lists, lists);
        for command in requests.commands {
            self.apply_command(ctx, command);
        }
        if let Some(dropped) = dropped {
            self.apply_drop(dropped);
        }
        self.apply_pointer(ctx, requests.pointer);
        self.apply_picked(requests.picked);
        self.apply_drawing_edits(requests.drawings.edits);
        if requests.deselect_indicator {
            self.selected_indicator = None;
        }
        self.apply_script_points();
        self.apply_trade_requests(paper_host, requests.trades);
        self.apply_hold(requests.drawings.hold);
        if let Some(pressed) = requests.pressed {
            self.end_measurements_beside(pressed);
        }
        self.apply_zooms();
        self.apply_content_requests(ctx, requests.drawings.content);
        self.apply_drawing_menu(ctx, requests.drawings.menu);
    }

    fn apply_command(&mut self, ctx: &egui::Context, command: ChartCommand) {
        match command {
            ChartCommand::Focus(chart_id) => self.focus_chart(chart_id),
            ChartCommand::Remove(chart_id) => self.removing_chart = Some(chart_id),
            ChartCommand::Settings(chart_id) => {
                self.settings_state = ChartSettingsState::default();
                self.settings_chart = Some(chart_id);
            }
            ChartCommand::Indicator(chart_id, action) => {
                self.apply_indicator_action(chart_id, &action);
            }
            ChartCommand::Recover(chart_id, action) => {
                self.recover_chart(chart_id, action, ctx);
            }
        }
    }

    /// Every chart's answers to a script's setup and the points dragged on it.
    fn apply_script_points(&mut self) {
        let charts: Vec<u64> = self.charts.iter().map(|chart| chart.id).collect();
        for chart_id in charts {
            self.apply_setup_events(chart_id);
            self.apply_point_moves(chart_id);
        }
    }
}
