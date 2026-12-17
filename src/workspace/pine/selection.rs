//! The indicator selected from its legend chip. A selected script shows its points on the chart,
//! to drag; so does the one whose settings are up. One thing is selected at a time: selecting an
//! indicator lets go of the drawings, and selecting a drawing lets go of the indicator.

use crate::model::IndicatorKey;
use crate::model::pine::command::{ScriptChange, ScriptCommand};
use crate::ui::PointMove;
use crate::workspace::ChartWorkspace;
use degenview_pine::inputs::values;

impl ChartWorkspace {
    pub(in crate::workspace) fn select_indicator(&mut self, chart_id: u64, kind: IndicatorKey) {
        self.tools.clear_selection();
        // The settings of another script would keep its points on the chart, and a drag would
        // edit that one.
        let others = self.script_popover.as_ref().is_some_and(
            |popover| !matches!(kind, IndicatorKey::Script(id) if popover.is_for(chart_id, id)),
        );
        if others {
            self.dismiss_script_popover();
        }
        self.selected_indicator = Some((chart_id, kind));
        self.focus_chart(chart_id);
    }

    /// Selects drawings of a chart (none lets the selection go); whatever indicator was selected
    /// is let go of.
    pub(in crate::workspace) fn select_drawings(&mut self, chart_id: u64, drawings: Vec<u64>) {
        if drawings.is_empty() {
            self.tools.clear_selection();
        } else {
            self.selected_indicator = None;
            self.tools.select(chart_id, drawings);
        }
    }

    /// Lets go of a selected indicator that has left its chart, however it left.
    pub(in crate::workspace) fn reconcile_selection(&mut self) {
        let Some((chart_id, kind)) = self.selected_indicator else {
            return;
        };
        let applied = self
            .charts
            .iter()
            .find(|chart| chart.id == chart_id)
            .is_some_and(|chart| match kind {
                IndicatorKey::Script(id) => chart.chart.pine_instances().iter().any(|i| i.id == id),
                IndicatorKey::BuiltIn(built_in) => built_in.applied(&chart.indicators),
            });
        if !applied {
            self.selected_indicator = None;
        }
    }

    /// The selected indicator, if it is on this chart.
    pub(in crate::workspace) fn selected_on(&self, chart_id: u64) -> Option<IndicatorKey> {
        self.selected_indicator
            .filter(|(chart, _)| *chart == chart_id)
            .map(|(_, kind)| kind)
    }

    /// The script whose points a chart shows: the one whose settings are up, else the selected.
    pub(in crate::workspace) fn marked_script(&self, chart_id: u64) -> Option<u64> {
        self.script_popover
            .as_ref()
            .filter(|popover| popover.chart_id() == chart_id)
            .map(|popover| popover.instance_id())
            .or_else(|| match self.selected_on(chart_id)? {
                IndicatorKey::Script(id) => Some(id),
                IndicatorKey::BuiltIn(_) => None,
            })
    }

    /// Puts the points the user dragged into their scripts, each drag one undo step.
    pub(in crate::workspace) fn apply_point_moves(&mut self, chart_id: u64) {
        let Some(chart) = self.charts.iter_mut().find(|chart| chart.id == chart_id) else {
            return;
        };
        for moved in chart.chart.take_point_moves() {
            self.move_point(chart_id, moved);
        }
    }

    fn move_point(&mut self, chart_id: u64, moved: PointMove) {
        let Some(chart) = self.charts.iter().find(|chart| chart.id == chart_id) else {
            return;
        };
        let Some(instance) = chart
            .chart
            .pine_instances()
            .iter()
            .find(|instance| instance.id == moved.instance)
        else {
            return;
        };
        let declaration = chart.chart.declaration(instance);
        let Some(point) = declaration.points.get(moved.index) else {
            return;
        };
        let mut inputs = instance.input_values();
        for edit in point.moved_to(moved.time_ms, moved.price) {
            values::apply_edit(&mut inputs, &declaration.schema, edit);
        }
        let change = ScriptChange {
            inputs: Some(inputs),
            ..ScriptChange::default()
        };
        self.edit_script(chart_id, &ScriptCommand::Change(moved.instance, change));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::BuiltIn;
    use crate::model::pine::command::NewScript;
    use crate::workspace::test_support::empty_workspace;
    use degenview_market_core::{DataSource, InstrumentId};
    use degenview_pine::compiler::program::InputValue;
    use eframe::egui;

    const SCRIPT: &str = "//@version=6\nindicator(\"R\", overlay = true)\n\
        from = input.time(0, \"From\")\nlevel = input.price(0, \"Level\")\nplot(close)";

    #[test]
    fn a_dragged_point_changes_its_own_input_as_one_step() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(13);
        let btc = InstrumentId::new(DataSource::Binance, "BTCUSDT");
        let chart = workspace.add_chart_for(&btc, &ctx).chart_id;
        let id = workspace
            .insert_script(chart, NewScript::new(None, "R", SCRIPT))
            .unwrap();
        let steps = workspace.history.steps();
        workspace.move_point(
            chart,
            PointMove {
                instance: id,
                index: 1,
                time_ms: 99,
                price: 7.5,
            },
        );
        let inputs = workspace.charts[0].chart.pine_instances()[0].input_values();
        assert_eq!(inputs.get("level"), Some(&InputValue::Float(7.5)));
        assert_eq!(inputs.get("from"), None, "a price point sets no time");
        assert_eq!(workspace.history.steps(), steps + 1);
    }

