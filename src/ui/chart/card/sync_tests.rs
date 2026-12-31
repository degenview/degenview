//! Linked navigation through real pointer events: several charts drawn in one frame, the way the
//! workspace draws them, with the user dragging, scrolling and zooming one of them.

use super::*;
use crate::model::chart::sync::{ChartSyncSettings, SyncHub, TimeAxis};
use crate::model::chart::viewport::{DEFAULT_VISIBLE, HorizontalViewport};
use crate::model::{ChartType, IndicatorConfig, Tool};
use crate::ui::replay::overlay::ReplayChartFrame;
use eframe::egui::Modifiers;

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const T0: i64 = 1_700_000_000_000;

const POSITION: ChartSyncSettings = ChartSyncSettings {
    timeframe: true,
    relinked: false,
    horizontal_position: true,
    horizontal_zoom: false,
    symbol: false,
};
const ZOOM: ChartSyncSettings = ChartSyncSettings {
    timeframe: true,
    relinked: false,
    horizontal_position: false,
    horizontal_zoom: true,
    symbol: false,
};
const BOTH: ChartSyncSettings = ChartSyncSettings {
    timeframe: true,
    relinked: false,
    horizontal_position: true,
    horizontal_zoom: true,
    symbol: false,
};

fn series(start: i64, step: i64, count: usize) -> Vec<Kline> {
    (0..count)
        .map(|index| {
            let close = 100.0 + (index as f64 * 0.3).sin() * 20.0 + index as f64 * 0.1;
            Kline {
                open_time: start + index as i64 * step,
                close_time: start + (index as i64 + 1) * step - 1,
                open: close - 1.0,
                high: close + 2.0,
                low: close - 3.0,
                close,
                volume: 10.0,
            }
        })
        .collect()
}

/// One chart of the layout: its card, its bars and where it sits on the window.
struct Member {
    card: ChartCard,
    candles: Vec<Kline>,
    source: DataSource,
    /// Where the chart is drawn, from its left edge and how wide.
    left: f32,
    width: f32,
    rect: Rect,
}

impl Member {
    fn new(candles: Vec<Kline>, left: f32, width: f32) -> Self {
        let mut card = ChartCard::default();
        card.set_timeframe(Timeframe::HOUR_1);
        Self {
            card,
            candles,
            source: DataSource::Binance,
            left,
            width,
            rect: Rect::NOTHING,
        }
    }
}

/// Charts side by side in one window, linked as the workspace links them.
struct Linked {
    ctx: egui::Context,
    members: Vec<Member>,
    hub: SyncHub,
    settings: ChartSyncSettings,
    time: f64,
}

impl Linked {
    fn new(settings: ChartSyncSettings, members: Vec<Member>) -> Self {
        let mut linked = Self {
            ctx: egui::Context::default(),
            members,
            hub: SyncHub::default(),
            settings,
            time: 0.0,
        };
        for _ in 0..3 {
            linked.frame(Vec::new());
        }
        linked
    }

    /// Two charts of the same bars, one wide and one narrow.
    fn pair(settings: ChartSyncSettings) -> Self {
        let bars = series(T0, HOUR, 800);
        Self::new(
            settings,
            vec![
                Member::new(bars.clone(), 0.0, 700.0),
                Member::new(bars, 710.0, 420.0),
            ],
        )
    }

