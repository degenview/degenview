use super::*;
use crate::model::ReplayStatus;
use crate::model::pine::logs_view::{Levels, SearchOptions};
use crate::store::watchlist::WatchlistStore;
use crate::ui::ChartCard;
use degenview_pine::logs::LogLevel;
use eframe::egui::Context;

fn workspace_on(store: &SharedStore) -> ChartWorkspace {
    let book = WatchlistQuoteBook::default();
    ChartWorkspace::empty(
        1,
        Timeframe::DAY_1,
        Arc::new(Mutex::new(WatchlistStore::new(store.clone()))),
        book.clone(),
        WatchlistQuoteCoordinator::new(book, Arc::new(|| {})),
        store.clone(),
    )
}

fn store() -> SharedStore {
    Arc::new(Mutex::new(
        crate::store::Store::open_in_memory().expect("in-memory store"),
    ))
}

/// A workspace with one chart that has two scripts of the same name and one of another.
fn rig() -> (ChartWorkspace, u64, [u64; 3]) {
    let mut workspace = workspace_on(&store());
    let ctx = Context::default();
    let chart = workspace
        .add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx)
        .chart_id;
    let card = &mut workspace
        .charts
        .iter_mut()
        .find(|candidate| candidate.id == chart)
        .expect("chart")
        .chart;
    let ids = [
        card.add_pine_instance(None, "Probe", "//@version=6\nindicator(\"A\")\n"),
        card.add_pine_instance(None, "Probe", "//@version=6\nindicator(\"B\")\n"),
        card.add_pine_instance(None, "Other", "//@version=6\nindicator(\"C\")\n"),
    ];
    (workspace, chart, ids)
}

fn card(workspace: &mut ChartWorkspace, chart: u64) -> &mut ChartCard {
    &mut workspace
        .charts
        .iter_mut()
        .find(|candidate| candidate.id == chart)
        .expect("chart")
        .chart
}

#[test]
fn two_copies_of_a_script_are_told_apart() {
    let (mut workspace, chart, _) = rig();
    let labels: Vec<String> = script_entries(card(&mut workspace, chart).pine_instances())
        .into_iter()
        .map(|entry| entry.label)
        .collect();
    assert_eq!(labels, ["Probe", "Probe #2", "Other"]);
}

#[test]
fn opening_the_pane_points_it_at_the_chart_and_script() {
    let (mut workspace, chart, ids) = rig();
    assert_eq!(workspace.context.logs.chart, None);
    workspace.open_pine_logs(chart, Some(ids[1]));
    assert_eq!(workspace.context.logs.chart, Some(chart));
    assert_eq!(workspace.context.logs.view.selected, Some(ids[1]));
    // Opening again from another script's menu points the one pane there.
    workspace.open_pine_logs(chart, Some(ids[2]));
    assert_eq!(workspace.context.logs.chart, Some(chart));
    assert_eq!(workspace.context.logs.view.selected, Some(ids[2]));
}

#[test]
fn opening_without_a_script_keeps_the_one_already_chosen() {
    let (mut workspace, chart, ids) = rig();
    workspace.open_pine_logs(chart, Some(ids[2]));
    workspace.open_pine_logs(chart, None);
    assert_eq!(workspace.context.logs.view.selected, Some(ids[2]));
}

#[test]
fn the_pane_closes_with_its_chart() {
    let (mut workspace, chart, _) = rig();
    workspace.open_pine_logs(chart, None);
    workspace.charts.retain(|candidate| candidate.id != chart);
    workspace.sync_context_panels();
    assert_eq!(workspace.context.logs.chart, None);
}

#[test]
fn the_close_button_closes_the_pane() {
    let (mut workspace, chart, _) = rig();
    workspace.open_pine_logs(chart, None);
    workspace.apply_logs_action(chart, LogsAction::Close);
    assert_eq!(workspace.context.logs.chart, None);
}

#[test]
fn choosing_a_script_in_the_selector_switches_the_history() {
    let (mut workspace, chart, ids) = rig();
    workspace.open_pine_logs(chart, Some(ids[0]));
    workspace.apply_logs_action(chart, LogsAction::Select(ids[2]));
    assert_eq!(workspace.context.logs.view.selected, Some(ids[2]));
}

