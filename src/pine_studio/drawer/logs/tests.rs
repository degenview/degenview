use super::*;
use crate::pine_studio::debug::studio_tests::Rig;
use crate::pine_studio::library::prefs::{ConsoleTab, LayoutPrefs};
use crate::ui::PickKind;

/// An editor with a script open and the console showing the Logs tab.
fn on_the_logs_tab(tag: &str) -> Rig {
    let mut rig = Rig::new(tag);
    rig.manager.prefs.console_open = true;
    rig.manager.prefs.console_tab = ConsoleTab::Logs;
    rig.frame();
    rig
}

#[test]
fn the_switch_and_clear_in_the_tab_ask_the_chart_that_runs_the_script() {
    let mut rig = on_the_logs_tab("logs-switch");
    // Not on the chart: there is nothing to switch.
    rig.manager
        .apply_logs_action(LogsAction::SetLogging(0, false));
    rig.manager.apply_logs_action(LogsAction::Clear);
    assert!(rig.manager.actions.is_empty());

    rig.add_to_chart();
    rig.frame();
    rig.manager
        .apply_logs_action(LogsAction::SetLogging(0, false));
    rig.manager.apply_logs_action(LogsAction::Clear);
    assert_eq!(
        rig.manager.actions,
        [
            PineStudioAction::SetLogging {
                instance: 1,
                enabled: false
            },
            PineStudioAction::ClearLogs { instance: 1 },
        ]
    );
    // A message that is not there leaves things as they are.
    rig.manager.apply_logs_action(LogsAction::Source(99));
    rig.manager.apply_logs_action(LogsAction::ScrollToBar(99));
    assert!(rig.manager.error.is_none());
}

#[test]
fn the_tabs_options_are_kept_locally_under_their_own_key() {
    let mut rig = on_the_logs_tab("logs-prefs");
    rig.manager.logs.view.filter.options.regex = true;
    rig.frame();
    let saved: Option<LogsPrefs> = rig.shared.lock().unwrap().setting::<LogsPrefs>(PREFS_KEY);
    assert!(saved.is_some_and(|prefs| prefs.search.regex));
    // An editor made afterwards starts from them.
    let fresh = LogsPane::load(&rig.shared);
    assert!(fresh.view.filter.options.regex && fresh.view.embedded);
}

#[test]
fn the_logs_tab_is_remembered_with_the_layout() {
    let prefs = LayoutPrefs {
        console_tab: ConsoleTab::Logs,
        ..Default::default()
    };
    let json = serde_json::to_string(&prefs).unwrap();
    assert!(json.contains("\"logs\""), "{json}");
    let back: LayoutPrefs = serde_json::from_str(&json).unwrap();
    assert_eq!(back.console_tab, ConsoleTab::Logs);
}

#[test]
fn a_drag_over_bars_is_asked_for_by_the_pane_and_answered_into_its_filter() {
    let mut rig = on_the_logs_tab("logs-range");
    rig.manager.begin_bar_pick();
    rig.manager.apply_logs_action(LogsAction::PickRange);
    assert_eq!(
        rig.manager.chart_pick(),
        Some(PickKind::LogsRange),
        "the chart is asked for the drag"
    );
    assert!(!rig.manager.is_picking_bar(), "one pick at a time");
    rig.manager.sync_logs_range();
    assert!(rig.manager.logs.view.picking);

    rig.manager.pick_range((5_000, 2_000));
    rig.manager.sync_logs_range();
    assert!(!rig.manager.logs.view.picking);
    let range = rig
        .manager
        .logs
        .view
        .filter
        .range
        .expect("the range is kept");
    assert_eq!((range.from_ms, range.to_ms), (2_000, 5_000));
    // It stays after the next frame, and the chart marks it while the tab shows.
    rig.frame();
    assert_eq!(rig.manager.logs_band(), Some((2_000, 5_000)));
    rig.manager.prefs.console_open = false;
    assert_eq!(rig.manager.logs_band(), None);

    rig.manager.apply_logs_action(LogsAction::PickRange);
    rig.manager.apply_logs_action(LogsAction::CancelPick);
    assert_eq!(rig.manager.chart_pick(), None);
}