    fn frame(&mut self, events: Vec<egui::Event>) {
        self.time += 0.016;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1140.0, 520.0))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let (members, hub, settings) = (&mut self.members, &mut self.hub, self.settings);
        let mut output = self.ctx.run_ui(input, |ui| {
            for (index, member) in members.iter_mut().enumerate() {
                let rect = Rect::from_min_size(
                    Pos2::new(member.left, 0.0),
                    Vec2::new(member.width, 520.0),
                );
                ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                    let id = index as u64 + 1;
                    // The workspace's turn for a chart: hear of the others, draw, tell them.
                    member.card.follow_sync(
                        hub,
                        id,
                        settings,
                        ("X", member.source),
                        &member.candles,
                    );
                    let mut frame = DrawingFrame::new(&[], Tool::Cursor, None, 100);
                    let mut replay = ReplayChartFrame {
                        selecting: false,
                        active: false,
                        picked_ms: None,
                        picked_range: None,
                    };
                    let pointer = member.card.body(
                        ui,
                        "BTCUSDT",
                        &member.candles,
                        None,
                        None,
                        PriceScaleMode::Regular,
                        member.source,
                        &IndicatorConfig::default(),
                        None,
                        id,
                        &mut frame,
                        &mut replay,
                    );
                    member.rect = pointer.rect.unwrap_or(Rect::NOTHING);
                    member.card.publish_sync(hub, id, settings);
                });
            }
            hub.end_frame();
        });
        output.textures_delta.clear();
    }

    fn frames(&mut self, count: usize) {
        for _ in 0..count {
            self.frame(Vec::new());
        }
    }

    fn button(at: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    /// A drag by `delta` from `from`, over a few frames, with the button released at the end.
    fn drag(&mut self, from: Pos2, delta: Vec2) {
        self.pull(from, delta);
        // The hand holds still before letting go, so nothing glides on.
        self.frames(8);
        self.frame(vec![Self::button(from + delta, false)]);
        self.frame(Vec::new());
    }

    /// The button down and moved by `delta`, still held.
    fn pull(&mut self, from: Pos2, delta: Vec2) {
        self.frame(vec![egui::Event::PointerMoved(from)]);
        self.frame(vec![Self::button(from, true)]);
        for step in 1..=6 {
            let at = from + delta * (step as f32 / 6.0);
            self.frame(vec![egui::Event::PointerMoved(at)]);
        }
    }

    fn wheel(&mut self, at: Pos2, delta: Vec2) {
        self.frame(vec![egui::Event::PointerMoved(at)]);
        self.frame(vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta,
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
            source: egui::MouseWheelSource::Unknown,
        }]);
        self.frames(4);
    }

    fn in_plot(&self, chart: usize) -> Pos2 {
        let rect = self.members[chart].rect;
        Pos2::new(rect.left() + rect.width() * 0.4, rect.top() + 180.0)
    }

    fn on_price_axis(&self, chart: usize) -> Pos2 {
        let rect = self.members[chart].rect;
        Pos2::new(rect.right() - 20.0, rect.top() + 180.0)
    }

    fn on_time_axis(&self, chart: usize) -> Pos2 {
        let rect = self.members[chart].rect;
        Pos2::new(rect.left() + rect.width() * 0.4, rect.bottom() - 6.0)
    }

    fn view(&self, chart: usize) -> HorizontalViewport {
        self.members[chart].card.horizontal()
    }

    fn set_view(&mut self, chart: usize, visible: usize, right_offset: f64) {
        self.members[chart].card.viewport.horizontal = HorizontalViewport {
            visible,
            right_offset,
        };
    }

    fn range(&self, chart: usize) -> crate::model::chart::sync::TimeRange {
        let member = &self.members[chart];
        TimeAxis::new(&member.candles)
            .range_of(&member.card.horizontal())
            .expect("bars")
    }

    fn slot_width(&self, chart: usize) -> f32 {
        self.members[chart].card.probe.expect("drawn").slot_width
    }

    fn vertical_is_default(&self, chart: usize) -> bool {
        self.members[chart].card.viewport.vertical.is_default()
    }
}

fn near(a: f64, b: f64, tolerance: f64) -> bool {
    (a - b).abs() <= tolerance
}

// MARK: Position

#[test]
fn dragging_a_chart_moves_the_others_to_the_same_time_and_keeps_their_zoom() {
    let mut linked = Linked::pair(POSITION);
    linked.set_view(1, 300, 0.0);
    let own_zoom = linked.view(1).visible;
    linked.drag(linked.in_plot(0), Vec2::new(150.0, 0.0));

    assert!(linked.view(0).right_offset > 0.0, "the dragged chart moved");
    assert_eq!(linked.range(0).right, linked.range(1).right);
    assert_eq!(linked.view(1).visible, own_zoom, "zoom stays its own");
    assert_eq!(linked.view(0).visible, DEFAULT_VISIBLE);
}

#[test]
fn a_glide_after_a_flick_carries_the_other_charts_along() {
    let mut linked = Linked::pair(POSITION);
    let from = linked.in_plot(0);
    linked.pull(from, Vec2::new(150.0, 0.0));
    let held = linked.view(0).right_offset;
    linked.frame(vec![Linked::button(from + Vec2::new(150.0, 0.0), false)]);
    linked.frames(30);

    assert!(linked.view(0).right_offset > held, "it glided");
    assert_eq!(linked.range(0).right, linked.range(1).right);
}

#[test]
fn any_chart_can_lead() {
    let mut linked = Linked::pair(POSITION);
    linked.drag(linked.in_plot(0), Vec2::new(150.0, 0.0));
    let after_first = linked.view(0);
    linked.drag(linked.in_plot(1), Vec2::new(-60.0, 0.0));

    assert!(linked.view(1).right_offset < after_first.right_offset);
    assert_eq!(linked.range(0).right, linked.range(1).right);
    assert_ne!(
        linked.view(0),
        after_first,
        "the first chart followed the second"
    );
}

