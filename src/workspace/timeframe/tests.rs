use super::*;
use crate::model::portfolio::card::{CardKind, PortfolioCard};
use crate::model::{ReplayCommand, ReplayStart};
use crate::workspace::test_support::{candle, empty_workspace};
use degenview_market::error::ProviderError;
use degenview_market_core::{DataSource, InstrumentId};

const HOUR: i64 = 3_600_000;
const UNLINKED: ChartSyncSettings = ChartSyncSettings {
    timeframe: false,
    relinked: false,
    horizontal_position: true,
    horizontal_zoom: true,
    symbol: false,
};

/// Two charts on the one-hour timeframe, the first focused.
fn rig(ctx: &egui::Context) -> (ChartWorkspace, u64, u64) {
    rig_numbered(ctx, 1)
}

/// [`rig`] as the tab `tab`.
fn rig_numbered(ctx: &egui::Context, tab: u64) -> (ChartWorkspace, u64, u64) {
    let mut workspace = empty_workspace(tab);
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
fn a_new_timeframe_is_not_told_what_the_old_one_answered() {
    let ctx = egui::Context::default();
    let (mut workspace, ..) = rig(&ctx);
    for chart in &mut workspace.charts {
        chart.load.error = Some(ProviderError::refused(chart.source, "no such bars"));
    }
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    assert!(
        workspace
            .charts
            .iter()
            .all(|chart| chart.load.error.is_none())
    );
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

/// A day's last 22-minute bar is cut short at midnight: the minutes after it are the future.
#[test]
fn a_replay_ends_a_short_bar_where_its_market_does() {
    let ctx = egui::Context::default();
    let (mut workspace, first, second) = rig(&ctx);
    let (minute, midnight) = (60_000, 24 * HOUR);
    workspace.set_sync(UNLINKED, &ctx);
    workspace.pick_timeframe(Timeframe::parse("22m").unwrap(), &ctx);
    workspace.focus_chart(second);
    workspace.pick_timeframe(Timeframe::MINUTE_1, &ctx);
    let last_open = midnight - 10 * minute;
    workspace.charts[0].candles = vec![candle(last_open, 1.0)];
    workspace.charts[1].candles = (-20..20)
        .map(|n| candle(midnight + n * minute, 1.0))
        .collect();

    workspace
        .replay_command(ReplayCommand::Start {
            chart_id: Some(first),
            at: ReplayStart::At(last_open),
        })
        .expect("starts");

    let data = workspace.chart_data(second).expect("a market chart");
    assert_eq!(
        data.candles.last().map(|bar| bar.open_time),
        Some(midnight - minute)
    );
}

#[test]
fn a_replay_stays_with_the_chart_it_started_on() {
    let ctx = egui::Context::default();
    let (mut workspace, first, second) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    workspace.charts[0].candles = (0..48).map(|n| candle(n * HOUR, 1.0)).collect();
    workspace
        .replay_command(ReplayCommand::Start {
            chart_id: Some(first),
            at: ReplayStart::At(25 * HOUR),
        })
        .expect("starts");

    workspace.focus_chart(second);
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    workspace.charts[1].candles = (0..3).map(|n| candle(n * 24 * HOUR, 1.0)).collect();
    workspace.tick_replay();

    let view = workspace.replay_view();
    assert_eq!(view.symbol.as_deref(), Some("one"));
    assert_eq!(view.bars_total, 48, "still the first chart's hours");
    assert!(!view.preparing, "nothing it steps through changed");
    assert_eq!(workspace.replay_timeframe(), Timeframe::HOUR_1);
}

#[test]
fn a_card_in_focus_leaves_unlinked_charts_their_timeframes() {
    let ctx = egui::Context::default();
    let (mut workspace, ..) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    let card = workspace
        .add_card(PortfolioCard::new(CardKind::Allocation, None))
        .chart_id;
    workspace.focus_chart(card);

    assert!(!workspace.can_pick_timeframe());
    workspace.pick_timeframe(Timeframe::WEEK_1, &ctx);

    assert_eq!(
        timeframes(&workspace)[..2],
        [Timeframe::DAY_1, Timeframe::HOUR_1]
    );
    // Linked, the pick is the whole tab's, card or not.
    workspace.set_sync(ChartSyncSettings::default(), &ctx);
    assert!(workspace.can_pick_timeframe());
}

#[test]
fn what_an_agent_reads_of_a_chart_names_that_charts_timeframe() {
    let ctx = egui::Context::default();
    let (mut workspace, first, second) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    workspace.focus_chart(second);
    workspace.pick_timeframe(Timeframe::WEEK_1, &ctx);

    assert_eq!(
        workspace.chart_data(first).unwrap().timeframe,
        Timeframe::HOUR_1
    );
    let summaries = workspace.chart_summaries();
    assert_eq!(summaries[0].timeframe, Timeframe::HOUR_1);
    assert_eq!(summaries[1].timeframe, Timeframe::WEEK_1);
}

/// A stock's day closes hours before a crypto day does, though both are daily bars: replaying
/// the stock shows no crypto day that was still forming.
#[test]
fn a_replay_cuts_another_market_grid_on_the_same_timeframe() {
    let ctx = egui::Context::default();
    let (mut workspace, stock, crypto) = rig(&ctx);
    workspace.reload_for_timeframe(Timeframe::DAY_1, &ctx);
    workspace.charts[0].source = DataSource::Yahoo;
    // A Wednesday, 2026-01-07, and the day before it.
    let day = 24 * HOUR;
    let wednesday = 20_460 * day;
    for chart in &mut workspace.charts {
        chart.candles = vec![candle(wednesday - day, 1.0), candle(wednesday, 2.0)];
    }
    workspace
        .replay_command(ReplayCommand::Start {
            chart_id: Some(stock),
            at: ReplayStart::At(wednesday),
        })
        .expect("starts");

    let shown = |id| {
        let data = workspace.chart_data(id).expect("a market chart");
        data.candles.last().map(|bar| bar.open_time)
    };
    assert_eq!(shown(stock), Some(wednesday));
    assert_eq!(shown(crypto), Some(wednesday - day));
}

#[test]
fn the_picker_warns_only_of_charts_a_pick_would_change() {
    let ctx = egui::Context::default();
    let (mut workspace, first, _) = rig(&ctx);
    let reached = |workspace: &ChartWorkspace| {
        workspace
            .charts_a_pick_reaches()
            .map(|chart| chart.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(reached(&workspace).len(), 2);
    workspace.set_sync(UNLINKED, &ctx);
    assert_eq!(reached(&workspace), [first]);
}

/// Puts candles on chart `index` as if the reload after a timeframe change had answered.
fn answer(
    workspace: &mut ChartWorkspace,
    index: usize,
    candles: Vec<degenview_market_core::Kline>,
) {
    let chart = &mut workspace.charts[index];
    chart.drop_request();
    chart.candles = candles;
}

fn series(step: i64, from: i64, to: i64) -> Vec<degenview_market_core::Kline> {
    (from..to).map(|n| candle(n * step, 1.0)).collect()
}

fn start_at(workspace: &mut ChartWorkspace, chart_id: u64, at: i64) {
    workspace
        .replay_command(ReplayCommand::Start {
            chart_id: Some(chart_id),
            at: ReplayStart::At(at),
        })
        .expect("starts");
}

/// 13:00 on an hourly chart is not the daily bar that opens at that day's midnight: that one
/// closes hours later. And a day that is over is the day's last hour, not its first.
#[test]
fn changing_the_replayed_charts_timeframe_keeps_the_moment() {
    let ctx = egui::Context::default();
    let (mut workspace, first, second) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    let day = 24 * HOUR;
    answer(&mut workspace, 0, series(HOUR, 0, 96));
    answer(&mut workspace, 1, series(HOUR, 0, 96));
    start_at(&mut workspace, first, 2 * day + 13 * HOUR);

    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    answer(&mut workspace, 0, series(day, 0, 4));
    workspace.tick_replay();
    assert_eq!(workspace.replay_view().current_ms, Some(day));
    let other = workspace.chart_data(second).unwrap();
    assert!(other.candles.last().unwrap().open_time <= 2 * day + 13 * HOUR);

    workspace.pick_timeframe(Timeframe::HOUR_1, &ctx);
    answer(&mut workspace, 0, series(HOUR, 0, 96));
    workspace.tick_replay();
    assert_eq!(workspace.replay_view().current_ms, Some(day + 23 * HOUR));
}

/// A reload brings the newest candles only. The replay waits for the older ones rather than
/// jumping forward to where they begin and showing every chart what had not happened.
#[test]
fn a_rebase_waits_for_the_history_to_reach_the_replay() {
    let ctx = egui::Context::default();
    let (mut workspace, first, _) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    answer(&mut workspace, 0, series(HOUR, 0, 100));
    start_at(&mut workspace, first, 10 * HOUR);

    let quarter = HOUR / 4;
    workspace.pick_timeframe(Timeframe::MINUTE_15, &ctx);
    // A source with older pages, whose newest candles begin long after the replay.
    workspace.charts[0].source = DataSource::Binance;
    answer(&mut workspace, 0, series(quarter, 2_000, 2_400));
    workspace.tick_replay();
    assert!(workspace.replay_view().preparing, "still waiting");
    assert_eq!(workspace.replay_view().current_ms, Some(10 * HOUR));

    workspace.charts[0].candles = series(quarter, 0, 2_400);
    workspace.tick_replay();
    assert!(!workspace.replay_view().preparing);
    assert_eq!(
        workspace.replay_view().current_ms,
        Some(10 * HOUR + 3 * quarter)
    );
}

#[test]
fn removing_the_replayed_chart_moves_the_replay_to_another() {
    let ctx = egui::Context::default();
    let (mut workspace, first, second) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    workspace.focus_chart(second);
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    answer(&mut workspace, 0, series(HOUR, 0, 96));
    answer(&mut workspace, 1, series(24 * HOUR, 0, 4));
    start_at(&mut workspace, first, 50 * HOUR);

    workspace.remove_chart(first);
    workspace.tick_replay();

    assert_eq!(workspace.replay_timeframe(), Timeframe::DAY_1);
    assert_eq!(workspace.replay_view().symbol.as_deref(), Some("two"));
    assert_eq!(workspace.replay_view().current_ms, Some(24 * HOUR));
}

/// Yahoo stamps a day at UTC midnight and Alpaca at New York's: the same day, and neither may
/// be a day behind because the other's open time is earlier.
#[test]
fn a_replay_cuts_the_same_day_of_two_providers_alike() {
    let ctx = egui::Context::default();
    let (mut workspace, first, second) = rig(&ctx);
    workspace.reload_for_timeframe(Timeframe::DAY_1, &ctx);
    workspace.charts[0].source = DataSource::Yahoo;
    workspace.charts[1].source = DataSource::Alpaca;
    let day = 24 * HOUR;
    // Wednesday 2026-01-07.
    let wednesday = 20_460 * day;
    answer(
        &mut workspace,
        0,
        vec![candle(wednesday - day, 1.0), candle(wednesday, 2.0)],
    );
    answer(
        &mut workspace,
        1,
        vec![
            candle(wednesday - day + 5 * HOUR, 1.0),
            candle(wednesday + 5 * HOUR, 2.0),
        ],
    );
    start_at(&mut workspace, first, wednesday);
    let data = workspace.chart_data(second).unwrap();
    assert_eq!(
        data.candles.last().map(|bar| bar.open_time),
        Some(wednesday + 5 * HOUR)
    );
}

/// Switching the replayed chart's market while it waits or runs never shows what had not
/// happened: the replay re-enters on the new bars at the moment it had reached.
#[test]
fn a_market_change_on_the_replayed_chart_keeps_the_moment() {
    let ctx = egui::Context::default();
    let (mut workspace, first, second) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    let day = 24 * HOUR;
    answer(&mut workspace, 0, series(HOUR, 0, 96));
    answer(&mut workspace, 1, series(HOUR, 0, 96));
    start_at(&mut workspace, first, day + 10 * HOUR);
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    let item = crate::model::watchlist::WatchlistInstrument::new(
        InstrumentId::new(DataSource::DexScreener, "three"),
        "three",
        "three",
    );
    workspace.switch_chart(first, &item, &ctx);
    // Still waiting for the new bars: the other chart sees nothing past the moment.
    let seen = |workspace: &ChartWorkspace| {
        let data = workspace.chart_data(second).unwrap();
        data.candles.last().unwrap().open_time
    };
    assert!(seen(&workspace) <= day + 10 * HOUR);

    answer(&mut workspace, 0, series(day, 0, 4));
    workspace.tick_replay();
    assert_eq!(
        workspace.replay_view().current_ms,
        Some(0),
        "day two is not over"
    );
    assert_eq!(workspace.replay_view().symbol.as_deref(), Some("three"));
    assert!(seen(&workspace) <= day + 10 * HOUR);
}

/// A script alert watches a chart's market on that chart's timeframe, whichever is selected.
#[test]
fn legacy_alert_migration_reads_each_charts_own_timeframe() {
    let ctx = egui::Context::default();
    let (mut workspace, first, second) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    workspace.focus_chart(second);
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    for focus in [first, second] {
        workspace.focus_chart(focus);
        let feeds: Vec<String> = workspace
            .legacy_alert_charts()
            .into_iter()
            .map(|feed| feed.timeframe)
            .collect();
        let expected = [Timeframe::HOUR_1.interval(), Timeframe::DAY_1.interval()];
        assert_eq!(feeds, expected);
    }
}

/// Everything an agent can ask about names the timeframe of what it is about.
#[test]
fn the_mcp_answers_follow_each_charts_timeframe() {
    use crate::host::mcp::chart::{
        chart_candles, session_statistics, set_timeframe, workspace_info,
    };
    let ctx = egui::Context::default();
    let (mut workspace, first, second) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    workspace.focus_chart(second);
    workspace.pick_timeframe(Timeframe::WEEK_1, &ctx);
    answer(&mut workspace, 0, series(HOUR, 0, 48));

    // The focused chart is the weekly one; the hourly one's answers say hourly.
    assert_eq!(workspace_info(&workspace, true).timeframe, "1W");
    let candles = chart_candles(&workspace, first, 10, None).expect("candles");
    assert_eq!(candles.timeframe, "1h");
    let query = crate::mcp::session_stats::Query {
        outcome: crate::model::session_stats::Outcome::DayUp,
        filter: Default::default(),
    };
    let statistics = session_statistics(&workspace, first, &query);
    // Hourly bars are fine enough for a day's statistics; the weekly label would refuse them.
    assert_eq!(statistics.expect("statistics").timeframe, "1h");

    let moved = set_timeframe(&mut workspace, Timeframe::DAY_1, &ctx);
    assert_eq!(
        (moved.timeframe.as_str(), moved.status.as_str()),
        ("1D", "changed")
    );
    assert_eq!(timeframes(&workspace), [Timeframe::DAY_1; 2]);
    assert!(
        !workspace.sync.timeframe,
        "the person's switch stays as it was"
    );
}

/// Runs one frame of `workspace`'s keyboard handling with `events` typed.
fn type_on_chart(workspace: &mut ChartWorkspace, ctx: &egui::Context, events: Vec<egui::Event>) {
    let input = egui::RawInput {
        events,
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| {
        workspace.open_on_typing(ui);
    });
    output.textures_delta.clear();
}

#[test]
fn a_digit_typed_on_the_chart_opens_the_interval_box_and_return_charts_it() {
    let ctx = egui::Context::default();
    let (mut workspace, ..) = rig(&ctx);
    type_on_chart(&mut workspace, &ctx, vec![egui::Event::Text("5".into())]);
    assert!(workspace.interval_jump.is_some());
    let enter = egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let input = egui::RawInput {
        events: vec![enter],
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |_| workspace.show_interval_jump(&ctx));
    output.textures_delta.clear();
    assert!(workspace.interval_jump.is_none());
    assert_eq!(timeframes(&workspace), [Timeframe::parse("5m").unwrap(); 2]);
}

fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

/// Opens the interval box by typing `seed`, then runs one frame of it for each batch of events.
fn use_interval_box(
    workspace: &mut ChartWorkspace,
    ctx: &egui::Context,
    seed: &str,
    frames: Vec<Vec<egui::Event>>,
) {
    let input = egui::RawInput {
        events: vec![egui::Event::Text(seed.into())],
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| {
        workspace.open_on_typing(ui);
        workspace.show_interval_jump(ctx);
    });
    output.textures_delta.clear();
    for events in frames {
        let modifiers = events
            .iter()
            .find_map(|event| match event {
                egui::Event::Key { modifiers, .. } => Some(*modifiers),
                _ => None,
            })
            .unwrap_or_default();
        let mut events = events;
        events.insert(0, egui::Event::ModifiersChanged(modifiers));
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |_| workspace.show_interval_jump(ctx));
        output.textures_delta.clear();
    }
}

fn charted(workspace: &ChartWorkspace) -> String {
    timeframes(workspace)[0].label()
}

#[test]
fn down_and_up_choose_the_unit_return_charts() {
    let ctx = egui::Context::default();
    let (mut workspace, ..) = rig(&ctx);
    let press = |k| vec![key(k, egui::Modifiers::NONE)];
    use_interval_box(
        &mut workspace,
        &ctx,
        "5",
        vec![
            press(egui::Key::ArrowDown),
            press(egui::Key::ArrowDown),
            press(egui::Key::ArrowDown),
            press(egui::Key::ArrowUp),
            press(egui::Key::Enter),
        ],
    );
    assert_eq!(charted(&workspace), "5h");
}

#[test]
fn a_digit_and_return_in_one_frame_chart_the_whole_number() {
    let ctx = egui::Context::default();
    let (mut workspace, ..) = rig(&ctx);
    use_interval_box(
        &mut workspace,
        &ctx,
        "1",
        vec![vec![
            egui::Event::Text("5".into()),
            key(egui::Key::Enter, egui::Modifiers::NONE),
        ]],
    );
    assert!(workspace.interval_jump.is_none());
    assert_eq!(charted(&workspace), "15m");
}

#[test]
fn the_caret_follows_the_typed_digit_whatever_the_box_last_held() {
    let ctx = egui::Context::default();
    let (mut workspace, ..) = rig(&ctx);
    // An empty box leaves the field's caret at the start, and egui remembers it.
    use_interval_box(&mut workspace, &ctx, ",", vec![Vec::new()]);
    workspace.interval_jump = None;
    for _ in 0..2 {
        let mut output = ctx.run_ui(Default::default(), |_| {});
        output.textures_delta.clear();
    }
    let enter = key(egui::Key::Enter, egui::Modifiers::NONE);
    use_interval_box(
        &mut workspace,
        &ctx,
        "1",
        vec![vec![egui::Event::Text("5".into())], vec![enter]],
    );
    assert_eq!(charted(&workspace), "15m");
}

#[test]
fn a_box_left_on_another_tab_does_not_come_back() {
    let ctx = egui::Context::default();
    let (mut left, ..) = rig(&ctx);
    let (mut shown, ..) = rig_numbered(&ctx, 2);
    let before = charted(&left);
    use_interval_box(&mut left, &ctx, "5", vec![Vec::new()]);
    // The other tab is drawn in its place, and opens a box of its own.
    for _ in 0..2 {
        let mut output = ctx.run_ui(Default::default(), |_| {});
        output.textures_delta.clear();
    }
    use_interval_box(&mut shown, &ctx, "7", vec![Vec::new()]);
    assert!(shown.interval_jump.is_some());
    // Back on the first tab.
    let input = egui::RawInput {
        events: vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |_| left.show_interval_jump(&ctx));
    output.textures_delta.clear();
    assert!(left.interval_jump.is_none());
    assert_eq!(charted(&left), before);
}

#[test]
fn return_with_nothing_to_chart_keeps_the_interval_box_up() {
    for (seed, typed) in [(",", None), ("5", Some("x"))] {
        let ctx = egui::Context::default();
        let (mut workspace, ..) = rig(&ctx);
        let before = charted(&workspace);
        let enter = key(egui::Key::Enter, egui::Modifiers::NONE);
        let mut frames: Vec<Vec<egui::Event>> = Vec::new();
        frames.extend(typed.map(|text| vec![egui::Event::Text(text.into())]));
        frames.extend([vec![enter], Vec::new()]);
        use_interval_box(&mut workspace, &ctx, seed, frames);
        assert!(workspace.interval_jump.is_some(), "seed {seed:?}");
        assert_eq!(charted(&workspace), before);
    }
}

#[test]
fn no_key_moves_the_focus_off_the_interval_box() {
    // Pressed on the very next frame, before egui would heed a focus filter.
    for pressed in [egui::Key::Tab, egui::Key::ArrowLeft, egui::Key::ArrowDown] {
        let ctx = egui::Context::default();
        let (mut workspace, ..) = rig(&ctx);
        let press = key(pressed, egui::Modifiers::NONE);
        use_interval_box(&mut workspace, &ctx, "5", vec![vec![press], Vec::new()]);
        assert!(workspace.interval_jump.is_some(), "{pressed:?}");
    }
}

#[test]
fn shift_return_charts_the_timeframe_and_keeps_it_among_the_chips() {
    let ctx = egui::Context::default();
    let (mut workspace, ..) = rig(&ctx);
    let enter = key(egui::Key::Enter, egui::Modifiers::SHIFT);
    use_interval_box(&mut workspace, &ctx, "7", vec![vec![enter]]);
    assert_eq!(charted(&workspace), "7m");
    let store = workspace.store.lock().unwrap();
    assert_eq!(
        *store.pinned_timeframes_cached(),
        [Timeframe::parse("7m").unwrap()]
    );
}

#[test]
fn letters_typed_on_the_chart_leave_the_interval_box_closed() {
    let ctx = egui::Context::default();
    let (mut workspace, ..) = rig(&ctx);
    type_on_chart(&mut workspace, &ctx, vec![egui::Event::Text("h".into())]);
    assert!(workspace.interval_jump.is_none());
}
