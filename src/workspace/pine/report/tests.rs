use super::*;
use crate::model::{ChartType, IndicatorKey};
use crate::model::{ReplayCommand, ReplayStart};
use crate::ui::chart::indicator_action::Action;
use crate::ui::render_tests::Clicker;
use crate::workspace::test_support::ScriptRig;
use degenview_pine::compiler::program::InputValue;
use eframe::egui::vec2;

const STRATEGY: &str = "//@version=6\nstrategy(\"Cross\", overlay = true)\nif close > open\n    strategy.entry(\"L\", strategy.long)\nif bar_index % 7 == 0\n    strategy.close(\"L\")\n";
const INDICATOR: &str = "//@version=6\nindicator(\"Line\", overlay = true)\nplot(close)\n";

/// A tab with one chart running two copies of a strategy and an indicator, each run once.
fn rig() -> (ScriptRig, [u64; 3]) {
    let mut rig = ScriptRig::new();
    let ids = [
        rig.add_script("Cross", STRATEGY),
        rig.add_script("Cross", STRATEGY),
        rig.add_script("Line", INDICATOR),
    ];
    (rig, ids)
}

fn card(rig: &ScriptRig) -> &ChartCard {
    let index = rig.workspace.chart_index(rig.chart).expect("the chart");
    &rig.workspace.charts[index].chart
}

fn target(rig: &ScriptRig) -> Option<(u64, u64)> {
    let target = rig.workspace.context.report?;
    Some((target.chart, target.instance))
}

fn shows_report(rig: &ScriptRig) -> bool {
    matches!(
        rig.workspace.report_shown(),
        Some(Shown::Report { current: true, .. })
    )
}

#[test]
fn only_a_strategy_has_a_report_to_offer() {
    let (rig, [first, second, _]) = rig();
    let card = card(&rig);
    let labels: Vec<(u64, String)> = strategy_entries(card)
        .into_iter()
        .map(|entry| (entry.id, entry.label))
        .collect();
    assert_eq!(
        labels,
        [(first, "Cross".to_owned()), (second, "Cross #2".to_owned())]
    );
}

#[test]
fn opening_shows_the_strategys_report_and_opening_again_only_points_it_elsewhere() {
    let (mut rig, [first, second, line]) = rig();
    rig.workspace.open_strategy_report(rig.chart, first);
    assert!(shows_report(&rig));
    rig.workspace.open_strategy_report(rig.chart, second);
    assert_eq!(target(&rig), Some((rig.chart, second)));
    rig.workspace
        .apply_report_action(ReportAction::Select(first));
    assert_eq!(target(&rig), Some((rig.chart, first)));
    rig.workspace
        .apply_report_action(ReportAction::Select(line));
    assert!(matches!(
        rig.workspace.report_shown(),
        Some(Shown::NotStrategy)
    ));
}

/// After the chart changes timeframe the last report is of the old bars: the panel waits for the
/// new run instead of showing it.
#[test]
fn a_run_of_another_timeframe_is_never_shown_as_the_report() {
    let (mut rig, [first, ..]) = rig();
    rig.workspace.open_strategy_report(rig.chart, first);
    assert!(shows_report(&rig));
    let ctx = rig.ctx.clone();
    assert!(rig.workspace.set_timeframe_for_mcp(Timeframe::HOUR_4, &ctx));
    assert!(matches!(rig.workspace.report_shown(), Some(Shown::Running)));
}

#[test]
fn a_hidden_strategy_says_so_and_stays_in_the_picker() {
    let (mut rig, [first, ..]) = rig();
    let toggle = Action::ToggleVisible(IndicatorKey::Script(first));
    rig.workspace.open_strategy_report(rig.chart, first);
    rig.workspace.apply_indicator_action(rig.chart, &toggle);
    rig.frame();
    assert!(matches!(rig.workspace.report_shown(), Some(Shown::Hidden)));
    let entry = strategy_entries(card(&rig))
        .into_iter()
        .find(|entry| entry.id == first)
        .expect("a hidden strategy is still listed");
    assert_eq!(entry.label, "Cross (hidden)");
    // The panel's own button shows it again.
    rig.workspace.apply_report_action(ReportAction::Unhide);
    rig.settle_scripts();
    assert!(shows_report(&rig));
}

/// Taking the strategy off the chart leaves the panel open saying so; Undo brings the strategy, and
/// its report, back.
#[test]
fn a_removed_strategy_says_so_and_undo_brings_its_report_back() {
    let (mut rig, [first, second, _]) = rig();
    rig.workspace.open_strategy_report(rig.chart, first);
    assert!(
        rig.workspace
            .apply_indicator_action(rig.chart, &Action::RemoveScript(first))
    );
    rig.frame();
    assert_eq!(target(&rig), Some((rig.chart, first)));
    assert!(matches!(rig.workspace.report_shown(), Some(Shown::Removed)));
    let left: Vec<u64> = strategy_entries(card(&rig))
        .into_iter()
        .map(|entry| entry.id)
        .collect();
    assert_eq!(left, [second], "the one left can still be chosen");
    let ctx = rig.ctx.clone();
    rig.workspace.undo(&ctx);
    rig.settle_scripts();
    assert!(shows_report(&rig));
}