#[test]
fn dragging_right_shows_older_history_everywhere_and_left_newer() {
    let mut linked = Linked::pair(POSITION);
    linked.drag(linked.in_plot(0), Vec2::new(200.0, 0.0));
    let back = linked.view(1).right_offset;
    assert!(back > 0.0);
    linked.drag(linked.in_plot(0), Vec2::new(-80.0, 0.0));
    assert!(linked.view(1).right_offset < back);
}

#[test]
fn followers_move_while_the_drag_is_under_way_in_the_same_frame() {
    let mut linked = Linked::pair(POSITION);
    let from = linked.in_plot(0);
    linked.frame(vec![egui::Event::PointerMoved(from)]);
    linked.frame(vec![Linked::button(from, true)]);
    let mut previous = linked.view(1).right_offset;
    for step in 1..=8 {
        let at = from + Vec2::new(25.0 * step as f32, 0.0);
        linked.frame(vec![egui::Event::PointerMoved(at)]);
        // The follower is drawn after the leader, so one frame is enough: it never trails.
        assert_eq!(
            linked.range(0).right,
            linked.range(1).right,
            "step {step}: the charts disagree"
        );
        let now = linked.view(1).right_offset;
        assert!(now >= previous, "the follower turned back");
        previous = now;
    }
    assert!(previous > 0.0);
}

#[test]
fn a_chart_drawn_before_the_leader_catches_up_with_the_next_frame() {
    let mut linked = Linked::pair(POSITION);
    linked.drag(linked.in_plot(1), Vec2::new(120.0, 0.0));
    assert_eq!(linked.range(0).right, linked.range(1).right);
}

#[test]
fn with_position_off_charts_pan_alone() {
    let mut linked = Linked::pair(ZOOM);
    linked.drag(linked.in_plot(0), Vec2::new(150.0, 0.0));
    assert!(linked.view(0).right_offset > 0.0);
    assert_eq!(linked.view(1).right_offset, 0.0);

    let mut off = Linked::pair(ChartSyncSettings::UNLINKED);
    off.drag(off.in_plot(0), Vec2::new(150.0, 0.0));
    assert_eq!(off.view(1), HorizontalViewport::default());
}

#[test]
fn a_dragged_chart_is_not_moved_by_the_others() {
    let mut linked = Linked::pair(POSITION);
    let from = linked.in_plot(1);
    linked.frame(vec![egui::Event::PointerMoved(from)]);
    linked.frame(vec![Linked::button(from, true)]);
    for step in 1..=5 {
        linked.frame(vec![egui::Event::PointerMoved(
            from + Vec2::new(30.0 * step as f32, 0.0),
        )]);
    }
    let held = linked.view(1).right_offset;
    // Frames with no new input must not send the leader's own state back to it.
    linked.frames(5);
    assert_eq!(linked.view(1).right_offset, held);
}

// MARK: Zoom

#[test]
fn zooming_with_the_wheel_zooms_the_others_and_keeps_their_position() {
    let mut linked = Linked::pair(ZOOM);
    linked.set_view(1, 200, 25.0);
    linked.frames(2);
    linked.wheel(linked.in_plot(0), Vec2::new(0.0, 80.0));

    let leader = linked.view(0).visible;
    assert_ne!(leader, DEFAULT_VISIBLE, "the wheel zoomed the chart");
    let expected = (200.0 * leader as f64 / DEFAULT_VISIBLE as f64).round() as usize;
    assert!(
        linked.view(1).visible.abs_diff(expected) <= 1,
        "{} bars, expected about {expected}",
        linked.view(1).visible
    );
    assert_eq!(
        linked.view(1).right_offset,
        25.0,
        "no jump to the leader's date"
    );
}

#[test]
fn dragging_the_time_axis_zooms_the_others_too() {
    let mut linked = Linked::pair(ZOOM);
    linked.drag(linked.on_time_axis(0), Vec2::new(80.0, 0.0));
    assert!(linked.view(0).visible < DEFAULT_VISIBLE);
    assert!(linked.view(1).visible < DEFAULT_VISIBLE);
    assert_eq!(linked.view(1).right_offset, 0.0);
}

#[test]
fn zoom_sync_off_leaves_zoom_alone() {
    let mut linked = Linked::pair(POSITION);
    linked.wheel(linked.in_plot(0), Vec2::new(0.0, 80.0));
    assert_ne!(linked.view(0).visible, DEFAULT_VISIBLE);
    assert_eq!(linked.view(1).visible, DEFAULT_VISIBLE);
}

// MARK: Both

#[test]
fn both_linked_the_charts_show_the_same_time_range_whatever_their_width() {
    let mut linked = Linked::pair(BOTH);
    linked.set_view(1, 300, 90.0);
    linked.drag(linked.in_plot(0), Vec2::new(100.0, 0.0));
    linked.wheel(linked.in_plot(0), Vec2::new(0.0, 100.0));

    let (a, b) = (linked.range(0), linked.range(1));
    assert_eq!(a.right, b.right);
    // Equal up to the bar the follower's whole-bar count rounds to.
    assert!(near(a.left, b.left, HOUR as f64));
    assert_eq!(linked.view(0).visible, linked.view(1).visible);
}

