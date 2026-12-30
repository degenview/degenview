//! The chart settings window and applying one chart's appearance to the others.

use crate::model::BuiltIn;
use crate::model::indicators::catalog::EntryKey;
use crate::ui::chart::settings::{self, ChartSettingsAction, ChartSettingsContext};
use crate::workspace::{ChartWorkspace, WorkspaceAction, events};
use degenview_market_core::{DataSource, InstrumentId};
use eframe::egui;

impl ChartWorkspace {
    /// The chart settings float window over the focused window; returns what the workspace's host
    /// should do (opening the Pine Studio). Called every frame while `settings_chart` is set.
    pub(in crate::workspace) fn show_settings_window(
        &mut self,
        ctx: &egui::Context,
    ) -> Vec<WorkspaceAction> {
        let Some(chart_id) = self.settings_chart else {
            return Vec::new();
        };
        let Some(chart) = self.charts.iter_mut().find(|chart| chart.id == chart_id) else {
            self.settings_chart = None;
            return Vec::new();
        };
        let title = chart.display_title();
        let events_errors = events::load_errors(
            self.fundamentals.as_ref(),
            ctx,
            &InstrumentId::new(chart.source, &chart.symbol),
        );
        let calendar_failed = self
            .calendar
            .as_ref()
            .is_some_and(|calendar| calendar.known().error.is_some());
        let before = chart.indicators;
        let mut open = true;
        let outcome = settings::show_window(
            ctx,
            &mut self.settings_state,
            &mut open,
            ChartSettingsContext {
                title: &title,
                symbol: &chart.symbol,
                source: chart.source,
                indicators: &mut chart.indicators,
                card: &mut chart.chart,
                scale_mode: chart.scale_mode,
                scale_inverted: chart.scale_inverted,
                store: &self.store,
                events_errors: &events_errors,
                calendar_failed,
            },
        );
        // The window switches built-in indicators on in place.
        let after = chart.indicators;
        for kind in BuiltIn::ALL {
            if kind.applied(&after) && !kind.applied(&before) {
                self.used_indicator(&EntryKey::Native(kind));
            }
        }
        let mut actions = Vec::new();
        if !open {
            // The user closed the window with ×.
            self.settings_chart = None;
            self.dismiss_script_popover();
            self.overlay_popover = None;
        } else {
            match outcome {
                Some(ChartSettingsAction::Done) => {
                    self.settings_chart = None;
                    self.dismiss_script_popover();
                    self.overlay_popover = None;
                }
                Some(ChartSettingsAction::RemoveChart) => {
                    self.settings_chart = None;
                    self.script_popover = None;
                    self.overlay_popover = None;
                    self.remove_chart(chart_id);
                }
                Some(ChartSettingsAction::OpenPineStudio) => {
                    self.settings_chart = None;
                    self.dismiss_script_popover();
                    self.overlay_popover = None;
                    actions.push(WorkspaceAction::OpenPineScripts);
                }
                Some(ChartSettingsAction::ConfigureScript(id, anchor)) => {
                    self.toggle_script_popover(chart_id, id, anchor);
                }
                Some(ChartSettingsAction::AddScript(script)) => {
                    self.add_script(chart_id, script);
                }
                Some(ChartSettingsAction::Script(command)) => {
                    self.edit_script(chart_id, &command);
                }
                Some(ChartSettingsAction::SetScaleMode(mode)) => {
                    self.set_scale_mode(chart_id, mode)
                }
                Some(ChartSettingsAction::SetScaleInverted(on)) => {
                    self.set_scale_inverted(chart_id, on);
                }
                Some(ChartSettingsAction::SetMomentFormat(format)) => {
                    // Applied in memory even when the save fails, like the time zone.
                    crate::model::chart::moment_format::set_active(format);
                    let _ =
                        degenview_market_core::lock::lock(&self.store).set_moment_format(format);
                }
                Some(ChartSettingsAction::Overlay(command)) => {
                    self.apply_overlay_command(chart_id, command);
                }
                Some(ChartSettingsAction::AddOverlay) => {
                    // The picker is a modal of its own: the window gives way to it.
                    self.settings_chart = None;
                    self.dismiss_script_popover();
                    self.overlay_popover = None;
                    self.focus_chart(chart_id);
                    self.open_compare_picker();
                }
                Some(ChartSettingsAction::ApplyToAll(scope)) => {
                    let appearance = self
                        .charts
                        .iter()
                        .find(|chart| chart.id == chart_id)
                        .map(|chart| chart.chart.appearance());
                    if let Some(appearance) = appearance {
                        let message = self.apply_appearance_to_all(chart_id, &appearance, scope);
                        self.settings_state.say(message);
                    }
                }
                None => {}
            }
        }
        actions
    }

