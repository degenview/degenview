//! The right rail of a chart tab and what its buttons ask for.

use super::{ChartWorkspace, WorkspaceAction};
use crate::ui;
use crate::ui::workspace::side_rail::{self, SideRailAction, SideRailInput};
use eframe::egui;

impl ChartWorkspace {
    /// Draws the rail at the right edge. Call it before the side panels, which open to its left.
    pub(super) fn show_side_rail(&mut self, ui: &mut egui::Ui) -> Vec<WorkspaceAction> {
        let input = SideRailInput {
            unseen_alerts: self.alerts.unseen(),
            object_tree_visible: self.object_tree_open(),
            can_list_objects: self.object_tree_open() || self.object_tree_target().is_some(),
            market_flow_visible: self.market_flow.is_visible(),
        };
        let asked = egui::Panel::right("side_rail")
            .exact_size(ui::kit::bar::COLUMN_WIDTH)
            .resizable(false)
            .frame(egui::Frame::new().fill(ui::theme::chrome()))
            .show(ui, |ui| side_rail::show(ui, &input))
            .inner;
        let mut actions = Vec::new();
        for action in asked {
            match action {
                SideRailAction::OpenAlerts => actions.push(WorkspaceAction::OpenAlerts),
                SideRailAction::ToggleObjectTree => self.toggle_object_tree(),
                SideRailAction::ToggleMarketFlow => self.market_flow.toggle(),
            }
        }
        actions
    }
}