#[test]
fn both_linked_equal_charts_have_the_same_perceived_zoom() {
    // Same bars and the same width: matching the range must also match how the bars look.
    let bars = series(T0, HOUR, 800);
    let mut linked = Linked::new(
        BOTH,
        vec![
            Member::new(bars.clone(), 0.0, 560.0),
            Member::new(bars, 570.0, 560.0),
        ],
    );
    linked.wheel(linked.in_plot(0), Vec2::new(0.0, 120.0));
    linked.drag(linked.in_plot(0), Vec2::new(90.0, 0.0));
    linked.frames(2);
    assert!(
        (linked.slot_width(0) - linked.slot_width(1)).abs() < 0.01,
        "{} against {}",
        linked.slot_width(0),
        linked.slot_width(1)
    );
}

#[test]
fn both_linked_a_narrower_chart_shows_the_same_bars_thinner() {
    let mut linked = Linked::pair(BOTH);
    linked.wheel(linked.in_plot(0), Vec2::new(0.0, 100.0));
    linked.frames(2);
    let ratio = linked.slot_width(1) / linked.slot_width(0);
    let widths = 420.0 / 700.0;
    assert!(
        (f64::from(ratio) - widths).abs() < 0.08,
        "bar widths follow the plots: {ratio}"
    );
}

#[test]
fn charts_of_different_timeframes_show_the_same_calendar_period() {
    let hourly = series(T0, HOUR, 400);
    let quarters = series(T0, 15 * MINUTE, 1600);
    let mut linked = Linked::new(
        BOTH,
        vec![
            Member::new(hourly, 0.0, 700.0),
            Member::new(quarters, 710.0, 420.0),
        ],
    );
    linked.drag(linked.in_plot(0), Vec2::new(120.0, 0.0));
    linked.wheel(linked.in_plot(0), Vec2::new(0.0, 60.0));

    let (a, b) = (linked.range(0), linked.range(1));
    assert_eq!(a.right, b.right);
    assert!(near(a.left, b.left, 15.0 * MINUTE as f64));
    assert!(
        linked.view(1).visible > linked.view(0).visible * 3,
        "four times the bars for a quarter of the interval"
    );
}

// MARK: Vertical

#[test]
fn vertical_dragging_stays_on_its_own_chart() {
    let mut linked = Linked::pair(BOTH);
    linked.members[0].card.toggle_price_autoscale();
    let placed = linked.members[0].card.viewport.vertical.manual;
    linked.drag(linked.in_plot(0), Vec2::new(0.0, 80.0));
    assert_ne!(linked.members[0].card.viewport.vertical.manual, placed);
    assert!(linked.vertical_is_default(1));
    assert_eq!(linked.view(1), HorizontalViewport::default());
}

#[test]
fn a_diagonal_drag_carries_only_its_horizontal_part() {
    let mut linked = Linked::pair(BOTH);
    linked.members[0].card.toggle_price_autoscale();
    let placed = linked.members[0].card.viewport.vertical.manual;
    linked.drag(linked.in_plot(0), Vec2::new(120.0, 70.0));
    assert!(
        linked.view(1).right_offset > 0.0,
        "the horizontal part followed"
    );
    assert_ne!(linked.members[0].card.viewport.vertical.manual, placed);
    assert!(linked.vertical_is_default(1), "the vertical part did not");
}

#[test]
fn the_price_axis_never_links() {
    let mut linked = Linked::pair(BOTH);
    linked.drag(linked.on_price_axis(1), Vec2::new(0.0, -80.0));
    assert!(linked.members[1].card.viewport.vertical.zoom > 1.0);
    assert!(linked.vertical_is_default(0));
    assert_eq!(linked.view(0), HorizontalViewport::default());
    assert_eq!(linked.view(1), HorizontalViewport::default());
}

// MARK: Loops, live data and eligibility

#[test]
fn followers_do_not_echo_and_the_sequence_stops_with_the_user() {
    let mut linked = Linked::pair(BOTH);
    linked.drag(linked.in_plot(0), Vec2::new(150.0, 0.0));
    let settled = linked.hub.latest_event().expect("an event").sequence;
    linked.frames(20);
    assert_eq!(
        linked.hub.latest_event().expect("an event").sequence,
        settled,
        "nothing published without input"
    );
    assert_eq!(linked.hub.latest_event().expect("an event").origin, 1);
}

