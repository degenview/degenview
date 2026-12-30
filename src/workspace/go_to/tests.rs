use super::*;
use crate::model::chart::go_to::Moment;
use crate::model::{ReplayCommand, ReplayStart};
use crate::workspace::test_support::{candle, empty_workspace};
use degenview_market_core::InstrumentId;

const HOUR: i64 = 3_600_000;
/// 2026-01-01 00:00 UTC.
const START: i64 = 1_767_225_600_000;

/// A 1h Binance chart holding 500 candles from `START`, with nothing on its way.
fn rig() -> (ChartWorkspace, u64) {
    let ctx = egui::Context::default();
    let mut workspace = empty_workspace(1);
    let chart_id = workspace
        .add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx)
        .chart_id;
    workspace.shared_timeframe = Timeframe::HOUR_1;
    let chart = &mut workspace.charts[0];
    chart.inbox = None;
    chart.loading = false;
    chart.candles = (0..500)
        .map(|hour| candle(START + hour * HOUR, 100.0))
        .collect();
    (workspace, chart_id)
}

fn date(ms: i64) -> GoTo {
    GoTo::Date(Moment::At(ms))
}

#[test]
fn a_date_the_chart_holds_moves_it_at_once() {
    let (mut workspace, chart_id) = rig();
    let ctx = egui::Context::default();
    workspace.open_go_to(chart_id);
    workspace.ask_to_go(chart_id, date(START + 100 * HOUR));
    workspace.advance_go_to(&ctx);
    assert!(!workspace.go_to.is_open());
    assert!(workspace.charts[0].chart.scrolled_back() > 300.0);
}

#[test]
fn an_older_date_waits_for_the_history_and_then_moves() {
    let (mut workspace, chart_id) = rig();
    let ctx = egui::Context::default();
    workspace.open_go_to(chart_id);
    workspace.ask_to_go(chart_id, date(START - 100 * HOUR));
    workspace.advance_go_to(&ctx);
    assert!(workspace.go_to.pending.is_some(), "not there yet");
    assert!(workspace.charts[0].seek.is_some(), "history is wanted");

    let older = (1..=200).rev().map(|hour| candle(START - hour * HOUR, 1.0));
    workspace.charts[0].candles.splice(0..0, older);
    workspace.advance_go_to(&ctx);
    assert!(!workspace.go_to.is_open());
    assert_eq!(workspace.charts[0].seek, None, "no more is loaded for it");
    assert!(workspace.charts[0].chart.scrolled_back() > 500.0);
}

#[test]
fn a_date_further_back_than_a_chart_holds_loads_to_the_limit_and_goes_to_the_oldest() {
    let (mut workspace, chart_id) = rig();
    let ctx = egui::Context::default();
    workspace.open_go_to(chart_id);
    // Twenty years of hours is more candles than a chart keeps, though a market that listed
    // later has far fewer: only loading tells.
    workspace.ask_to_go(chart_id, date(START - 20 * 365 * 24 * HOUR));
    workspace.advance_go_to(&ctx);
    assert!(workspace.go_to.pending.is_some(), "history is wanted");

    let full = degenview_market_core::market::history::FULL_CANDLES as i64;
    let older = (1..=full - 500)
        .rev()
        .map(|hour| candle(START - hour * HOUR, 1.0));
    workspace.charts[0].candles.splice(0..0, older);
    workspace.advance_go_to(&ctx);
    assert!(!workspace.go_to.is_open());
    assert!(workspace.charts[0].chart.scrolled_back() > 500.0);
}

#[test]
fn another_layout_puts_the_sheet_away() {
    let (mut workspace, chart_id) = rig();
    workspace.open_go_to(chart_id);
    workspace.ask_to_go(chart_id, date(START - 100 * HOUR));
    workspace.forget_replaced_charts();
    assert!(!workspace.go_to.is_open());
    assert!(workspace.go_to.pending.is_none());
}

#[test]
fn a_change_between_daily_and_intraday_readies_the_sheet_again() {
    let (mut workspace, chart_id) = rig();
    workspace.shared_timeframe = Timeframe::DAY_1;
    workspace.open_go_to(chart_id);
    assert!(workspace.go_to.sheet.is_daily());
    workspace.shared_timeframe = Timeframe::HOUR_1;
    let mut screen = crate::ui::render_tests::Screen::new(egui::vec2(520.0, 760.0));
    screen.run(Vec::new(), |ui| workspace.show_go_to(ui.ctx()));
    assert!(!workspace.go_to.sheet.is_daily());
}

