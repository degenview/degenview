use super::*;
use crate::model::{ReplayCommand, ReplayStart};
use crate::workspace::test_support::{candle, empty_workspace};
use degenview_market_core::{DataSource, InstrumentId};

const HOUR: i64 = 3_600_000;
const UNLINKED: ChartSyncSettings = ChartSyncSettings {
    timeframe: false,
    horizontal_position: true,
    horizontal_zoom: true,
};

/// Two charts on the one-hour timeframe, the first focused.
fn rig(ctx: &egui::Context) -> (ChartWorkspace, u64, u64) {
    let mut workspace = empty_workspace(1);
    let mut add = |symbol: &str| {
        workspace
            .add_chart_for(&InstrumentId::new(DataSource::DexScreener, symbol), ctx)
            .chart_id
    };
    let (first, second) = (add("one"), add("two"));
    workspace.reload_for_timeframe(Timeframe::HOUR_1, ctx);
    workspace.focus_chart(first);
    (workspace, first, second)
}

fn timeframes(workspace: &ChartWorkspace) -> Vec<Timeframe> {
    workspace
        .charts
        .iter()
        .map(|chart| chart.timeframe_in(workspace.shared_timeframe))
        .collect()
}

#[test]
fn a_linked_pick_moves_every_chart() {
    let ctx = egui::Context::default();
    let (mut workspace, ..) = rig(&ctx);
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    assert_eq!(timeframes(&workspace), [Timeframe::DAY_1; 2]);
}

#[test]
fn an_unlinked_pick_moves_the_focused_chart_alone() {
    let ctx = egui::Context::default();
    let (mut workspace, first, second) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    assert_eq!(
        timeframes(&workspace),
        [Timeframe::HOUR_1; 2],
        "unlinking moves nothing"
    );

    workspace.focus_chart(second);
    workspace.charts[0].candles = vec![candle(0, 1.0)];
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);

    assert_eq!(
        timeframes(&workspace),
        [Timeframe::HOUR_1, Timeframe::DAY_1]
    );
    assert_eq!(
        workspace.charts[0].candles.len(),
        1,
        "the other chart is not reloaded"
    );
    // The tab speaks of the focused chart.
    assert_eq!(workspace.timeframe(), Timeframe::DAY_1);
    assert!(workspace.title().ends_with(&Timeframe::DAY_1.label()));
    workspace.focus_chart(first);
    assert_eq!(workspace.timeframe(), Timeframe::HOUR_1);
}

#[test]
fn a_new_chart_starts_on_the_focused_charts_timeframe() {
    let ctx = egui::Context::default();
    let (mut workspace, ..) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    workspace.add_chart_for(&InstrumentId::new(DataSource::DexScreener, "three"), &ctx);
    assert_eq!(timeframes(&workspace)[2], Timeframe::DAY_1);
}

#[test]
fn linking_again_puts_every_chart_on_the_focused_ones() {
    let ctx = egui::Context::default();
    let (mut workspace, _, second) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    workspace.focus_chart(second);
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    workspace.charts[1].candles = vec![candle(0, 1.0)];

    workspace.set_sync(ChartSyncSettings::default(), &ctx);

    assert_eq!(timeframes(&workspace), [Timeframe::DAY_1; 2]);
    assert!(
        workspace
            .charts
            .iter()
            .all(|chart| chart.own_timeframe.is_none())
    );
    assert_eq!(workspace.charts[1].candles.len(), 1, "it was there already");
}

#[test]
fn each_charts_timeframe_is_saved_and_restored() {
    let ctx = egui::Context::default();
    let (mut workspace, ..) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    workspace.mark_clean();
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    assert!(
        workspace.is_dirty(),
        "a chart's timeframe is part of the layout"
    );

    let saved = workspace.persisted();
    let json = serde_json::to_string(&saved).expect("encode");
    let saved: crate::workspace::PersistedWorkspace = serde_json::from_str(&json).expect("decode");
    let reopened: Vec<_> = saved.charts.iter().map(|chart| chart.timeframe).collect();
    assert_eq!(reopened, [Some(Timeframe::DAY_1), None]);
    assert!(!saved.sync.timeframe);
}

#[test]
fn rows_saved_before_unlinking_existed_open_linked() {
    let sync: ChartSyncSettings =
        serde_json::from_str(r#"{"horizontal_position":false,"horizontal_zoom":false}"#)
            .expect("decode");
    assert!(sync.timeframe);
}

#[test]
fn an_agent_setting_the_timeframe_moves_every_chart() {
    let ctx = egui::Context::default();
    let (mut workspace, ..) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    // The unfocused chart is still on the hour, so this is not a no-op.
    assert!(workspace.set_timeframe_for_mcp(Timeframe::DAY_1, &ctx));
    assert_eq!(timeframes(&workspace), [Timeframe::DAY_1; 2]);
    assert!(!workspace.set_timeframe_for_mcp(Timeframe::DAY_1, &ctx));
}

#[test]
fn a_replay_never_shows_a_coarser_chart_a_bar_that_is_not_over() {
    let ctx = egui::Context::default();
    let (mut workspace, first, second) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    workspace.focus_chart(second);
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    workspace.charts[0].candles = (0..72).map(|n| candle(n * HOUR, 1.0)).collect();
    workspace.charts[1].candles = (0..3).map(|n| candle(n * 24 * HOUR, 1.0)).collect();
    let shown = |workspace: &ChartWorkspace, id| {
        let data = workspace.chart_data(id).expect("a market chart");
        data.candles.last().map(|bar| bar.open_time / HOUR)
    };
    let start = |workspace: &mut ChartWorkspace, chart_id, hour| {
        workspace
            .replay_command(ReplayCommand::Start {
                chart_id: Some(chart_id),
                at: ReplayStart::At(hour * HOUR),
            })
            .expect("starts");
    };

    // Stepping through hours: day two is not over at 01:00 of it.
    start(&mut workspace, first, 25);
    assert_eq!(shown(&workspace, first), Some(25));
    assert_eq!(shown(&workspace, second), Some(0));
    // Its last hour closes it.
    start(&mut workspace, first, 47);
    assert_eq!(shown(&workspace, second), Some(24));

    // Stepping through days: the hours inside the day are all over by its end.
    start(&mut workspace, second, 24);
    assert_eq!(shown(&workspace, second), Some(24));
    assert_eq!(shown(&workspace, first), Some(47));
}