#[test]
fn a_new_bar_is_not_navigation() {
    let mut linked = Linked::pair(BOTH);
    linked.drag(linked.in_plot(0), Vec2::new(150.0, 0.0));
    let settled = linked.hub.latest_event().expect("an event").sequence;
    let (view_a, view_b) = (linked.view(0), linked.view(1));
    for member in &mut linked.members {
        let last = member.candles.last().expect("bars").clone();
        member
            .candles
            .push(series(last.open_time + HOUR, HOUR, 1).remove(0));
    }
    linked.frames(3);
    assert_eq!(
        linked.hub.latest_event().expect("an event").sequence,
        settled
    );
    // The scrolled-back charts keep their bars on screen, as they always did.
    assert_eq!(linked.view(0).right_offset, view_a.right_offset + 1.0);
    assert_eq!(linked.view(1).right_offset, view_b.right_offset + 1.0);
}

#[test]
fn a_bar_arriving_in_the_frame_a_follower_follows_does_not_shift_it() {
    let mut linked = Linked::pair(BOTH);
    linked.set_view(0, DEFAULT_VISIBLE, 200.0);
    linked.set_view(1, DEFAULT_VISIBLE, 200.0);
    linked.frames(2);
    let from = linked.in_plot(0);
    linked.frame(vec![egui::Event::PointerMoved(from)]);
    linked.frame(vec![Linked::button(from, true)]);
    linked.frame(vec![egui::Event::PointerMoved(from + Vec2::new(40.0, 0.0))]);
    for member in &mut linked.members {
        let last = member.candles.last().expect("bars").clone();
        member
            .candles
            .push(series(last.open_time + HOUR, HOUR, 1).remove(0));
    }
    // The leader's event and the new bar reach the follower together.
    linked.frame(vec![egui::Event::PointerMoved(from + Vec2::new(80.0, 0.0))]);
    assert_eq!(linked.range(1), linked.range(0));
}

#[test]
fn a_chart_following_the_newest_bar_does_not_drag_the_others() {
    let mut linked = Linked::pair(BOTH);
    linked.set_view(1, DEFAULT_VISIBLE, 40.0);
    linked.frames(2);
    for member in &mut linked.members {
        let last = member.candles.last().expect("bars").clone();
        member
            .candles
            .push(series(last.open_time + HOUR, HOUR, 1).remove(0));
    }
    linked.frames(3);
    assert!(linked.hub.latest_event().is_none());
    assert_eq!(linked.view(0).right_offset, 0.0);
}

#[test]
fn a_price_based_chart_neither_leads_nor_follows() {
    let bars = series(T0, HOUR, 800);
    let mut linked = Linked::new(
        BOTH,
        vec![
            Member::new(bars.clone(), 0.0, 560.0),
            Member::new(bars.clone(), 570.0, 560.0),
        ],
    );
    linked.members[1].card.appearance_mut().style.chart_type = ChartType::Renko;
    assert!(
        !linked.members[1]
            .card
            .takes_part_in_sync(DataSource::Binance)
    );
    assert!(
        linked.members[0]
            .card
            .takes_part_in_sync(DataSource::Binance)
    );

    linked.drag(linked.in_plot(0), Vec2::new(150.0, 0.0));
    assert!(linked.view(0).right_offset > 0.0);
    assert_eq!(linked.view(1).right_offset, 0.0, "it did not follow");

    let before = linked.hub.latest_event().expect("an event").sequence;
    linked.drag(linked.in_plot(1), Vec2::new(-60.0, 0.0));
    assert_eq!(
        linked.hub.latest_event().expect("an event").sequence,
        before,
        "and it did not lead"
    );
}

#[test]
fn a_chart_with_less_history_follows_as_far_as_it_can() {
    let long = series(T0, HOUR, 2000);
    let short = series(T0 + 1900 * HOUR, HOUR, 100);
    let mut linked = Linked::new(
        POSITION,
        vec![
            Member::new(long, 0.0, 700.0),
            Member::new(short, 710.0, 420.0),
        ],
    );
    // Far back, before the short chart begins.
    linked.drag(linked.in_plot(0), Vec2::new(700.0, 0.0));
    linked.drag(linked.in_plot(0), Vec2::new(700.0, 0.0));
    assert!(linked.view(0).right_offset > 100.0);
    assert_eq!(
        linked.view(1).right_offset,
        80.0,
        "held at its oldest bars, with a screenful of them still in view"
    );
    // The leader was not pushed back to where the follower's data ends.
    assert!(linked.view(0).right_offset > 100.0);
}