#[test]
fn where_there_is_no_older_history_it_goes_to_the_oldest_bar() {
    let (mut workspace, chart_id) = rig();
    let ctx = egui::Context::default();
    // CoinGecko pages nothing older.
    workspace.charts[0].source = DataSource::CoinGecko;
    workspace.open_go_to(chart_id);
    workspace.ask_to_go(chart_id, date(START - 100 * HOUR));
    workspace.advance_go_to(&ctx);
    assert!(!workspace.go_to.is_open());
    assert!(workspace.charts[0].chart.scrolled_back() > 400.0);
}

#[test]
fn a_change_of_timeframe_gives_the_request_up() {
    let (mut workspace, chart_id) = rig();
    let ctx = egui::Context::default();
    workspace.open_go_to(chart_id);
    workspace.ask_to_go(chart_id, date(START - 100 * HOUR));
    workspace.shared_timeframe = Timeframe::DAY_1;
    workspace.advance_go_to(&ctx);
    assert!(!workspace.go_to.is_open());
    assert_eq!(workspace.charts[0].seek, None);
    assert_eq!(workspace.charts[0].chart.scrolled_back(), 0.0);
}

#[test]
fn the_charts_button_opens_the_sheet_for_its_chart() {
    let (mut workspace, chart_id) = rig();
    workspace.charts[0].chart.press_go_to_for_test();
    workspace.take_go_to_requests();
    assert_eq!(workspace.go_to.open, Some(chart_id));
    assert!(workspace.sheet_over_charts(), "the sheet has the keyboard");
}

#[test]
fn stopping_the_wait_leaves_the_chart_and_loads_nothing_more() {
    let (mut workspace, chart_id) = rig();
    let ctx = egui::Context::default();
    workspace.open_go_to(chart_id);
    workspace.ask_to_go(chart_id, date(START - 100 * HOUR));
    workspace.advance_go_to(&ctx);
    workspace.stop_going();
    assert!(workspace.go_to.is_open(), "the sheet stays");
    assert_eq!(workspace.charts[0].seek, None);

    // A page already on its way arrives afterwards.
    let older = (1..=200).rev().map(|hour| candle(START - hour * HOUR, 1.0));
    workspace.charts[0].candles.splice(0..0, older);
    workspace.advance_go_to(&ctx);
    assert_eq!(workspace.charts[0].chart.scrolled_back(), 0.0);
}

#[test]
fn a_daily_chart_goes_to_the_day_picked() {
    let (mut workspace, chart_id) = rig();
    let ctx = egui::Context::default();
    workspace.shared_timeframe = Timeframe::DAY_1;
    workspace.charts[0].candles = (0..500)
        .map(|day| candle(START + day * 24 * HOUR, 100.0))
        .collect();
    workspace.open_go_to(chart_id);
    workspace.ask_to_go(chart_id, GoTo::Date(Moment::on(2026, 3, 1)));
    workspace.advance_go_to(&ctx);
    assert!(!workspace.go_to.is_open());
    // 1 March is the 60th day of the year.
    assert_eq!(
        workspace.charts[0].chart.bar_marker(),
        Some(START + 59 * 24 * HOUR)
    );
}

#[test]
fn a_replay_goes_to_no_bar_it_has_not_reached() {
    let (mut workspace, chart_id) = rig();
    let ctx = egui::Context::default();
    workspace
        .replay_command(ReplayCommand::Start {
            chart_id: Some(chart_id),
            at: ReplayStart::At(START + 300 * HOUR),
        })
        .expect("a replay");
    for (asked, landed) in [(100, 100), (450, 300)] {
        workspace.open_go_to(chart_id);
        workspace.ask_to_go(chart_id, date(START + asked * HOUR));
        workspace.advance_go_to(&ctx);
        assert_eq!(
            workspace.charts[0].chart.bar_marker(),
            Some(START + landed * HOUR),
            "asked for bar {asked}"
        );
    }
}

/// The week of Labor Day 2026 is stamped on its Monday, and first trades on the Tuesday.
#[test]
fn a_stocks_holiday_week_is_asked_by_its_first_trading_day() {
    let ctx = egui::Context::default();
    let mut workspace = empty_workspace(1);
    let chart_id = workspace
        .add_chart_for(&InstrumentId::new(DataSource::YahooFinance, "AAPL"), &ctx)
        .chart_id;
    workspace.shared_timeframe = Timeframe::WEEK_1;
    let chart = &mut workspace.charts[0];
    chart.inbox = None;
    chart.loading = false;
    // 2026-09-07 00:00 UTC.
    let labor_day = START + 249 * 24 * HOUR;
    chart.candles = vec![candle(labor_day, 100.0)];
    workspace.open_go_to(chart_id);
    assert_eq!(workspace.go_to.sheet.latest_ms, Some(labor_day + 24 * HOUR));
}