    /// Gives every other chart of this workspace `appearance`. The plan is made first, for every
    /// chart, so none is left half-restyled; each chart then takes it through its own card, so a
    /// new chart type resets that chart's scroll and bars the way a pick in its selector does.
    /// Other workspaces, saved layouts and everything else a chart holds are not touched.
    fn apply_appearance_to_all(
        &mut self,
        source_chart: u64,
        appearance: &crate::model::ChartAppearance,
        scope: crate::model::chart::template::ApplyScope,
    ) -> String {
        let markets: Vec<(u64, DataSource, bool)> = self
            .charts
            .iter()
            .filter(|chart| chart.is_market())
            .map(|chart| {
                let has_volume = chart.chart.has_volume(chart.source);
                (chart.id, chart.source, has_volume)
            })
            .collect();
        let plan = crate::model::chart::template::plan_apply_to_all(
            &markets,
            appearance,
            scope,
            source_chart,
        );
        for (id, step) in &plan.steps {
            if let Some(chart) = self.charts.iter_mut().find(|chart| chart.id == *id) {
                chart.chart.apply_template(appearance, *step);
            }
        }
        plan.message(crate::model::labels::chart_type(
            appearance.style.chart_type,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::test_support::empty_workspace;
    use degenview_market_core::InstrumentId;

    #[test]
    #[allow(clippy::field_reassign_with_default)]
    fn apply_to_all_restyles_the_other_charts_of_this_workspace_only() {
        use crate::model::chart::canvas::BackgroundMode;
        use crate::model::chart::template::ApplyScope;
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(3);
        let mut control = empty_workspace(4);
        let ids: Vec<u64> = ["BTCUSDT", "ETHUSDT", "SOLUSDT"]
            .iter()
            .map(|symbol| {
                workspace
                    .add_chart_for(&InstrumentId::new(DataSource::Binance, *symbol), &ctx)
                    .chart_id
            })
            .collect();
        let other = control
            .add_chart_for(&InstrumentId::new(DataSource::Binance, "XRPUSDT"), &ctx)
            .chart_id;
        let untouched = control.charts[0].chart.appearance();
        // The second chart carries a script and a Kagi type of its own.
        workspace.charts[1].chart.add_pine_instance(
            None,
            "RSI",
            "//@version=6\nindicator(\"x\")\nplot(close)\n",
        );
        workspace.charts[1]
            .chart
            .set_chart_type(crate::model::ChartType::Kagi);
        workspace.mark_clean();

        let mut look = crate::model::ChartAppearance::default();
        look.bullish = Some([9, 8, 7]);
        look.canvas.background.mode = BackgroundMode::Gradient;
        look.canvas.margins.right = 21;
        look.canvas.bar_countdown = false;
        look.style.chart_type = crate::model::ChartType::Renko;
        let message = workspace.apply_appearance_to_all(ids[0], &look, ApplyScope::ColorsAndCanvas);
        assert_eq!(message, "Applied the appearance to 2 charts.");
        for chart in &workspace.charts[1..] {
            let appearance = chart.chart.appearance();
            assert_eq!(appearance.bullish, Some([9, 8, 7]));
            assert_eq!(appearance.canvas, look.canvas);
        }
        // Colours and canvas only: each chart keeps the type it had.
        assert_eq!(
            workspace.charts[1].chart.appearance().style.chart_type,
            crate::model::ChartType::Kagi
        );
        assert_eq!(
            workspace.charts[2].chart.appearance().style.chart_type,
            crate::model::ChartType::Candles
        );
        assert_eq!(
            workspace
                .charts
                .iter()
                .map(|c| c.symbol.as_str())
                .collect::<Vec<_>>(),
            ["BTCUSDT", "ETHUSDT", "SOLUSDT"]
        );
        assert_eq!(workspace.charts[1].chart.pine_instances().len(), 1);
        assert!(workspace.is_dirty(), "the layout notices the new look");
        // The source chart and the other workspace are untouched.
        assert_eq!(
            workspace.charts[0].chart.appearance().bullish,
            crate::model::ChartAppearance::default().bullish
        );
        assert_eq!(control.charts[0].chart.appearance(), untouched);
        assert_eq!(control.charts[0].id, other);

        // With the type too, charts whose market can draw it take it.
        workspace.apply_appearance_to_all(ids[0], &look, ApplyScope::AppearanceAndCanvas);
        assert_eq!(
            workspace.charts[2].chart.appearance().style.chart_type,
            crate::model::ChartType::Renko
        );
        let alone = control.apply_appearance_to_all(other, &look, ApplyScope::AppearanceAndCanvas);
        assert_eq!(alone, "There are no other charts in this workspace.");
    }
}