/// Frame cost of dragging one chart of a linked layout, against the same layout unlinked:
/// `cargo test --release --lib linked_drag_frame_cost -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement, not a check"]
fn linked_drag_frame_cost_report() {
    for (charts, count) in [(2, 10_000), (4, 10_000), (4, 100_000)] {
        for settings in [ChartSyncSettings::UNLINKED, BOTH] {
            let bars = series(T0, HOUR, count);
            let width = 1100.0 / charts as f32;
            let mut linked = Linked::new(
                settings,
                (0..charts)
                    .map(|index| Member::new(bars.clone(), index as f32 * width, width - 6.0))
                    .collect(),
            );
            linked.frames(3);
            let from = linked.in_plot(0);
            linked.frame(vec![egui::Event::PointerMoved(from)]);
            linked.frame(vec![Linked::button(from, true)]);
            let frames = 60;
            let started = std::time::Instant::now();
            for step in 1..=frames {
                let at = from + Vec2::new(step as f32 * 2.0, step as f32 * 0.3);
                linked.frame(vec![egui::Event::PointerMoved(at)]);
            }
            let per_frame = started.elapsed() / frames;
            let events = linked.hub.latest_event().map_or(0, |event| event.sequence);
            println!(
                "{charts} charts, {count:>7} candles, {}: {per_frame:?} per drag frame, {events} events for {frames} frames",
                if settings.is_linked() {
                    "linked  "
                } else {
                    "unlinked"
                }
            );
        }
    }
}

// MARK: Zoom In

#[test]
fn a_zoom_rectangle_zooms_the_linked_charts_to_the_same_time_range() {
    let mut linked = Linked::pair(BOTH);
    linked.members[0].card.set_zoom_armed(true);
    linked.drag(linked.in_plot(0), Vec2::new(180.0, 120.0));
    assert!(linked.members[0].card.take_zoomed().is_some());
    assert!(linked.view(0).visible < DEFAULT_VISIBLE);

    let (a, b) = (linked.range(0), linked.range(1));
    assert_eq!(a.right, b.right);
    assert!(near(a.left, b.left, HOUR as f64));
    // The price range was the rectangle's on the chart it was drawn on, and nowhere else.
    assert!(!linked.vertical_is_default(0));
    assert!(linked.vertical_is_default(1));
    // The follower never took the tool or a history of its own.
    assert!(!linked.members[1].card.can_zoom_out());
    assert!(linked.members[1].card.take_zoomed().is_none());
}

#[test]
fn a_zoom_rectangle_does_not_touch_unlinked_charts() {
    let mut linked = Linked::pair(ChartSyncSettings::UNLINKED);
    linked.members[0].card.set_zoom_armed(true);
    linked.drag(linked.in_plot(0), Vec2::new(180.0, 120.0));
    assert!(linked.members[0].card.take_zoomed().is_some());
    assert_eq!(linked.view(1), HorizontalViewport::default());
    assert!(linked.vertical_is_default(1));
}

#[test]
fn zoom_out_is_followed_like_any_navigation_and_does_not_echo() {
    let mut linked = Linked::pair(BOTH);
    let before = (linked.view(0), linked.view(1));
    linked.members[0].card.set_zoom_armed(true);
    linked.drag(linked.in_plot(0), Vec2::new(180.0, 120.0));
    assert!(linked.view(1) != before.1, "the follower zoomed");

    linked.members[0].card.zoom_out();
    linked.frames(4);
    assert_eq!(linked.view(0), before.0, "the leader is back exactly");
    let (a, b) = (linked.range(0), linked.range(1));
    assert_eq!(a.right, b.right, "the follower followed the zoom out");
    assert!(near(a.left, b.left, HOUR as f64));
    // Settled: more frames move nothing.
    let settled = (linked.view(0), linked.view(1));
    linked.frames(4);
    assert_eq!((linked.view(0), linked.view(1)), settled);
}

#[test]
fn undoing_a_zoom_moves_the_linked_charts_back_too() {
    let mut linked = Linked::pair(BOTH);
    let before = (linked.view(0), linked.view(1));
    linked.members[0].card.set_zoom_armed(true);
    linked.drag(linked.in_plot(0), Vec2::new(180.0, 120.0));
    let was = linked.members[0].card.take_zoomed().expect("zoomed");
    assert!(linked.view(1) != before.1);

    // What the workspace's Undo does, outside a frame.
    linked.members[0]
        .card
        .apply_view(was, crate::ui::ViewMove::Back)
        .expect("applies");
    linked.frames(4);
    assert_eq!(linked.view(0), before.0);
    let (a, b) = (linked.range(0), linked.range(1));
    assert_eq!(a.right, b.right, "the follower followed the undo");
    assert!(near(a.left, b.left, HOUR as f64));
}

// MARK: Reset chart view

