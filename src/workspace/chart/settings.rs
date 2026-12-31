//! The chart settings window and applying one chart's appearance to the others.

use crate::model::BuiltIn;
use crate::model::indicators::catalog::EntryKey;
use crate::ui::chart::settings::{self, ChartSettingsAction, ChartSettingsContext};
use crate::workspace::chart::displayed_candles;
use crate::workspace::{ChartWorkspace, WorkspaceAction, events};
use degenview_market_core::{DataSource, InstrumentId};
use eframe::egui;

impl ChartWorkspace {
    /// The chart settings sheet over the focused window; returns what the workspace's host should
    /// do (opening the Pine Studio).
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
        let timeframe = chart.timeframe_in(self.shared_timeframe);
        let replay_ms = self.replay.cut_for(chart, self.shared_timeframe);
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
        let outcome = settings::show(
            ctx,
            &mut self.settings_state,
            ChartSettingsContext {
                title: &title,
                symbol: &chart.symbol,
                source: chart.source,
                timeframe,
                candles: displayed_candles(&chart.candles, replay_ms),
                indicators: &mut chart.indicators,
                card: &mut chart.chart,
                scale_mode: chart.scale_mode,
                scale_inverted: chart.scale_inverted,
                store: &self.store,
                events_errors: &events_errors,
                calendar_failed,
            },
        );
        // The sheet switches built-in indicators on in place.
        let after = chart.indicators;
        for kind in BuiltIn::ALL {
            if kind.applied(&after) && !kind.applied(&before) {
                self.used_indicator(&EntryKey::Native(kind));
            }
        }
        let mut actions = Vec::new();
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
            Some(ChartSettingsAction::SetScaleMode(mode)) => self.set_scale_mode(chart_id, mode),
            Some(ChartSettingsAction::SetScaleInverted(on)) => {
                self.set_scale_inverted(chart_id, on);
            }
            Some(ChartSettingsAction::SetMomentFormat(format)) => {
                // Applied in memory even when the save fails, like the time zone.
                crate::model::chart::moment_format::set_active(format);
                let _ = degenview_market_core::lock::lock(&self.store).set_moment_format(format);
            }
            Some(ChartSettingsAction::Overlay(command)) => {
                self.apply_overlay_command(chart_id, command);
            }
            Some(ChartSettingsAction::AddOverlay) => {
                // The picker is a modal of its own: the sheet gives way to it.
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
    use crate::model::pine::instance::PineInstance;
    use crate::model::{ReplayCommand, ReplayStart};
    use crate::ui::chart::settings::Tab;
    use crate::ui::chart::settings::scripts::backtest::{self, Backtest};
    use crate::ui::render_tests::Screen;
    use crate::workspace::test_support::{ScriptRig, empty_workspace};
    use degenview_market_core::InstrumentId;
    use degenview_pine::compiler::program::InputValue;

    /// Buys and sells, and stops with an error on the last bar when `n` is 2.
    const STRATEGY: &str = "//@version=6\nstrategy(\"Cross\", overlay = true)\nn = input.int(1, \"n\")\nif close > open\n    strategy.entry(\"L\", strategy.long)\nif bar_index % 7 == 0\n    strategy.close(\"L\")\nif barstate.islast and n == 2\n    runtime.error(\"boom\")\n";
    const INDICATOR: &str = "//@version=6\nindicator(\"Line\", overlay = true)\nplot(close)\n";

    /// A chart that has run [`STRATEGY`], with the settings sheet open on its Scripts page.
    fn strategy_rig() -> (ScriptRig, u64) {
        let mut rig = ScriptRig::new();
        let id = rig.add_script("Cross", STRATEGY);
        rig.workspace.settings_chart = Some(rig.chart);
        rig.workspace.settings_state.tab = Tab::Scripts;
        (rig, id)
    }

    /// Changes the script as its settings or Pine Studio do. No frame has drawn it since.
    fn change(rig: &mut ScriptRig, mut to: impl FnMut(&mut PineInstance)) {
        rig.workspace.charts[0]
            .chart
            .update_pine_instances(|instance| {
                to(instance);
                true
            });
    }

    fn set_n(rig: &mut ScriptRig, n: i64) {
        change(rig, |instance| {
            instance.set_input_values(&[("n".to_owned(), InputValue::Int(n))].into());
        });
    }

    /// What the Backtest section shows of the chart's only script.
    fn backtest(rig: &ScriptRig) -> Option<Backtest<'_>> {
        let chart = &rig.workspace.charts[0];
        let market = backtest::Market {
            symbol: &chart.symbol,
            source: chart.source,
            timeframe: chart.timeframe_in(rig.workspace.shared_timeframe),
            candles: &chart.candles,
        };
        backtest::of(&chart.chart, market, chart.chart.pine_instances().first()?)
    }

    fn is_current(rig: &ScriptRig) -> bool {
        matches!(backtest(rig), Some(Backtest::Report { current: true, .. }))
    }

    /// The words of the open settings sheet.
    fn sheet_words(rig: &mut ScriptRig) -> Vec<String> {
        let mut screen = Screen::new(egui::vec2(1_200.0, 1_600.0));
        let mut words = Vec::new();
        for _ in 0..3 {
            let output = screen.run(Vec::new(), |ui| {
                rig.workspace.show_settings_window(ui.ctx());
            });
            words = Screen::words(&output);
        }
        words
    }

