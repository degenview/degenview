use super::*;
use crate::model::IndicatorKey;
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

fn shows_report(rig: &ScriptRig) -> bool {
    matches!(rig.workspace.report_shown(), Some(Shown::Report(..)))
}

#[test]
fn only_a_strategy_has_a_report_to_offer() {
    let (rig, [first, second, line]) = rig();
    let card = card(&rig);
    assert!(is_strategy(card, first));
    assert!(!is_strategy(card, line));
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
    assert_eq!(rig.workspace.context.report.chart, Some(rig.chart));
    assert_eq!(rig.workspace.context.report.instance, Some(second));
    rig.workspace
        .apply_report_action(ReportAction::Select(first));
    assert_eq!(rig.workspace.context.report.instance, Some(first));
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
    assert!(
        is_strategy(card(&rig), first),
        "its menu still offers the report"
    );
    rig.workspace.apply_indicator_action(rig.chart, &toggle);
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
    assert_eq!(rig.workspace.context.report.chart, Some(rig.chart));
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
    assert_eq!(rig.workspace.context.report.chart, None);
    assert_eq!(rig.workspace.context.report.instance, None);

    rig.workspace.open_strategy_report(rig.chart, first);
    assert!(rig.workspace.remove_market_chart(rig.chart));
    rig.frame();
    assert_eq!(rig.workspace.context.report.chart, None);
    assert_eq!(rig.workspace.context.report.instance, None);
}

/// A trade clicked in the panel takes the panel's chart to it, marking the bar it went in on.
#[test]
fn a_trade_clicked_takes_the_chart_to_its_entry() {
    let (mut rig, [first, ..]) = rig();
    rig.workspace.open_strategy_report(rig.chart, first);
    let Some(Shown::Report(visual, _)) = rig.workspace.report_shown() else {
        panic!("the strategy has a report");
    };
    let trade = visual
        .strategy
        .as_ref()
        .and_then(|report| report.trades.first())
        .expect("the strategy traded")
        .clone();
    let span = crate::ui::TimeSpan {
        from_ms: trade.entry_time,
        to_ms: Some(trade.exit_time),
    };
    rig.workspace
        .apply_report_action(ReportAction::ShowTrade(span));
    assert_eq!(card(&rig).bar_marker(), Some(trade.entry_time));
}

/// A change that makes the strategy fail never leaves the figures of the inputs before up as its
/// report, in the panel or for an agent.
#[test]
fn a_run_that_fails_after_a_change_is_reported_failed_not_with_the_old_figures() {
    use crate::model::pine::command::{ScriptChange, ScriptCommand};
    use degenview_pine::compiler::program::InputValue;
    const FAILS: &str = "//@version=6\nstrategy(\"Fails\", overlay = true)\nfail = input.bool(false, \"Fail\")\nif close > open\n    strategy.entry(\"L\", strategy.long)\nif bar_index % 7 == 0\n    strategy.close(\"L\")\nif fail and bar_index > 20\n    runtime.error(\"boom\")\n";
    let mut rig = ScriptRig::new();
    let id = rig.add_script("Fails", FAILS);
    rig.workspace.open_strategy_report(rig.chart, id);
    assert!(shows_report(&rig));

    let change = ScriptChange {
        inputs: Some([("fail".to_owned(), InputValue::Bool(true))].into()),
        ..ScriptChange::default()
    };
    rig.workspace
        .edit_script(rig.chart, &ScriptCommand::Change(id, change))
        .expect("the strategy is on the chart");
    crate::service::work_queue::wait_until("the failing run never answered", || {
        rig.frame();
        !matches!(rig.workspace.report_shown(), Some(Shown::Running))
    });
    assert!(
        matches!(rig.workspace.report_shown(), Some(Shown::Failed(message)) if message.contains("boom")),
        "the panel says the run failed"
    );
    let views = rig
        .workspace
        .pine_instance_views(rig.chart, Some(id), true)
        .expect("the chart");
    let run = views[0]
        .run
        .as_ref()
        .expect("a run of the strategy as applied");
    assert!(run.error.is_some());
    assert!(run.strategy.is_none(), "no report of the inputs before");
}