#[test]
fn a_reset_asked_for_outside_the_draw_is_followed_like_the_button() {
    let mut linked = Linked::pair(BOTH);
    linked.set_view(0, 40, 100.0);
    linked.set_view(1, 40, 100.0);
    linked.frames(2);

    // What the menu row and Alt+R do.
    linked.members[0].card.reset_view_for_user();
    linked.frames(4);
    assert_eq!(linked.view(0), HorizontalViewport::default());
    let (a, b) = (linked.range(0), linked.range(1));
    assert_eq!(a.right, b.right, "the follower followed the reset");
    assert!(near(a.left, b.left, HOUR as f64));
}

#[test]
fn a_scroll_to_the_latest_bar_asked_for_outside_the_draw_is_followed() {
    let mut linked = Linked::pair(BOTH);
    linked.set_view(0, 40, 30.0);
    linked.set_view(1, 40, 30.0);
    linked.frames(2);

    // What Alt+Shift+→ does.
    linked.members[0].card.scroll_to_latest_for_user();
    linked.frames(4);
    assert_eq!(
        linked.view(0),
        HorizontalViewport {
            visible: 40,
            right_offset: 0.0
        },
        "the zoom stays"
    );
    let (a, b) = (linked.range(0), linked.range(1));
    assert_eq!(a.right, b.right, "the follower followed the scroll");
    assert!(near(a.left, b.left, HOUR as f64));
}

#[test]
fn a_reset_is_newer_than_a_linked_pan_the_chart_has_not_heard_yet() {
    // After one step of the drag the first chart is still where it started, so the reset changes
    // nothing there is to publish; after six it has been following and the reset moves it back.
    for steps in [1, 6] {
        let mut linked = Linked::pair(BOTH);
        // The second chart is drawn after the first, which hears of a pan a frame later.
        let from = linked.in_plot(1);
        linked.frame(vec![egui::Event::PointerMoved(from)]);
        linked.frame(vec![Linked::button(from, true)]);
        for step in 1..=steps {
            let at = from + Vec2::new(25.0 * step as f32, 0.0);
            linked.frame(vec![egui::Event::PointerMoved(at)]);
        }

        linked.members[0].card.reset_view_for_user();
        let at = from + Vec2::new(25.0 * steps as f32, 0.0);
        // At rest, so the release starts no glide: that would be a newer move than the reset.
        linked.frames(8);
        linked.frame(vec![Linked::button(at, false)]);
        linked.frames(4);
        assert_eq!(linked.view(0), HorizontalViewport::default(), "{steps}");
    }
}

// MARK: Volume Candles

/// [`series`] with quiet stretches and spikes, so the slots are far from even.
fn spiky(start: i64, step: i64, count: usize) -> Vec<Kline> {
    let mut bars = series(start, step, count);
    for (index, bar) in bars.iter_mut().enumerate() {
        let busy = if (index / 37) % 3 == 0 { 6.0 } else { 1.0 };
        let spike = if index % 23 == 0 { 25.0 } else { 1.0 };
        bar.volume = (1.0 + (index % 7) as f64) * busy * spike;
    }
    bars
}

impl Linked {
    /// The times at the left edge of a chart's plot and where its free slots begin, read off
    /// what it drew. `step` is the length of its bars, which have no gaps.
    fn drawn_range(&self, chart: usize, step: i64) -> (f64, f64) {
        let member = &self.members[chart];
        let probe = member.card.probe.expect("drawn");
        let widths = member.card.bar_widths(&member.candles);
        let widths = widths.as_deref();
        let units = |slot: f64| widths.map_or(slot, |widths| widths.units_at(slot));
        let slot = |units: f64| widths.map_or(units, |widths| widths.slot_at(units));
        let first = units(probe.start as f64 - f64::from(probe.lead));
        let across = f64::from(probe.plot.width() / probe.slot_width);
        let reserved = member.card.reserved_slots() as f64;
        let time = |slot: f64| member.candles[0].open_time as f64 + slot * step as f64;
        (time(slot(first)), time(slot(first + across - reserved)))
    }
}