#[test]
fn the_panel_closes_with_its_close_button_and_with_its_chart() {
    let (mut rig, [first, ..]) = rig();
    rig.workspace.open_strategy_report(rig.chart, first);
    rig.workspace.apply_report_action(ReportAction::Close);
    assert_eq!(target(&rig), None);

    rig.workspace.open_strategy_report(rig.chart, first);
    assert!(rig.workspace.remove_market_chart(rig.chart));
    rig.frame();
    assert_eq!(target(&rig), None);
}

/// A trade's entry or exit chosen in the panel takes the panel's chart to that bar.
#[test]
fn a_trade_chosen_takes_the_chart_to_its_entry_or_exit() {
    let (mut rig, [first, ..]) = rig();
    rig.workspace.open_strategy_report(rig.chart, first);
    let Some(Shown::Report { visual, .. }) = rig.workspace.report_shown() else {
        panic!("the strategy has a report");
    };
    let trade = visual
        .strategy
        .as_ref()
        .and_then(|report| report.trades.first())
        .expect("the strategy traded")
        .clone();
    for time_ms in [trade.entry_time, trade.exit_time] {
        rig.workspace
            .apply_report_action(ReportAction::ShowTrade(time_ms));
        assert_eq!(card(&rig).bar_marker(), Some(time_ms));
    }
}

/// On a chart of days or longer the panel is told the market's grid, so a trade is named by its
/// date there, as everywhere else.
#[test]
fn a_report_of_a_daily_chart_names_its_trades_by_date() {
    let (mut rig, [first, ..]) = rig();
    rig.workspace.open_strategy_report(rig.chart, first);
    let chart = &rig.workspace.charts[0];
    assert!(
        !chart
            .timeframe_in(rig.workspace.shared_timeframe)
            .is_intraday()
    );
    assert!(matches!(
        rig.workspace.report_shown(),
        Some(Shown::Report { daily: Some(_), .. })
    ));
}

/// Changed inputs wait for their own run, and a run that fails says so: the last good report,
/// which the chart keeps drawn, is never shown as theirs.
#[test]
fn a_changed_input_waits_for_its_run_and_a_failed_one_says_why() {
    let mut rig = ScriptRig::new();
    let id = rig.add_script(
        "Fails",
        "//@version=6\nstrategy(\"Fails\")\nn = input.int(1, \"n\")\nif barstate.islast and n > 1\n    runtime.error(\"boom\")\n",
    );
    rig.workspace.open_strategy_report(rig.chart, id);
    assert!(shows_report(&rig));
    let index = rig.workspace.chart_index(rig.chart).expect("the chart");
    rig.workspace.charts[index]
        .chart
        .update_pine_instances(|instance| {
            let inputs = std::collections::HashMap::from([("n".to_owned(), InputValue::Int(2))]);
            instance.set_input_values(&inputs);
            true
        });
    rig.frame();
    assert!(
        !shows_report(&rig),
        "the old inputs' figures as these ones'"
    );
    assert!(
        matches!(
            rig.workspace.report_shown(),
            Some(Shown::Report { current: false, .. })
        ),
        "they stay up, as old, while the run is quick"
    );
    rig.settle_scripts();
    crate::service::work_queue::wait_until("the run never failed", || {
        rig.frame();
        matches!(
            rig.workspace.report_shown(),
            Some(Shown::Failed(error)) if error.contains("boom")
        )
    });
}

#[test]
fn a_chart_with_no_candles_to_load_says_so_instead_of_running_for_ever() {
    let (mut rig, [first, ..]) = rig();
    rig.workspace.open_strategy_report(rig.chart, first);
    let ctx = rig.ctx.clone();
    assert!(rig.workspace.set_timeframe_for_mcp(Timeframe::HOUR_4, &ctx));
    let index = rig.workspace.chart_index(rig.chart).expect("the chart");
    rig.workspace.charts[index].candles.clear();
    rig.workspace.charts[index].loading = false;
    assert!(matches!(rig.workspace.report_shown(), Some(Shown::NoBars)));
}

/// A replay from before the chart's loaded bars draws no candle, so no script runs: the panel
/// never keeps showing the live report, with its trades from after the replay's position.
#[test]
fn a_replay_from_before_the_loaded_bars_never_shows_the_live_report() {
    let (mut rig, [first, ..]) = rig();
    rig.workspace.open_strategy_report(rig.chart, first);
    assert!(shows_report(&rig));
    rig.workspace
        .replay_command(ReplayCommand::Start {
            chart_id: Some(rig.chart),
            at: ReplayStart::First,
        })
        .expect("a replay of loaded candles");
    let index = rig.workspace.chart_index(rig.chart).expect("the chart");
    let later = 1_000 * 3_600_000;
    for candle in &mut rig.workspace.charts[index].candles {
        candle.open_time += later;
        candle.close_time += later;
    }
    assert!(matches!(
        rig.workspace.report_shown(),
        Some(Shown::Running | Shown::NoBars)
    ));
}