#[test]
fn clear_logs_asks_the_selected_script_and_leaves_the_others() {
    let (mut workspace, chart, ids) = rig();
    workspace.open_pine_logs(chart, Some(ids[0]));
    // Nothing has run in this rig, so there is nothing to forget: it must be harmless.
    workspace.apply_logs_action(chart, LogsAction::Clear);
    assert!(card(&mut workspace, chart).pine_logs(ids[0]).is_none());
    assert_eq!(workspace.context.logs.chart, Some(chart));
    assert_eq!(workspace.context.logs.view.selected, Some(ids[0]));
}

#[test]
fn disabling_logging_applies_to_that_script_only() {
    let (mut workspace, chart, ids) = rig();
    workspace.apply_logs_action(chart, LogsAction::SetLogging(ids[0], false));
    assert!(!card(&mut workspace, chart).pine_logging(ids[0]));
    assert!(card(&mut workspace, chart).pine_logging(ids[1]));
    workspace.apply_logs_action(chart, LogsAction::SetLogging(ids[0], true));
    assert!(card(&mut workspace, chart).pine_logging(ids[0]));
}

#[test]
fn a_removed_script_leaves_the_selector_on_one_that_exists() {
    let (mut workspace, chart, ids) = rig();
    workspace.open_pine_logs(chart, Some(ids[1]));
    card(&mut workspace, chart).remove_pine_instance(ids[1]);
    let scripts = script_entries(card(&mut workspace, chart).pine_instances());
    workspace.context.logs.view.select_valid(&scripts);
    assert_eq!(workspace.context.logs.view.selected, Some(ids[0]));
}

#[test]
fn the_panes_options_are_remembered_on_this_machine_but_not_its_messages() {
    let shared = store();
    {
        let mut workspace = workspace_on(&shared);
        let ctx = Context::default();
        let chart = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx)
            .chart_id;
        workspace.open_pine_logs(chart, None);
        let view = &mut workspace.context.logs.view;
        view.filter.levels.toggle(LogLevel::Info);
        view.filter.options.regex = true;
        view.filter.query = "not remembered".to_owned();
        workspace.save_logs_prefs();
    }
    let mut workspace = workspace_on(&shared);
    workspace.open_pine_logs(1, None);
    let view = &workspace.context.logs.view;
    assert_eq!(
        view.filter.levels,
        Levels {
            info: false,
            ..Levels::default()
        }
    );
    assert_eq!(
        view.filter.options,
        SearchOptions {
            regex: true,
            ..SearchOptions::default()
        }
    );
    assert!(view.filter.query.is_empty());
}

#[test]
fn the_options_are_never_synced() {
    assert_eq!(
        crate::sync::record::policy::setting_policy(PREFS_KEY),
        crate::sync::record::policy::SettingPolicy::Local
    );
}

// MARK: Navigation

fn written_at(range_offset: usize, library: Option<&str>, bar_time_ms: i64) -> LogEvent {
    let mut range = degenview_pine::SourceRange::ZERO;
    range.start.offset = range_offset;
    LogEvent {
        sequence: 1,
        level: LogLevel::Info,
        message: "m".to_owned(),
        time_ms: 0,
        bar_time_ms,
        bar_index: Some(0),
        realtime: false,
        confirmed: true,
        library: library.map(str::to_owned),
        range,
        request: None,
    }
}

fn saved_instance(script_id: Option<&str>) -> PineInstance {
    PineInstance::new(
        3,
        script_id.map(str::to_owned),
        "Probe",
        "//@version=6\nindicator(\"A\")\n",
    )
}

#[test]
fn a_message_from_a_saved_script_points_at_it_and_the_text_it_ran() {
    let target = source_target(&saved_instance(Some("abc")), &written_at(42, None, 0)).unwrap();
    assert_eq!(target.script_id.as_deref(), Some("abc"));
    assert_eq!(target.library, None);
    assert_eq!(target.offset, 42);
    assert_eq!(
        target.ran_source.as_deref(),
        Some("//@version=6\nindicator(\"A\")\n")
    );
}