    fn shows(words: &[String], text: &str) -> bool {
        words.iter().any(|word| word == text)
    }

    #[test]
    fn changed_inputs_never_take_the_previous_runs_backtest_for_their_own() {
        let (mut rig, _) = strategy_rig();
        assert!(is_current(&rig));
        let words = sheet_words(&mut rig);
        assert!(shows(&words, "Strategy report"), "{words:?}");

        set_n(&mut rig, 3);
        assert!(
            matches!(
                backtest(&rig),
                Some(Backtest::Report { current: false, .. })
            ),
            "the old figures stay up, marked as old"
        );
        // The chart has started the new run, and draws what the old one left up until it answers.
        rig.frame();
        assert!(!is_current(&rig));
        rig.settle_scripts();
        assert!(is_current(&rig));
    }

    #[test]
    fn a_failed_run_says_so_and_brings_no_older_backtest_back() {
        let (mut rig, _) = strategy_rig();
        set_n(&mut rig, 2);
        rig.settle_scripts();
        assert!(matches!(
            backtest(&rig),
            Some(Backtest::Failed(error)) if error.contains("boom")
        ));
        let words = sheet_words(&mut rig);
        assert!(shows(&words, "Script stopped with an error"), "{words:?}");
        assert!(!shows(&words, "Strategy report"), "{words:?}");

        // The next run is on its way: what is still drawn is from before the failure.
        set_n(&mut rig, 3);
        rig.frame();
        assert!(matches!(backtest(&rig), Some(Backtest::Running)));
        rig.settle_scripts();
        assert!(is_current(&rig));
    }

    #[test]
    fn a_script_that_is_gone_off_or_no_longer_a_strategy_has_no_backtest() {
        let (mut rig, id) = strategy_rig();
        change(&mut rig, |instance| instance.source = INDICATOR.into());
        assert!(backtest(&rig).is_none(), "before the new source has run");
        rig.settle_scripts();
        assert!(backtest(&rig).is_none());
        let words = sheet_words(&mut rig);
        assert!(!shows(&words, "Backtest"), "{words:?}");

        change(&mut rig, |instance| instance.source = STRATEGY.into());
        rig.settle_scripts();
        assert!(is_current(&rig));
        change(&mut rig, |instance| instance.visible = false);
        assert!(backtest(&rig).is_none());
        change(&mut rig, |instance| instance.visible = true);
        rig.workspace.charts[0].chart.remove_pine_instance(id);
        assert!(backtest(&rig).is_none());
        let words = sheet_words(&mut rig);
        assert!(!shows(&words, "Backtest"), "{words:?}");
    }

    #[test]
    fn unfolding_one_strategys_trades_leaves_the_others_folded() {
        let (mut rig, _) = strategy_rig();
        rig.add_script("Second", &STRATEGY.replace("% 7", "% 5"));
        let mut screen = Screen::new(egui::vec2(1_200.0, 1_600.0));
        let mut draw = |events: Vec<egui::Event>| {
            screen.run(events, |ui| {
                rig.workspace.show_settings_window(ui.ctx());
            })
        };
        let middle = egui::pos2(600.0, 800.0);
        draw(Vec::new());
        draw(vec![egui::Event::PointerMoved(middle)]);
        draw(vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -5_000.0),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
            source: egui::MouseWheelSource::Unknown,
        }]);
        let mut output = draw(Vec::new());
        for _ in 0..20 {
            output = draw(Vec::new());
        }
        let folded = Screen::words(&output);
        let headers: Vec<&String> = folded
            .iter()
            .filter(|w| w.starts_with("Trades ("))
            .collect();
        let [first, second] = headers[..] else {
            panic!("both reports are in view: {folded:?}");
        };
        let gap = |output: &egui::FullOutput| {
            let y = |word| Screen::rect_of(output, word).expect("in view").min.y;
            y(second) - y(first)
        };
        let before = gap(&output);

        let at = Screen::rect_of(&output, second).expect("in view").center();
        draw(vec![egui::Event::PointerMoved(at)]);
        for pressed in [true, false] {
            draw(vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        for _ in 0..20 {
            output = draw(Vec::new());
        }
        assert!(Screen::words(&output).len() > folded.len(), "unfolded");
        assert_eq!(gap(&output), before, "the first one's trades unfolded too");
    }

    /// The sheet reads the candles the chart draws: a replay's, not the ones it has loaded.
    #[test]
    fn a_replay_just_started_shows_no_backtest_of_the_live_chart() {
        let (mut rig, _) = strategy_rig();
        rig.workspace
            .replay_command(ReplayCommand::Start {
                chart_id: Some(rig.chart),
                at: ReplayStart::At(100 * 3_600_000),
            })
            .expect("a replay of loaded candles");
        let words = sheet_words(&mut rig);
        assert!(shows(&words, "Backtest"), "{words:?}");
        assert!(!shows(&words, "Strategy report"), "{words:?}");
        rig.settle_scripts();
        let words = sheet_words(&mut rig);
        assert!(shows(&words, "Strategy report"), "{words:?}");
    }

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