/// What is clicked in the drawn panel reaches the workspace: the header's choice of strategy, a
/// trade's targets and a hidden strategy's button.
#[test]
fn clicks_in_the_drawn_panel_reach_the_chart() {
    let (mut rig, [first, second, _]) = rig();
    rig.workspace.open_strategy_report(rig.chart, first);
    let Some(Shown::Report { visual, .. }) = rig.workspace.report_shown() else {
        panic!("no report");
    };
    let report = visual.strategy.as_ref().expect("a strategy");
    let trade = report.trades.last().expect("a closed trade").clone();
    let mut screen = Clicker::new(vec2(1_000.0, 400.0));
    let mut panel = |rig: &mut ScriptRig, click: Option<&str>, text: bool| {
        let mut body = |ui: &mut eframe::egui::Ui| rig.workspace.show_report_panel(ui);
        screen.frame(Vec::new(), &mut body);
        screen.frame(Vec::new(), &mut body);
        match click {
            Some(label) if text => screen.click_text(label, &mut body),
            Some(label) => screen.click(label, &mut body),
            None => {}
        }
    };
    for (side, time_ms) in [("entry", trade.entry_time), ("exit", trade.exit_time)] {
        let target = format!("Show {side} of trade #{} on chart", trade.id);
        panel(&mut rig, Some(&target), false);
        assert_eq!(card(&rig).bar_marker(), Some(time_ms), "{side}");
    }

    panel(&mut rig, Some("Cross"), true);
    panel(&mut rig, Some("Cross #2"), true);
    assert_eq!(target(&rig), Some((rig.chart, second)));

    let toggle = Action::ToggleVisible(IndicatorKey::Script(second));
    rig.workspace.apply_indicator_action(rig.chart, &toggle);
    rig.frame();
    panel(&mut rig, Some("Show"), true);
    rig.settle_scripts();
    assert!(shows_report(&rig), "shown again from the panel");
}

/// Starting a replay cuts the chart back before the run over what is left has answered: the live
/// report, with its trades from after the replay's position, is shown neither as current nor as
/// the one being replaced.
#[test]
fn starting_a_replay_never_shows_the_live_report_with_its_later_trades() {
    let (mut rig, [first, ..]) = rig();
    rig.workspace.open_strategy_report(rig.chart, first);
    assert!(shows_report(&rig));
    let cut = 100 * 3_600_000;
    rig.workspace
        .replay_command(ReplayCommand::Start {
            chart_id: Some(rig.chart),
            at: ReplayStart::At(cut),
        })
        .expect("a replay of loaded candles");
    assert!(!matches!(
        rig.workspace.report_shown(),
        Some(Shown::Report { .. })
    ));
    // MCP reads the same runs, and is no more given the live one.
    let read = |rig: &ScriptRig| {
        let views = rig
            .workspace
            .pine_instance_views(rig.chart, Some(first), true);
        views.expect("the chart").remove(0).run
    };
    assert!(read(&rig).is_none());
    rig.settle_scripts();
    assert!(read(&rig).is_some());
    let Some(Shown::Report { visual, .. }) = rig.workspace.report_shown() else {
        panic!("the replay's own report");
    };
    let trades = &visual.strategy.as_ref().expect("a strategy").trades;
    assert!(trades.iter().all(|trade| trade.exit_time <= cut));
}

/// A price-based chart's bars are timed within the candles that built them, which is not the
/// future: its report shows.
#[test]
fn a_built_chart_shows_its_report() {
    let (mut rig, [first, ..]) = rig();
    rig.workspace.open_strategy_report(rig.chart, first);
    let index = rig.workspace.chart_index(rig.chart).expect("the chart");
    rig.workspace.charts[index]
        .chart
        .set_chart_type(ChartType::Renko);
    rig.frame();
    rig.settle_scripts();
    assert!(shows_report(&rig));
}

/// After a failed run, the figures from before the failure do not come back while the next run
/// is on its way.
#[test]
fn a_run_after_a_failed_one_brings_nothing_old_back() {
    let mut rig = ScriptRig::new();
    let id = rig.add_script(
        "Fails",
        "//@version=6\nstrategy(\"Fails\")\nn = input.int(1, \"n\")\nif barstate.islast and n == 2\n    runtime.error(\"boom\")\n",
    );
    rig.workspace.open_strategy_report(rig.chart, id);
    let set = |rig: &mut ScriptRig, n: i64| {
        let index = rig.workspace.chart_index(rig.chart).expect("the chart");
        rig.workspace.charts[index]
            .chart
            .update_pine_instances(|instance| {
                let inputs =
                    std::collections::HashMap::from([("n".to_owned(), InputValue::Int(n))]);
                instance.set_input_values(&inputs);
                true
            });
        rig.frame();
    };
    set(&mut rig, 2);
    rig.settle_scripts();
    assert!(matches!(
        rig.workspace.report_shown(),
        Some(Shown::Failed(_))
    ));
    set(&mut rig, 3);
    assert!(!matches!(
        rig.workspace.report_shown(),
        Some(Shown::Report { .. })
    ));
}