    #[test]
    fn the_selected_script_shows_its_points_until_esc() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(13);
        let btc = InstrumentId::new(DataSource::Binance, "BTCUSDT");
        let chart = workspace.add_chart_for(&btc, &ctx).chart_id;
        assert_eq!(workspace.marked_script(chart), None);
        workspace.select_indicator(chart, IndicatorKey::Script(3));
        assert_eq!(workspace.marked_script(chart), Some(3));
        assert_eq!(workspace.marked_script(chart + 1), None);
        workspace.escape_over_charts(&ctx);
        assert_eq!(workspace.marked_script(chart), None);
    }

    /// However a drawing gets selected (a click, a paste, the Object Tree), the indicator is let
    /// go of: its points would otherwise take the press meant for the drawing under them.
    #[test]
    fn selecting_a_drawing_lets_go_of_the_indicator() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(13);
        let btc = InstrumentId::new(DataSource::Binance, "BTCUSDT");
        let chart = workspace.add_chart_for(&btc, &ctx).chart_id;
        workspace.select_indicator(chart, IndicatorKey::Script(3));
        workspace.select_drawings(chart, vec![1]);
        assert_eq!(workspace.selected_on(chart), None);
        assert_eq!(workspace.tools.selected_on(chart), [1]);
        workspace.select_indicator(chart, IndicatorKey::Script(3));
        assert!(workspace.tools.selected_on(chart).is_empty());
        workspace.select_drawings(chart, Vec::new());
        assert_eq!(workspace.selected_on(chart), Some(IndicatorKey::Script(3)));
    }

    /// Picking another script while one's settings are up (from the folded list, which the
    /// settings hang from) must not leave the points of the first on the chart.
    #[test]
    fn selecting_another_script_puts_the_first_ones_settings_away() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(13);
        let btc = InstrumentId::new(DataSource::Binance, "BTCUSDT");
        let chart = workspace.add_chart_for(&btc, &ctx).chart_id;
        let add = |workspace: &mut ChartWorkspace| {
            workspace
                .insert_script(chart, NewScript::new(None, "R", SCRIPT))
                .unwrap()
        };
        let (first, second) = (add(&mut workspace), add(&mut workspace));
        workspace.toggle_script_popover(chart, first, egui::Rect::ZERO);
        workspace.select_indicator(chart, IndicatorKey::Script(first));
        assert_eq!(workspace.marked_script(chart), Some(first));
        workspace.select_indicator(chart, IndicatorKey::Script(second));
        assert_eq!(workspace.marked_script(chart), Some(second));
        assert!(workspace.script_popover.is_none());
    }

    #[test]
    fn the_selection_goes_with_its_indicator() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(13);
        let btc = InstrumentId::new(DataSource::Binance, "BTCUSDT");
        let chart = workspace.add_chart_for(&btc, &ctx).chart_id;
        let id = workspace
            .insert_script(chart, NewScript::new(None, "R", SCRIPT))
            .unwrap();
        workspace.select_indicator(chart, IndicatorKey::Script(id));
        workspace.reconcile_selection();
        assert_eq!(workspace.selected_on(chart), Some(IndicatorKey::Script(id)));
        workspace.edit_script(chart, &ScriptCommand::Remove(id));
        workspace.reconcile_selection();
        assert_eq!(workspace.selected_on(chart), None);

        workspace.charts[0].indicators.show_bollinger = false;
        workspace.select_indicator(chart, IndicatorKey::BuiltIn(BuiltIn::Bollinger));
        workspace.reconcile_selection();
        assert_eq!(workspace.selected_on(chart), None);
    }
}