#[test]
fn a_message_from_a_library_points_at_the_library_by_name() {
    let target = source_target(
        &saved_instance(Some("abc")),
        &written_at(7, Some("user/Dbg/1"), 0),
    )
    .unwrap();
    assert_eq!(target.script_id, None);
    assert_eq!(target.library.as_deref(), Some("Dbg"));
    assert_eq!(target.offset, 7);
    assert_eq!(target.ran_source, None);
}

#[test]
fn a_script_that_did_not_come_from_a_saved_one_says_so() {
    assert!(source_target(&saved_instance(None), &written_at(0, None, 0)).is_err());
}

fn hourly(count: i64) -> Vec<degenview_market_core::Kline> {
    (0..count)
        .map(|index| degenview_market_core::Kline {
            open_time: (1_000 + index) * 3_600_000,
            close_time: (1_001 + index) * 3_600_000 - 1,
            open: 100.0,
            high: 101.0,
            low: 99.0,
            close: 100.5,
            volume: 1.0,
        })
        .collect()
}

fn chart_with_bars(workspace: &mut ChartWorkspace, chart: u64) {
    workspace
        .charts
        .iter_mut()
        .find(|candidate| candidate.id == chart)
        .expect("chart")
        .candles = hourly(400);
}

#[test]
fn scrolling_to_a_bar_moves_the_view_and_marks_it_without_touching_anything_else() {
    let (mut workspace, chart, _) = rig();
    chart_with_bars(&mut workspace, chart);
    let instances = card(&mut workspace, chart).pine_instances().len();
    workspace.scroll_chart_to(chart, TimeSpan::at((1_000 + 120) * 3_600_000 + 5));
    assert!(workspace.context.notice.is_none());
    let card = card(&mut workspace, chart);
    assert_eq!(card.bar_marker(), Some((1_000 + 120) * 3_600_000));
    assert!(card.scrolled_back() > 100.0);
    assert_eq!(card.pine_instances().len(), instances);
    assert!(card.time_lock().is_none());
}

#[test]
fn a_bar_older_than_the_candles_held_goes_to_the_oldest_and_says_so() {
    let (mut workspace, chart, _) = rig();
    chart_with_bars(&mut workspace, chart);
    workspace.scroll_chart_to(chart, TimeSpan::at(5 * 3_600_000));
    assert!(card(&mut workspace, chart).bar_marker().is_none());
    let notice = workspace.context.notice.as_ref().expect("a note");
    assert!(notice.text.contains("oldest bar") && !notice.error);
    // It never asks the provider for older candles: that would start the script over.
    let chart = workspace
        .charts
        .iter()
        .find(|candidate| candidate.id == chart)
        .expect("chart");
    assert!(chart.older_inbox.is_none());
}

#[test]
fn scrolling_a_chart_that_is_gone_does_nothing() {
    let (mut workspace, chart, _) = rig();
    chart_with_bars(&mut workspace, chart);
    workspace.charts.retain(|candidate| candidate.id != chart);
    workspace.scroll_chart_to(chart, TimeSpan::at(5 * 3_600_000));
    assert!(workspace.context.notice.is_none());
}

#[test]
fn asking_for_a_drag_over_bars_arms_the_chart_and_cancelling_or_closing_disarms_it() {
    let (mut workspace, chart, ids) = rig();
    workspace.open_pine_logs(chart, Some(ids[0]));
    workspace.apply_logs_action(chart, LogsAction::PickRange);
    assert!(workspace.context.logs.picking);
    workspace.apply_logs_action(chart, LogsAction::CancelPick);
    assert!(!workspace.context.logs.picking);
    workspace.apply_logs_action(chart, LogsAction::PickRange);
    workspace.apply_logs_action(chart, LogsAction::Close);
    assert!(
        !workspace.context.logs.picking,
        "a closed pane waits for nothing"
    );
}

#[test]
fn a_replay_start_and_a_drag_over_bars_never_wait_together() {
    let (mut workspace, chart, ids) = rig();
    workspace.open_pine_logs(chart, Some(ids[0]));
    workspace.replay.engine_mut().begin_selecting();
    workspace.apply_logs_action(chart, LogsAction::PickRange);
    assert!(workspace.context.logs.picking);
    assert_ne!(
        workspace.replay.status(),
        ReplayStatus::SelectingStart,
        "the bars win over the replay's start"
    );
}
