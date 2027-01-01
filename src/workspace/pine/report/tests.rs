use super::*;
use crate::model::IndicatorKey;
use crate::model::{ReplayCommand, ReplayStart};
use crate::ui::chart::indicator_action::Action;
use crate::workspace::test_support::ScriptRig;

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
            let inputs = std::collections::HashMap::from([(
                "n".to_owned(),
                degenview_pine::compiler::program::InputValue::Int(2),
            )]);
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

/// A strategy that fails after a change gives an agent the failure, never the report of the inputs
/// before, which the chart keeps drawn.
#[test]
fn a_run_that_fails_after_a_change_has_no_report_for_an_agent() {
    use crate::model::pine::command::{ScriptChange, ScriptCommand};
    use degenview_pine::compiler::program::InputValue;
    const FAILS: &str = "//@version=6\nstrategy(\"Fails\", overlay = true)\nfail = input.bool(false, \"Fail\")\nif close > open\n    strategy.entry(\"L\", strategy.long)\nif bar_index % 7 == 0\n    strategy.close(\"L\")\nif fail and bar_index > 20\n    runtime.error(\"boom\")\n";
    let mut rig = ScriptRig::new();
    let id = rig.add_script("Fails", FAILS);
    let run = |rig: &ScriptRig| {
        rig.workspace
            .pine_instance_views(rig.chart, Some(id), true)
            .expect("the chart")
            .remove(0)
            .run
    };
    assert!(run(&rig).is_some_and(|run| run.strategy.is_some()));

    let change = ScriptChange {
        inputs: Some([("fail".to_owned(), InputValue::Bool(true))].into()),
        ..ScriptChange::default()
    };
    rig.workspace
        .edit_script(rig.chart, &ScriptCommand::Change(id, change))
        .expect("the strategy is on the chart");
    crate::service::work_queue::wait_until("the failing run never answered", || {
        rig.frame();
        run(&rig).is_some()
    });
    let failed = run(&rig).expect("a run of the strategy as applied");
    assert!(failed.error.is_some());
    assert!(failed.strategy.is_none(), "no report of the inputs before");
}