/// Drags and zooms each of two linked charts and checks what both draw: the same right edge after
/// every gesture, and the same whole range after a zoom. A pan alone keeps each chart's own zoom,
/// and uneven slots hold more or fewer bars as it goes.
fn stays_linked(types: [ChartType; 2], steps: [i64; 2]) {
    let [a, b] = steps;
    let mut linked = Linked::new(
        BOTH,
        vec![
            Member::new(spiky(T0, a, (800 * HOUR / a) as usize), 0.0, 700.0),
            Member::new(spiky(T0, b, (800 * HOUR / b) as usize), 710.0, 420.0),
        ],
    );
    for ((member, chart_type), step) in linked.members.iter_mut().zip(types).zip(steps) {
        member.card.set_chart_type(chart_type);
        // The space past the newest bar is counted in the chart's own candles.
        if step != HOUR {
            member.card.set_timeframe(Timeframe::MINUTE_15);
        }
    }
    linked.frames(3);

    for round in 0..8 {
        let leader = round % 2;
        let at = linked.in_plot(leader);
        match round / 2 {
            0 => linked.drag(at, Vec2::new(180.0, 0.0)),
            1 => linked.wheel(at, Vec2::new(0.0, 90.0)),
            2 => linked.drag(linked.on_time_axis(leader), Vec2::new(-60.0, 0.0)),
            _ => linked.drag(at, Vec2::new(-70.0, 0.0)),
        }
        // A wheel zoom eases on both charts; it is where they agree once it has settled.
        linked.time += 0.3;
        linked.frames(2);
        assert!(
            round > 0 || linked.view(0).right_offset > 0.0,
            "{types:?}: nothing scrolled"
        );

        let (left_a, right_a) = linked.drawn_range(0, a);
        let (left_b, right_b) = linked.drawn_range(1, b);
        assert!(
            near(right_a, right_b, MINUTE as f64),
            "{types:?} round {round}: right edges {} bars apart",
            (right_a - right_b) / a as f64
        );
        let zoomed = matches!(round / 2, 1 | 2);
        let alike = types[0] == types[1] && a == b;
        if zoomed || alike {
            // A follower shows a whole number of ordinary slots, which narrow bars share.
            assert!(
                near(left_a, left_b, 1.5 * a.max(b) as f64),
                "{types:?} round {round}: left edges {} bars apart",
                (left_a - left_b) / a.max(b) as f64
            );
        }
    }
}

#[test]
fn volume_candles_and_even_slots_draw_the_same_time_range() {
    use ChartType::{Candles, VolumeCandles};
    stays_linked([VolumeCandles, Candles], [HOUR, HOUR]);
    stays_linked([Candles, VolumeCandles], [HOUR, HOUR]);
    stays_linked([VolumeCandles, VolumeCandles], [HOUR, HOUR]);
    stays_linked([VolumeCandles, Candles], [HOUR, 15 * MINUTE]);
    stays_linked([VolumeCandles, VolumeCandles], [HOUR, 15 * MINUTE]);
}

#[test]
fn a_follower_eases_to_a_leaders_wheel_zoom_but_not_to_its_axis_drag() {
    let mut linked = Linked::new(
        BOTH,
        vec![
            Member::new(series(T0, HOUR, 800), 0.0, 560.0),
            Member::new(series(T0, HOUR, 800), 580.0, 560.0),
        ],
    );
    linked.frames(3);
    let slot = |linked: &Linked| linked.members[1].card.probe.expect("drawn").slot_width;
    let before = slot(&linked);
    let at = linked.in_plot(0);
    linked.wheel(at, Vec2::new(0.0, 90.0));
    // The wheel's frames are 16 ms apart: well inside the 180 ms.
    let middle = slot(&linked);
    linked.time += 0.3;
    linked.frames(2);
    let after = slot(&linked);
    assert!(after > before, "the follower zoomed in");
    assert!(
        middle > before && middle < after,
        "{before} < {middle} < {after}"
    );

    let on_axis = linked.on_time_axis(0);
    linked.drag(on_axis, Vec2::new(-60.0, 0.0));
    let after_drag = slot(&linked);
    assert!(
        linked.members[1].card.wheel_zoom.is_none(),
        "an axis drag moves the follower with it"
    );
    assert!(after_drag < after);
}

#[test]
fn a_linked_chart_follows_a_tight_go_to_and_back() {
    use crate::model::chart::go_to::{GoTo, Moment};
    use degenview_market_core::market::bucket::Grid;

    let mut linked = Linked::pair(BOTH);
    let candles = linked.members[0].candles.clone();
    let target = GoTo::Range {
        from: Moment::At(T0 + 400 * HOUR),
        to: Moment::At(T0 + 402 * HOUR),
    };
    linked.members[0]
        .card
        .go_to(target, &candles, Grid::Utc, Timeframe::HOUR_1);
    linked.frames(20);
    let span = (T0 + 400 * HOUR, T0 + 402 * HOUR);
    assert_eq!(linked.members[0].card.shown_span(&candles), Some(span));
    assert!(linked.view(1).visible < 20, "{:?}", linked.view(1));
    let (first, last) = linked.members[1]
        .card
        .shown_span(&candles)
        .expect("bars on screen");
    assert!(first <= span.0 && last >= span.1, "{first}..{last}");

    // Back to the newest bar, and the follower has its margin again with it.
    linked.members[0].card.reset_view_for_user();
    linked.frames(20);
    assert!(linked.view(1).follows_latest(), "{:?}", linked.view(1));
    assert!(linked.view(1).visible >= 20);
}
