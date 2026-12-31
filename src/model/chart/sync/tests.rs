use super::*;
use crate::model::chart::viewport::{BarAxis, MIN_VISIBLE};
use degenview_market::ports::fakes::Rig;
use degenview_market::venue::candles::CandleRequest;
use degenview_market::venues::Venues;
use degenview_market_core::calendar::days_from_civil;
use degenview_market_core::market::bucket::{Calendar, Grid};
use degenview_market_core::{DataSource, TimeUnit, VenueSymbol};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
/// A Monday midnight, UTC.
const T0: i64 = 1_704_067_200_000;

/// `count` bars `step` long starting at `start`.
fn bars(start: i64, step: i64, count: usize) -> Vec<Kline> {
    (0..count as i64)
        .map(|index| bar(start + index * step, step))
        .collect()
}

fn bar(open_time: i64, step: i64) -> Kline {
    Kline {
        open_time,
        close_time: open_time + step - 1,
        open: 1.0,
        high: 2.0,
        low: 0.5,
        close: 1.5,
        volume: 1.0,
    }
}

/// `count` bars `step` apart that close the instant they open, as a prediction market's price
/// points or a raw pool trade do.
fn points(start: i64, step: i64, count: usize) -> Vec<Kline> {
    (0..count as i64)
        .map(|index| Kline {
            close_time: start + index * step,
            ..bar(start + index * step, step)
        })
        .collect()
}

/// `count` daily bars that skip every Saturday and Sunday.
fn weekdays(count: usize) -> Vec<Kline> {
    (0..)
        .map(|day| T0 + day * DAY)
        .filter(|time| ((time - T0) / DAY) % 7 < 5)
        .take(count)
        .map(|time| bar(time, DAY))
        .collect()
}

fn view(visible: usize, right_offset: f64) -> HorizontalViewport {
    HorizontalViewport {
        visible,
        right_offset,
    }
}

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

/// The change a leader's navigation from `before` to `after` makes.
fn change(
    data: &[Kline],
    before: &HorizontalViewport,
    after: &HorizontalViewport,
) -> HorizontalChange {
    HorizontalChange::between(before, after, &TimeAxis::new(data)).expect("something changed")
}

fn follower(
    settings: ChartSyncSettings,
    change: &HorizontalChange,
    data: &[Kline],
    current: &HorizontalViewport,
) -> Followed {
    let zoom = change.zoom.map(|zoom| ZoomFollow {
        factor: zoom.to as f64 / zoom.from as f64,
        start_visible: current.visible,
    });
    follow(settings, change, zoom, &TimeAxis::new(data), current)
}

fn right_time(data: &[Kline], view: &HorizontalViewport) -> f64 {
    TimeAxis::new(data).range_of(view).expect("bars").right
}

// MARK: Time axis

#[test]
fn the_time_scale_round_trips_inside_and_beyond_the_bars() {
    let data = bars(T0, HOUR, 50);
    let axis = TimeAxis::new(&data);
    for x in [-30.0, -0.5, 0.0, 0.25, 7.0, 31.75, 49.99, 50.0, 53.5, 90.0] {
        let time = axis.time_at(x).expect("time");
        let back = axis.x_at(time).expect("x");
        assert!((back - x).abs() < 1e-9, "{x} came back as {back}");
    }
}

#[test]
fn the_end_of_the_newest_bar_is_the_edge_of_the_data() {
    let data = bars(T0, HOUR, 10);
    let axis = TimeAxis::new(&data);
    assert_eq!(axis.time_at(10.0), Some((T0 + 10 * HOUR) as f64));
    assert_eq!(axis.time_at(0.0), Some(T0 as f64));
}

#[test]
fn empty_space_continues_at_the_length_of_the_edge_bars() {
    let data = bars(T0, HOUR, 10);
    let axis = TimeAxis::new(&data);
    assert_eq!(axis.time_at(12.0), Some((T0 + 12 * HOUR) as f64));
    assert_eq!(axis.time_at(-3.0), Some((T0 - 3 * HOUR) as f64));
}

#[test]
fn bars_that_close_as_they_open_last_as_long_as_their_spacing() {
    let data = points(T0, HOUR, 10);
    let axis = TimeAxis::new(&data);
    assert_eq!(axis.time_at(10.0), Some((T0 + 10 * HOUR) as f64));
    assert_eq!(axis.time_at(13.0), Some((T0 + 13 * HOUR) as f64));
    assert_eq!(axis.time_at(-3.0), Some((T0 - 3 * HOUR) as f64));
    for x in [-30.0, -0.5, 0.0, 0.25, 7.0, 9.99, 10.0, 53.5] {
        let time = axis.time_at(x).expect("time");
        let back = axis.x_at(time).expect("x");
        assert!((back - x).abs() < 1e-9, "{x} came back as {back}");
    }
}

#[test]
fn a_line_runs_on_past_either_end_at_its_usual_spacing() {
    // A gap after the oldest point, and a newest one stamped when it was taken.
    let data = [0, 15, 20, 25, 30, 38]
        .map(|minute| T0 + minute * MINUTE)
        .map(|open_time| Kline {
            close_time: open_time,
            ..bar(open_time, 1)
        });
    let axis = TimeAxis::new(&data);
    assert_eq!(axis.time_at(-1.0), Some((T0 - 5 * MINUTE) as f64));
    assert_eq!(axis.time_at(6.0), Some((T0 + 43 * MINUTE) as f64));
    assert_eq!(axis.time_at(7.0), Some((T0 + 48 * MINUTE) as f64));
    let mut last = f64::NEG_INFINITY;
    for step in -8..30 {
        let time = axis.time_at(f64::from(step) * 0.5).expect("time");
        assert!(time > last, "time stalled or reversed");
        last = time;
    }
}

#[test]
fn a_single_point_still_has_a_time_scale() {
    let data = points(T0, HOUR, 1);
    let axis = TimeAxis::new(&data);
    assert_eq!(axis.time_at(1.0), Some((T0 + 1) as f64));
    assert_eq!(axis.x_at((T0 + 1) as f64), Some(1.0));
}

#[test]
fn a_bar_with_a_real_close_keeps_its_own_length() {
    let data = bars(T0, HOUR, 10);
    let axis = TimeAxis::new(&data);
    assert_eq!(axis.span(9), HOUR as f64);
}

#[test]
fn a_gap_in_the_data_is_one_slot_and_time_never_runs_backwards() {
    let data = weekdays(30);
    let axis = TimeAxis::new(&data);
    let mut last = f64::NEG_INFINITY;
    let mut x = -2.0;
    while x < 34.0 {
        let time = axis.time_at(x).expect("time");
        assert!(time > last, "time stalled or reversed at {x}");
        let back = axis.x_at(time).expect("x");
        assert!((back - x).abs() < 1e-9);
        last = time;
        x += 0.125;
    }
    // Friday's slot covers the weekend: the next bar is Monday.
    assert_eq!(axis.time_at(5.0), Some((T0 + 7 * DAY) as f64));
}

#[test]
fn an_empty_chart_has_no_time_scale() {
    let axis = TimeAxis::new(&[]);
    assert_eq!(axis.time_at(0.0), None);
    assert_eq!(axis.x_at(1.0), None);
    assert_eq!(axis.range_of(&view(120, 0.0)), None);
}

#[test]
fn charts_of_different_timeframes_agree_on_the_present() {
    let hourly = bars(T0, HOUR, 200);
    let quarter = bars(T0 + 100 * HOUR, 15 * MINUTE, 400);
    // Both end at the same instant: T0 + 200 h.
    let a = TimeAxis::new(&hourly)
        .range_of(&view(50, 0.0))
        .expect("range");
    let b = TimeAxis::new(&quarter)
        .range_of(&view(50, 0.0))
        .expect("range");
    assert_eq!(a.right, b.right);
}

// MARK: Detecting a change

#[test]
fn nothing_shared_changed_when_the_viewport_did_not() {
    let data = bars(T0, HOUR, 200);
    let same = view(120, 4.0);
    assert!(HorizontalChange::between(&same, &same, &TimeAxis::new(&data)).is_none());
}

#[test]
fn a_zoom_keeps_the_right_edge_and_is_not_a_move() {
    let data = bars(T0, HOUR, 500);
    let change = change(&data, &view(120, 10.0), &view(60, 10.0));
    assert!(!change.moved);
    assert_eq!(change.zoom, Some(Zoom { from: 120, to: 60 }));
}

#[test]
fn a_pan_is_a_move_without_a_zoom() {
    let data = bars(T0, HOUR, 500);
    let change = change(&data, &view(120, 0.0), &view(120, 3.5));
    assert!(change.moved);
    assert_eq!(change.zoom, None);
    assert!(!change.latest);
}

#[test]
fn the_newest_bar_is_flagged() {
    let data = bars(T0, HOUR, 500);
    assert!(change(&data, &view(120, 8.0), &view(120, 0.0)).latest);
}

// MARK: Position

#[test]
fn position_sync_puts_followers_at_the_same_time_and_keeps_their_zoom() {
    let leader = bars(T0, HOUR, 400);
    let other = bars(T0, 15 * MINUTE, 1600);
    let panned = change(&leader, &view(100, 0.0), &view(100, 24.0));

    let followed = follower(POSITION, &panned, &other, &view(300, 0.0));
    assert_eq!(followed.viewport.visible, 300, "zoom is the follower's own");
    assert!(followed.reached);
    assert_eq!(
        right_time(&other, &followed.viewport),
        right_time(&leader, &view(100, 24.0)),
        "24 hourly bars back is 96 quarter-hour bars back"
    );
    assert!((followed.viewport.right_offset - 96.0).abs() < 1e-9);
}

#[test]
fn position_sync_works_in_both_directions() {
    let a = bars(T0, HOUR, 400);
    let b = bars(T0, 15 * MINUTE, 1600);
    let from_b = change(&b, &view(300, 0.0), &view(300, 40.0));
    let on_a = follower(POSITION, &from_b, &a, &view(100, 0.0));
    assert!((on_a.viewport.right_offset - 10.0).abs() < 1e-9);
}

#[test]
fn dragging_right_pulls_followers_back_in_time_and_left_forward() {
    let data = bars(T0, HOUR, 400);
    let target = view(100, 20.0);
    let back = follower(
        POSITION,
        &change(&data, &view(100, 0.0), &view(100, 30.0)),
        &data,
        &target,
    );
    let forward = follower(
        POSITION,
        &change(&data, &view(100, 30.0), &view(100, 10.0)),
        &data,
        &target,
    );
    assert!(back.viewport.right_offset > target.right_offset);
    assert!(forward.viewport.right_offset < target.right_offset);
}

#[test]
fn followers_keep_a_fraction_of_a_bar() {
    let leader = bars(T0, HOUR, 400);
    let other = bars(T0, 30 * MINUTE, 800);
    let panned = change(&leader, &view(100, 0.0), &view(100, 3.3));
    let followed = follower(POSITION, &panned, &other, &view(100, 0.0));
    assert!((followed.viewport.right_offset - 6.6).abs() < 1e-9);
}

#[test]
fn a_smooth_pan_moves_every_follower_smoothly_even_across_a_weekend() {
    let leader = bars(T0, HOUR, 24 * 40);
    let other = weekdays(30);
    let mut last = f64::NEG_INFINITY;
    let mut previous = view(100, 0.0);
    for step in 1..=600 {
        let next = view(100, f64::from(step) * 0.25);
        let panned = change(&leader, &previous, &next);
        let followed = follower(POSITION, &panned, &other, &view(20, 0.0));
        assert!(
            followed.viewport.right_offset >= last,
            "the follower turned back at step {step}"
        );
        last = followed.viewport.right_offset;
        previous = next;
    }
}

#[test]
fn position_sync_off_leaves_followers_alone() {
    let data = bars(T0, HOUR, 400);
    let panned = change(&data, &view(100, 0.0), &view(100, 24.0));
    let current = view(100, 3.0);
    for settings in [ChartSyncSettings::UNLINKED, ZOOM] {
        let followed = follower(settings, &panned, &data, &current);
        assert_eq!(followed.viewport, current);
    }
}

#[test]
fn the_newest_bar_sends_followers_to_theirs() {
    let leader = bars(T0, HOUR, 400);
    // Ends earlier: its newest bar is not at the leader's time.
    let other = bars(T0, HOUR, 380);
    let home = change(&leader, &view(100, 30.0), &view(100, 0.0));
    let followed = follower(POSITION, &home, &other, &view(100, 25.0));
    assert_eq!(followed.viewport.right_offset, 0.0);
}

#[test]
fn space_past_the_newest_bar_is_followed_in_time() {
    let leader = bars(T0, HOUR, 400);
    let other = bars(T0, 15 * MINUTE, 1600);
    let panned = change(&leader, &view(100, 0.0), &view(100, -5.0));
    let followed = follower(POSITION, &panned, &other, &view(100, 0.0));
    assert!((followed.viewport.right_offset + 20.0).abs() < 1e-9);
    assert!(followed.reached);
}

#[test]
fn a_chart_with_less_history_stops_at_its_oldest_bars_and_says_so() {
    let leader = bars(T0, HOUR, 1000);
    let short = bars(T0 + 900 * HOUR, HOUR, 100);
    let panned = change(&leader, &view(100, 0.0), &view(100, 700.0));
    let followed = follower(POSITION, &panned, &short, &view(60, 0.0));
    assert!(!followed.reached);
    assert_eq!(
        followed.viewport.right_offset,
        (100 - MIN_VISIBLE) as f64,
        "held at its oldest bars, never past them"
    );
    assert_eq!(followed.viewport.visible, 60);
}

#[test]
fn a_chart_that_was_short_catches_up_once_older_bars_arrive() {
    let leader = bars(T0, HOUR, 1000);
    let short = bars(T0 + 900 * HOUR, HOUR, 100);
    let longer = bars(T0 + 200 * HOUR, HOUR, 800);
    let mut hub = SyncHub::default();
    let mut other = view(60, 0.0);
    hub.publish(1, change(&leader, &view(100, 0.0), &view(100, 700.0)));
    assert!(hub.deliver(2, POSITION, &TimeAxis::new(&short), &mut other));
    // Nothing new to say, but the follower is still short of the leader's time.
    assert!(hub.deliver(2, POSITION, &TimeAxis::new(&longer), &mut other));
    assert_eq!(
        right_time(&longer, &other),
        right_time(&leader, &view(100, 700.0))
    );
    // Now it has arrived: no more work.
    assert!(!hub.deliver(2, POSITION, &TimeAxis::new(&longer), &mut other));
}

#[test]
fn a_chart_of_points_that_ends_early_is_followed_at_its_own_spacing() {
    let leader = bars(T0, HOUR, 400);
    let market = points(T0, HOUR, 300);
    // The leader looks at hours 280..380; the market's data ends at 300.
    let zoomed = change(&leader, &view(60, 20.0), &view(100, 20.0));
    let followed = follower(BOTH, &zoomed, &market, &view(120, 0.0));
    assert_eq!(followed.viewport, view(100, -80.0));
}

#[test]
fn panning_past_the_newest_bar_is_followed_by_a_chart_of_points() {
    let leader = bars(T0, HOUR, 400);
    let market = points(T0, HOUR, 400);
    let panned = change(&leader, &view(100, 0.0), &view(100, -10.0));
    let followed = follower(POSITION, &panned, &market, &view(100, 0.0));
    assert_eq!(followed.viewport.right_offset, -10.0);
    let back = change(&market, &view(100, 0.0), &view(100, -10.0));
    let followed = follower(POSITION, &back, &leader, &view(100, 0.0));
    assert_eq!(followed.viewport.right_offset, -10.0);
}

#[test]
fn sessions_follow_a_round_the_clock_chart_across_weekends_both_ways() {
    let crypto = bars(T0, DAY, 60);
    let stock = weekdays(40);
    // Four weeks of crypto, ending on a Thursday: twenty sessions.
    let from_crypto = change(&crypto, &view(20, 8.0), &view(28, 8.0));
    let followed = follower(BOTH, &from_crypto, &stock, &view(100, 0.0));
    assert_eq!(followed.viewport, view(20, 2.0));
    // And the sessions' twenty are four calendar weeks.
    let from_stock = change(&stock, &view(30, 2.0), &view(20, 2.0));
    let followed = follower(BOTH, &from_stock, &crypto, &view(100, 0.0));
    assert_eq!(followed.viewport, view(28, 8.0));
}

#[test]
fn a_chart_with_no_bars_is_left_alone() {
    let data = bars(T0, HOUR, 400);
    let panned = change(&data, &view(100, 0.0), &view(100, 24.0));
    let followed = follower(BOTH, &panned, &[], &view(100, 0.0));
    assert_eq!(followed.viewport, view(100, 0.0));
}

// MARK: Zoom

#[test]
fn zoom_sync_scales_followers_by_the_same_factor_and_keeps_their_position() {
    let a = bars(T0, HOUR, 600);
    let b = bars(T0 + 100 * HOUR, 15 * MINUTE, 2000);
    let zoomed = change(&a, &view(100, 40.0), &view(50, 40.0));
    let followed = follower(ZOOM, &zoomed, &b, &view(300, 12.5));
    assert_eq!(followed.viewport.visible, 150);
    assert_eq!(
        followed.viewport.right_offset, 12.5,
        "no jump to the leader's date"
    );
}

#[test]
fn zoom_sync_off_leaves_followers_alone() {
    let data = bars(T0, HOUR, 600);
    let zoomed = change(&data, &view(100, 0.0), &view(50, 0.0));
    let current = view(300, 12.0);
    for settings in [ChartSyncSettings::UNLINKED, POSITION] {
        assert_eq!(
            follower(settings, &zoomed, &data, &current).viewport,
            current
        );
    }
}

#[test]
fn zooming_out_widens_followers() {
    let data = bars(T0, HOUR, 900);
    let zoomed = change(&data, &view(100, 0.0), &view(200, 0.0));
    assert_eq!(
        follower(ZOOM, &zoomed, &data, &view(80, 0.0))
            .viewport
            .visible,
        160
    );
}

#[test]
fn zoom_stays_inside_what_a_follower_can_show() {
    let data = bars(T0, HOUR, 90);
    let zoomed = change(&data, &view(100, 0.0), &view(20, 0.0));
    let followed = follower(ZOOM, &zoomed, &data, &view(30, 0.0));
    assert_eq!(followed.viewport.visible, MIN_VISIBLE);
}

#[test]
fn both_linked_followers_show_the_leaders_time_range() {
    let leader = bars(T0, HOUR, 600);
    let other = bars(T0, 15 * MINUTE, 2400);
    let zoomed = change(&leader, &view(100, 30.0), &view(48, 30.0));
    let followed = follower(BOTH, &zoomed, &other, &view(300, 500.0));
    let shown = TimeAxis::new(&other)
        .range_of(&followed.viewport)
        .expect("range");
    let wanted = TimeAxis::new(&leader)
        .range_of(&view(48, 30.0))
        .expect("range");
    assert_eq!(shown.right, wanted.right);
    assert_eq!(shown.left, wanted.left, "48 hours is 192 quarter-hours");
    assert_eq!(followed.viewport.visible, 192);
}

#[test]
fn both_linked_the_range_matches_whatever_the_widths_since_it_is_in_time() {
    // The viewport has no pixels in it: a narrow follower shows the same bars, just thinner.
    let leader = bars(T0, HOUR, 600);
    let zoomed = change(&leader, &view(100, 0.0), &view(40, 0.0));
    let followed = follower(BOTH, &zoomed, &leader, &view(100, 0.0));
    assert_eq!(followed.viewport, view(40, 0.0));
}

#[test]
fn both_linked_a_range_over_a_weekend_is_matched_in_time_not_in_bars() {
    let leader = bars(T0, DAY, 400);
    let sessions = weekdays(300);
    let zoomed = change(&leader, &view(70, 0.0), &view(35, 0.0));
    let followed = follower(BOTH, &zoomed, &sessions, &view(100, 0.0));
    // 35 calendar days hold 25 weekdays.
    assert_eq!(followed.viewport.visible, 25);
}

#[test]
fn both_linked_a_pan_moves_position_without_touching_zoom() {
    let data = bars(T0, HOUR, 600);
    let panned = change(&data, &view(100, 0.0), &view(100, 10.0));
    let followed = follower(BOTH, &panned, &data, &view(300, 0.0));
    assert_eq!(followed.viewport, view(300, 10.0));
}

#[test]
fn at_the_newest_bar_the_span_ends_where_the_follower_does() {
    let leader = bars(T0, HOUR, 400);
    // The follower's data ended two days ago: its newest bar is not at the leader's time.
    let stale = bars(T0, HOUR, 352);
    let zoomed = change(&leader, &view(60, 0.0), &view(100, 0.0));
    assert!(zoomed.latest);
    let followed = follower(BOTH, &zoomed, &stale, &view(120, 5.0));
    assert_eq!(followed.viewport, view(52, 0.0));
}

#[test]
fn a_follower_that_cannot_show_the_whole_range_has_not_arrived() {
    let leader = bars(T0, HOUR, 1000);
    let short = bars(T0 + 920 * HOUR, HOUR, 80);
    let zoomed = change(&leader, &view(100, 0.0), &view(300, 0.0));
    let followed = follower(BOTH, &zoomed, &short, &view(100, 0.0));
    assert!(!followed.reached);
    assert_eq!(followed.viewport.visible, 120, "the most it can show");
}

#[test]
fn a_follower_that_was_short_of_history_zooms_out_once_older_bars_arrive() {
    let leader = bars(T0, HOUR, 1000);
    let short = bars(T0 + 920 * HOUR, HOUR, 80);
    let longer = bars(T0 + 600 * HOUR, HOUR, 400);
    let mut hub = SyncHub::default();
    let mut other = view(100, 0.0);
    hub.publish(1, change(&leader, &view(100, 0.0), &view(300, 0.0)));
    assert!(hub.deliver(2, BOTH, &TimeAxis::new(&short), &mut other));
    assert_eq!(other.visible, 120);
    assert!(hub.deliver(2, BOTH, &TimeAxis::new(&longer), &mut other));
    assert_eq!(other, view(300, 0.0));
    assert!(!hub.deliver(2, BOTH, &TimeAxis::new(&longer), &mut other));
}

#[test]
fn a_reset_with_both_linked_returns_every_chart_to_the_newest_bars() {
    let data = bars(T0, HOUR, 600);
    let reset = change(&data, &view(30, 200.0), &HorizontalViewport::default());
    let followed = follower(BOTH, &reset, &data, &view(300, 70.0));
    assert_eq!(followed.viewport.right_offset, 0.0);
    assert_eq!(followed.viewport.visible, 120);
}

// MARK: Hub

fn pan_by(offset: f64) -> HorizontalChange {
    let data = bars(T0, HOUR, 600);
    change(&data, &view(100, 0.0), &view(100, offset))
}

#[test]
fn the_leader_never_follows_itself() {
    let data = bars(T0, HOUR, 600);
    let mut hub = SyncHub::default();
    hub.publish(1, pan_by(10.0));
    let mut leader = view(100, 10.0);
    assert!(!hub.deliver(1, BOTH, &TimeAxis::new(&data), &mut leader));
    assert_eq!(leader, view(100, 10.0));
}

#[test]
fn every_follower_applies_an_event_once() {
    let data = bars(T0, HOUR, 600);
    let mut hub = SyncHub::default();
    hub.publish(1, pan_by(10.0));
    let mut b = view(100, 0.0);
    assert!(hub.deliver(2, POSITION, &TimeAxis::new(&data), &mut b));
    // The user then drags the follower's chart by hand: the event is not replayed over it.
    b.right_offset = 55.0;
    assert!(!hub.deliver(2, POSITION, &TimeAxis::new(&data), &mut b));
    assert_eq!(b.right_offset, 55.0);
    let mut c = view(100, 0.0);
    assert!(hub.deliver(3, POSITION, &TimeAxis::new(&data), &mut c));
    assert_eq!(b.visible, c.visible);
}

#[test]
fn sequences_grow_and_the_newest_event_wins() {
    let mut hub = SyncHub::default();
    hub.publish(1, pan_by(10.0));
    let first = hub.latest_event().expect("event").sequence;
    hub.publish(3, pan_by(20.0));
    let second = *hub.latest_event().expect("event");
    assert!(second.sequence > first);
    assert_eq!(second.origin, 3, "any chart may lead next");
    let data = bars(T0, HOUR, 600);
    let mut a = view(100, 0.0);
    assert!(hub.deliver(1, POSITION, &TimeAxis::new(&data), &mut a));
    assert_eq!(a.right_offset, 20.0);
}

#[test]
fn a_follower_that_moved_because_it_followed_publishes_nothing() {
    // Following edits the viewport before the frame's own input is looked at, so the frame sees
    // no change: the chart's own diff stays empty.
    let data = bars(T0, HOUR, 600);
    let mut hub = SyncHub::default();
    hub.publish(1, pan_by(10.0));
    let mut b = view(100, 0.0);
    hub.deliver(2, POSITION, &TimeAxis::new(&data), &mut b);
    let at_frame_start = b;
    assert!(HorizontalChange::between(&at_frame_start, &b, &TimeAxis::new(&data)).is_none());
    assert_eq!(hub.latest_event().expect("event").origin, 1);
}

#[test]
fn a_chart_still_loading_hears_the_pan_made_meanwhile() {
    let data = bars(T0, HOUR, 600);
    let mut hub = SyncHub::default();
    let mut loading = view(100, 0.0);
    hub.publish(1, pan_by(10.0));
    assert!(!hub.deliver(2, BOTH, &TimeAxis::new(&[]), &mut loading));
    assert_eq!(loading, view(100, 0.0));
    assert!(hub.deliver(2, BOTH, &TimeAxis::new(&data), &mut loading));
    assert_eq!(loading.right_offset, 10.0);
}

#[test]
fn a_pan_missed_while_loading_is_superseded_by_a_newer_one() {
    let data = bars(T0, HOUR, 600);
    let mut hub = SyncHub::default();
    let mut loading = view(100, 0.0);
    hub.publish(1, pan_by(10.0));
    hub.deliver(2, BOTH, &TimeAxis::new(&[]), &mut loading);
    hub.publish(3, pan_by(30.0));
    hub.deliver(2, BOTH, &TimeAxis::new(&data), &mut loading);
    assert_eq!(loading.right_offset, 30.0);
}

#[test]
fn unlinked_charts_do_not_follow() {
    let data = bars(T0, HOUR, 600);
    let mut hub = SyncHub::default();
    hub.publish(1, pan_by(10.0));
    let mut b = view(100, 0.0);
    assert!(!hub.deliver(
        2,
        ChartSyncSettings::UNLINKED,
        &TimeAxis::new(&data),
        &mut b
    ));
    assert_eq!(b, view(100, 0.0));
}

#[test]
fn turning_a_setting_on_changes_nothing_until_the_next_navigation() {
    let data = bars(T0, HOUR, 600);
    let mut hub = SyncHub::default();
    hub.publish(1, pan_by(10.0));
    let mut b = view(100, 0.0);
    // An event from before the link was made is dropped by the reset the toggle performs.
    hub.reset();
    assert!(!hub.deliver(2, BOTH, &TimeAxis::new(&data), &mut b));
    assert_eq!(b, view(100, 0.0));
}

#[test]
fn a_burst_of_zooming_does_not_accumulate_rounding() {
    let data = bars(T0, HOUR, 2000);
    let mut hub = SyncHub::default();
    let axis = TimeAxis::new(&data);
    let mut follower_view = view(333, 7.0);
    let mut leader = 120;
    // The leader zooms out a bar at a time over many frames.
    while leader < 240 {
        let before = view(leader, 0.0);
        leader += 1;
        hub.publish(1, change(&data, &before, &view(leader, 0.0)));
        hub.deliver(2, ZOOM, &axis, &mut follower_view);
        hub.end_frame();
    }
    // Exactly what one big zoom of the same factor gives.
    assert_eq!(
        follower_view.visible,
        (333.0_f64 * 240.0 / 120.0).round() as usize
    );
    assert_eq!(follower_view.right_offset, 7.0);
}

#[test]
fn a_zoom_burst_ends_with_the_first_frame_that_does_not_zoom() {
    let data = bars(T0, HOUR, 2000);
    let axis = TimeAxis::new(&data);
    let mut hub = SyncHub::default();
    let mut b = view(200, 0.0);
    hub.publish(1, change(&data, &view(100, 0.0), &view(110, 0.0)));
    hub.deliver(2, ZOOM, &axis, &mut b);
    hub.end_frame();
    hub.end_frame();
    // A new gesture starts from where the follower now is.
    hub.publish(1, change(&data, &view(110, 0.0), &view(55, 0.0)));
    hub.deliver(2, ZOOM, &axis, &mut b);
    assert_eq!(b.visible, 110, "half of the 220 it had");
}

#[test]
fn a_chart_that_leaves_is_forgotten() {
    let data = bars(T0, HOUR, 600);
    let mut hub = SyncHub::default();
    hub.publish(1, pan_by(10.0));
    hub.forget(1);
    let mut b = view(100, 0.0);
    assert!(!hub.deliver(2, POSITION, &TimeAxis::new(&data), &mut b));
}

// MARK: Settings

#[test]
fn settings_round_trip() {
    for settings in [ChartSyncSettings::UNLINKED, POSITION, ZOOM, BOTH] {
        let json = serde_json::to_string(&settings).expect("serialize");
        assert_eq!(
            serde_json::from_str::<ChartSyncSettings>(&json).expect("decode"),
            settings
        );
    }
}

#[test]
fn charts_are_linked_both_ways_unless_the_user_says_otherwise() {
    assert_eq!(ChartSyncSettings::default(), BOTH);
    let settings: ChartSyncSettings = serde_json::from_str("{}").expect("decode");
    assert_eq!(settings, BOTH, "data saved before linking opens linked");
    // A choice that was saved is kept, and what it did not mention is not guessed as off.
    let unlinked = serde_json::to_string(&ChartSyncSettings::UNLINKED).expect("encode");
    assert_eq!(
        serde_json::from_str::<ChartSyncSettings>(&unlinked).expect("decode"),
        ChartSyncSettings::UNLINKED
    );
    let partial: ChartSyncSettings =
        serde_json::from_str(r#"{"horizontal_position":false}"#).expect("decode");
    assert_eq!(partial, ZOOM);
    assert!(!ChartSyncSettings::UNLINKED.is_linked());
}

/// Past the newest bar a series with a calendar runs on by it: the third empty slot after a
/// Thursday is the Tuesday the time axis names there, not three days on.
#[test]
fn the_bars_to_come_are_counted_by_the_series_calendar() {
    const DAY: i64 = 86_400_000;
    let calendar = |grid, timeframe| Calendar { grid, timeframe };
    // Midnight UTC of Thursday 2026-12-03.
    let thursday = 20_790 * DAY;
    let stock = calendar(Grid::UsEquities, Timeframe::DAY_1);
    let bars: Vec<Kline> = (0..4)
        .rev()
        .map(|back| bar(stock.after(thursday, -f64::from(back)), DAY))
        .collect();
    let axis = TimeAxis::new(&bars).counted_by(Some(stock));
    // Friday, Monday, Tuesday, Wednesday open the slots past Thursday. Thursday's bar ends at
    // Friday's open, so no closed time lies before the first of them.
    for (slot, days) in [(0.0, 1), (1.0, 4), (2.0, 5), (3.0, 6)] {
        let at = axis.time_at(4.0 + slot + 1e-9).expect("a time");
        assert!(
            (at - (thursday + days * DAY) as f64).abs() < 1_000.0,
            "{slot}: {at}"
        );
    }
    // "Now" is still the end of the newest bar, and every place reads back.
    assert_eq!(axis.time_at(4.0), Some((thursday + DAY) as f64));
    for tenth in 0..200 {
        let x = 4.0 + f64::from(tenth) / 10.0;
        let time = axis.time_at(x).expect("a time");
        let back = axis.x_at(time).expect("a place");
        assert!((back - x).abs() < 1e-6, "{x}: {back}");
    }
    // Hourly stock bars and a currency pair's: nights and weekends hold no slot.
    for (grid, last) in [
        // Friday 2026-12-04, the 15:30 New York bar.
        (
            Grid::UsEquities,
            thursday + DAY + 20 * 3_600_000 + 1_800_000,
        ),
        // Friday 2026-12-04, the last hour before the forex week closes.
        (Grid::Forex, thursday + DAY + 21 * 3_600_000),
    ] {
        let hourly = calendar(grid, Timeframe::HOUR_1);
        let bars = [
            bar(hourly.after(last, -1.0), 3_600_000),
            bar(last, 3_600_000),
        ];
        let axis = TimeAxis::new(&bars).counted_by(Some(hourly));
        // The closed time comes first, in the share of the slot set apart for it.
        let first = axis.time_at(2.0 + SHUT).expect("a time");
        assert!(
            (first - hourly.after(last, 1.0) as f64).abs() < 1_000.0,
            "{grid:?}"
        );
        for tenth in 0..300 {
            let x = 2.0 + f64::from(tenth) / 10.0;
            let back = axis
                .x_at(axis.time_at(x).expect("a time"))
                .expect("a place");
            assert!((back - x).abs() < 1e-6, "{grid:?} {x}: {back}");
        }
        // A time while the market is shut stands between the last bar and the first to come.
        let shut = axis.x_at((last + 10 * 3_600_000) as f64).expect("a place");
        assert!(shut > 2.0 && shut < 2.0 + SHUT, "{grid:?}: {shut}");
    }
    // A market that never closes reads as it did without a calendar.
    let round = calendar(Grid::Utc, Timeframe::DAY_1);
    let bars = [bar(thursday - DAY, DAY), bar(thursday, DAY)];
    let (plain, counted) = (
        TimeAxis::new(&bars),
        TimeAxis::new(&bars).counted_by(Some(round)),
    );
    for tenth in -30..200 {
        let x = f64::from(tenth) / 10.0;
        let (a, b) = (
            plain.time_at(x).expect("a time"),
            counted.time_at(x).expect("a time"),
        );
        assert!((a - b).abs() < 0.01, "{x}: {a} {b}");
    }
}

/// A stock whose market has closed for the weekend: where a leader that trades on stands in that
/// closed time is a place of its own, past the newest bar but not at it, and it reads back.
#[test]
fn closed_time_past_the_newest_bar_is_not_the_newest_bar() {
    const HOUR: i64 = 3_600_000;
    let hourly = Calendar {
        grid: Grid::UsEquities,
        timeframe: Timeframe::HOUR_1,
    };
    // Friday 2026-12-04, the 15:30 New York bar; it closes at 16:00.
    let last = 20_791 * 24 * HOUR + 20 * HOUR + HOUR / 2;
    let close = last + HOUR / 2;
    let mut bars = vec![bar(hourly.after(last, -1.0), HOUR), bar(last, HOUR)];
    bars[1].close_time = close - 1;
    let axis = TimeAxis::new(&bars).counted_by(Some(hourly));
    let saturday = (close + 20 * HOUR) as f64;
    let x = axis.x_at(saturday).expect("a place");
    assert!(x > 2.0 + 1e-4 && x < 2.02, "{x}");
    assert!((axis.time_at(x).expect("a time") - saturday).abs() < 1_000.0);
    // Time runs forward through the closed hours and into the first bar to come.
    let mut before = axis.time_at(2.0).expect("a time");
    for step in 1..=2_000 {
        let time = axis
            .time_at(2.0 + f64::from(step) / 1_000.0)
            .expect("a time");
        assert!(time > before, "{step}");
        before = time;
    }
}

/// A bar stamped in microseconds, or any time far beyond the calendar, is answered at once.
#[test]
fn a_time_beyond_all_reach_of_the_calendar_is_still_placed() {
    const HOUR: i64 = 3_600_000;
    let thursday = 20_790 * 24 * HOUR;
    for grid in [Grid::Utc, Grid::UsEquities, Grid::Forex] {
        for timeframe in [Timeframe::MINUTE_1, Timeframe::DAY_1, Timeframe::MONTH_1] {
            let calendar = Calendar { grid, timeframe };
            let length = timeframe.nominal_ms();
            let bars = [bar(thursday - length, length), bar(thursday, length)];
            let axis = TimeAxis::new(&bars).counted_by(Some(calendar));
            for far in [1e15, 1e18, 1e300] {
                let x = axis.x_at(far).expect("a place");
                assert!(
                    x.is_finite() && x > 100_000.0,
                    "{grid:?} {timeframe:?} {far}: {x}"
                );
                let back = axis.time_at(x).expect("a time");
                assert!(
                    (back / far - 1.0).abs() < 1e-6,
                    "{grid:?} {timeframe:?} {far}: {back}"
                );
            }
        }
    }
}

/// Bars that close the moment they open take their length from the calendar, not from the closed
/// time since the bar before.
#[test]
fn a_point_bar_on_a_calendar_lasts_one_bar_of_it() {
    const HOUR: i64 = 3_600_000;
    let hourly = Calendar {
        grid: Grid::UsEquities,
        timeframe: Timeframe::HOUR_1,
    };
    // Monday 2026-12-07, the 09:30 New York bar, after Friday's last.
    let monday = 20_794 * 24 * HOUR + 14 * HOUR + HOUR / 2;
    let bars = [
        points(hourly.after(monday, -1.0), 0, 1).remove(0),
        points(monday, 0, 1).remove(0),
    ];
    let axis = TimeAxis::new(&bars).counted_by(Some(hourly));
    assert_eq!(axis.time_at(2.0), Some(hourly.after(monday, 1.0) as f64));
    for tenth in 20..300 {
        let x = f64::from(tenth) / 10.0;
        let back = axis
            .x_at(axis.time_at(x).expect("a time"))
            .expect("a place");
        assert!((back - x).abs() < 1e-6, "{x}: {back}");
    }
}

/// One chart's pointer on slot `x`, and the slot another chart marks for it.
fn marked(leader: &TimeAxis, x: f64, follower: &TimeAxis) -> f64 {
    follower
        .slot_of(leader.bar_period(x).expect("a bar"))
        .expect("a bar")
}

/// Midnight UTC of the date `days` after 2026-11-01, a Sunday.
fn date(days: i64) -> i64 {
    (20_758 + days) * DAY
}

/// Bars of `timeframe` on `grid` opening at `opens`.
fn candles(grid: Option<Grid>, timeframe: Timeframe, opens: &[i64]) -> TimeAxis<'static> {
    let length = timeframe.nominal_ms();
    let bars: Vec<Kline> = opens.iter().map(|&open| bar(open, length)).collect();
    TimeAxis::new(Box::leak(bars.into_boxed_slice()))
        .of_length(Some(timeframe))
        .counted_by(grid.map(|grid| Calendar { grid, timeframe }))
}

/// Daily bars of the dates from Monday 2026-11-02 to Friday 13th and Monday 16th, `stamp` after
/// midnight UTC: slots 0 to 4 are the first week, 5 to 9 the second, 10 is the 16th.
fn weekdays_stamped(grid: Option<Grid>, stamp: i64) -> TimeAxis<'static> {
    let opens: Vec<i64> = [1, 2, 3, 4, 5, 8, 9, 10, 11, 12, 15]
        .map(|day| date(day) + stamp)
        .to_vec();
    candles(grid, Timeframe::DAY_1, &opens)
}

fn round_days() -> TimeAxis<'static> {
    let opens: Vec<i64> = (0..17).map(date).collect();
    candles(Some(Grid::Utc), Timeframe::DAY_1, &opens)
}

/// A day is a date whatever hour its provider stamps it at: UTC midnight (Yahoo, Binance), New
/// York midnight (Alpaca), and with or without a bar calendar (Oanda opens its days at midnight
/// UTC).
#[test]
fn charts_of_days_stamped_differently_mark_the_same_date() {
    let stock = Some(Grid::UsEquities);
    let providers = [
        weekdays_stamped(stock, 0),
        weekdays_stamped(stock, 5 * HOUR),
        weekdays_stamped(None, 0),
    ];
    for (a, leader) in providers.iter().enumerate() {
        for (b, follower) in providers.iter().enumerate() {
            for slot in 0..11 {
                for part in [0.0, 0.5, 0.99] {
                    let found = marked(leader, f64::from(slot) + part, follower);
                    assert_eq!(found, f64::from(slot), "{a} to {b}, {slot} + {part}");
                }
            }
        }
    }
    // A market that never closes: the 13th is Friday for all, and a stock's next bar after its
    // weekend is Monday, where TradingView puts it.
    let round = round_days();
    for follower in &providers {
        assert_eq!(marked(&round, 12.5, follower), 9.0);
        assert_eq!(marked(&round, 13.5, follower), 10.0, "Saturday");
        assert_eq!(marked(&round, 14.5, follower), 10.0, "Sunday");
        assert_eq!(marked(follower, 9.5, &round), 12.0, "and back");
    }
}

#[test]
fn a_finer_or_coarser_chart_marks_a_bar_of_the_same_time() {
    let stock = weekdays_stamped(Some(Grid::UsEquities), 0);
    // Hourly stock bars from Thursday 12th's last to Friday 13th's second.
    let open = date(12) + 14 * HOUR + HOUR / 2;
    let hours = candles(
        Some(Grid::UsEquities),
        Timeframe::HOUR_1,
        &[date(11) + 20 * HOUR + HOUR / 2, open, open + HOUR],
    );
    // Over Friday: the session's first bar, though the date began the evening before in New York.
    assert_eq!(marked(&stock, 9.5, &hours), 1.0);
    // And a bar to come: Monday, by both calendars.
    let monday = hours
        .bar_period(f64::from(3 + 5))
        .expect("a bar to come")
        .from;
    assert_eq!(monday, date(15) + 14 * HOUR + HOUR / 2);
    assert_eq!(marked(&stock, 10.5, &hours), 8.0);
    // A round-the-clock hour that overlaps the open of an offset session marks that session's bar.
    let round_hours = candles(
        Some(Grid::Utc),
        Timeframe::HOUR_1,
        &[
            date(12) + 13 * HOUR,
            date(12) + 14 * HOUR,
            date(12) + 15 * HOUR,
        ],
    );
    assert_eq!(marked(&round_hours, 1.5, &hours), 1.0);
    // A day marks no bar later than its start on a finer chart, so today's, still forming, marks
    // none to come: here midnight, 13 hours before the first bar held.
    let round = round_days();
    assert_eq!(marked(&round, 12.5, &round_hours), -13.0);
    // A week holds its days; a month that begins on a Sunday starts with Monday's bar.
    let weeks = candles(
        Some(Grid::UsEquities),
        Timeframe::WEEK_1,
        &[date(1), date(8)],
    );
    assert_eq!(marked(&stock, 9.5, &weeks), 1.0);
    let november = candles(Some(Grid::Utc), Timeframe::MONTH_1, &[date(0)]);
    assert_eq!(marked(&november, 0.5, &stock), 0.0);
    // Half-day bars of a stock: the day's own, not the one before's evening.
    let halves = candles(
        Some(Grid::UsEquities),
        timeframe(12, TimeUnit::Hour),
        &[
            date(10) + 14 * HOUR + HOUR / 2,
            date(11) + 14 * HOUR + HOUR / 2,
        ],
    );
    assert_eq!(marked(&stock, 8.5, &halves), 1.0);
}

/// Midnight UTC of a date.
fn on(year: i64, month: i64, day: i64) -> i64 {
    days_from_civil(year, month, day) * DAY
}

/// Weeks, months and years are the calendar's own, wherever their first session falls: a month or
/// year that opens on a weekend or a holiday is not the one before.
#[test]
fn a_longer_bar_is_the_calendar_week_month_or_year_it_names() {
    let stock = Some(Grid::UsEquities);
    // 1 February 2026 and 1 March 2026 are Sundays; stamped as Yahoo and Alpaca stamp them.
    for stamp in [0, 5 * HOUR] {
        let months = candles(
            stock,
            Timeframe::MONTH_1,
            &[on(2026, 2, 1) + stamp, on(2026, 3, 1) + stamp],
        );
        let round = candles(
            Some(Grid::Utc),
            Timeframe::MONTH_1,
            &[on(2026, 2, 1), on(2026, 3, 1)],
        );
        for slot in [0.0, 1.0] {
            assert_eq!(marked(&round, slot + 0.5, &months), slot);
            assert_eq!(marked(&months, slot + 0.5, &round), slot);
        }
    }
    let years = candles(stock, Timeframe::YEAR_1, &[on(2025, 1, 1), on(2026, 1, 1)]);
    let round = candles(
        Some(Grid::Utc),
        Timeframe::YEAR_1,
        &[on(2025, 1, 1), on(2026, 1, 1)],
    );
    assert_eq!(marked(&round, 1.5, &years), 1.0);
    // A week that runs from January into February marks January, where it starts.
    let weekly = candles(Some(Grid::Utc), Timeframe::WEEK_1, &[on(2024, 1, 29)]);
    let monthly = candles(
        Some(Grid::Utc),
        Timeframe::MONTH_1,
        &[on(2024, 1, 1), on(2024, 2, 1)],
    );
    assert_eq!(marked(&weekly, 0.5, &monthly), 0.0);
    // Labor Day 2026 is the Monday of its week; a crypto chart on it marks that week of a stock.
    let weeks = candles(stock, Timeframe::WEEK_1, &[on(2026, 8, 31), on(2026, 9, 7)]);
    let days = candles(Some(Grid::Utc), Timeframe::DAY_1, &[on(2026, 9, 7)]);
    assert_eq!(marked(&days, 0.5, &weeks), 1.0);
}

/// A line's points, a prediction market's, are stamped a little after the hour they belong to.
#[test]
fn a_line_stamped_after_the_boundary_is_matched_to_its_own_point() {
    let line = |opens: [i64; 3]| {
        let bars: Vec<Kline> = opens
            .iter()
            .map(|&open| points(open, 0, 1).remove(0))
            .collect();
        TimeAxis::new(Box::leak(bars.into_boxed_slice()))
    };
    let at = |hour: i64, late: i64| date(0) + hour * HOUR + late;
    let late = line([at(4, 13_000), at(5, 9_000), at(6, 12_000)]);
    let other = line([at(4, 15_000), at(5, 11_000), at(6, 10_000)]);
    let hours = candles(
        Some(Grid::Utc),
        Timeframe::HOUR_1,
        &[at(4, 0), at(5, 0), at(6, 0)],
    );
    assert_eq!(marked(&hours, 1.5, &late), 1.0);
    assert_eq!(marked(&late, 1.5, &hours), 1.0);
    assert_eq!(marked(&late, 1.5, &other), 1.0);
    assert_eq!(marked(&other, 1.5, &late), 1.0);
}

/// A 720-point hourly line thinned to 500 has its points one and two hours apart. Empty space
/// keeps that density and not the shorter step, which the median would pick.
#[test]
fn a_thinned_line_runs_on_at_its_density() {
    let bars: Vec<Kline> = (0..500)
        .map(|i| {
            let hour = (f64::from(i) * 719.0 / 499.0).round() as i64;
            points(date(0) + hour * HOUR, 0, 1).remove(0)
        })
        .collect();
    let axis = TimeAxis::new(&bars);
    let newest = bars[499].open_time as f64;
    let ahead = axis.time_at(600.0).expect("time") - newest;
    let drawn = 100.0 * 719.0 / 499.0 * HOUR as f64;
    assert!(
        (ahead / drawn - 1.0).abs() < 0.1,
        "{} hours for 100 slots",
        ahead / HOUR as f64
    );
}

/// A daily Polymarket line's newest point is stamped when it was fetched, 35 hours after the one
/// before it. A date weeks ahead is still marked that many days ahead.
#[test]
fn a_date_ahead_of_a_line_is_not_moved_by_when_its_newest_point_was_taken() {
    let newest = date(3) + 11 * HOUR + 2 * MINUTE + 23_000;
    let stamps = (-20..=2)
        .map(|day| date(day) + 38_000)
        .chain([newest])
        .map(|open| points(open, 0, 1).remove(0));
    let bars: Vec<Kline> = stamps.collect();
    let last = bars.len() as f64 - 1.0;
    let line = TimeAxis::new(Box::leak(bars.into_boxed_slice())).of_points(Some(Timeframe::DAY_1));
    let session = |day: i64| BarPeriod {
        from: date(day),
        until: date(day + 1),
        dated: true,
        opens: date(day) + 14 * HOUR + HOUR / 2,
    };
    // 54 days from 4 December to 27 January.
    assert_eq!(line.slot_of(session(3 + 54)), Some(last + 54.0));
}

/// A daily line as a fetch hands it to a chart: a sample each day, the price at the time of asking
/// as the newest point, and the ask written onto that one, which makes it close when the ask was
/// read and not as it opens.
fn fetched_line(source: DataSource) -> Vec<Kline> {
    let now = Rig::NOON / 1_000;
    let midnight = now - now.rem_euclid(86_400);
    let samples: Vec<i64> = (-20..=0)
        .map(|day| midnight + day * 86_400 + 38)
        .chain([now - 1])
        .collect();
    fetched(source, &samples)
}

/// What a fetch of `source` makes of samples taken at these times, in seconds.
fn fetched(source: DataSource, samples: &[i64]) -> Vec<Kline> {
    let rig = Rig::new();
    let symbol = if source == DataSource::Polymarket {
        let data: Vec<String> = samples
            .iter()
            .map(|at| format!(r#"{{"timestamp":{at},"price":0.5}}"#))
            .collect();
        rig.http.on(
            "/prices-history?",
            &format!(r#"{{"data":[{}]}}"#, data.join(",")),
        );
        rig.http.on("/price?token_id=123", r#"{"price":"0.61"}"#);
        "123"
    } else {
        let data: Vec<String> = samples
            .iter()
            .map(|at| format!(r#"{{"end_period_ts":{at},"price":{{"close_dollars":"0.5"}}}}"#))
            .collect();
        rig.http.on(
            "/candlesticks?",
            &format!(r#"{{"candlesticks":[{}]}}"#, data.join(",")),
        );
        rig.http.on(
            "/markets/KXBTC-26NOV16-T100",
            r#"{"market":{"yes_ask_dollars":"0.61"}}"#,
        );
        "KXBTC/KXBTC-26NOV16-T100"
    };
    let symbol = VenueSymbol::new(source, symbol);
    Venues::new(&rig.context())
        .venue(source)
        .candles()
        .fetch(&CandleRequest::latest(&symbol, Timeframe::DAY_1, 500))
        .expect("a line")
}

/// The ask written onto the newest point is a second after its sample here. That is not a slot:
/// dates ahead are still a day each.
#[test]
fn a_fetched_line_is_spaced_by_its_points_not_by_when_its_ask_was_read() {
    for source in [DataSource::Polymarket, DataSource::Kalshi] {
        let bars = fetched_line(source);
        let newest = bars.last().expect("a point").clone();
        assert_eq!(newest.close, 0.61, "{source:?}");
        assert!(newest.close_time > newest.open_time, "{source:?}");
        let len = bars.len();
        let axis = TimeAxis::new(&bars).of_points(Some(Timeframe::DAY_1));
        let today = newest.open_time.div_euclid(DAY);
        let session = |ahead: i64| {
            let day = (today + ahead) * DAY;
            BarPeriod {
                from: day,
                until: day + DAY,
                dated: true,
                opens: day + 14 * HOUR + HOUR / 2,
            }
        };
        for ahead in [1, 30, 54] {
            assert_eq!(
                axis.slot_of(session(ahead)),
                Some((len - 1) as f64 + ahead as f64),
                "{source:?}, {ahead} days ahead"
            );
        }
        let period = axis.bar_period((len - 1) as f64).expect("a period");
        assert_eq!(period.until - period.from, DAY, "{source:?}");
    }
}

/// A market just opened has one point, and the ask is written onto it: it is the oldest too, so
/// only its source says it is a point. The slot past it lasts what its timeframe asks of points.
#[test]
fn a_line_of_one_point_runs_on_at_its_timeframe_not_at_its_asks_age() {
    for source in [DataSource::Polymarket, DataSource::Kalshi] {
        let bars = fetched(source, &[Rig::NOON / 1_000 - 40_000]);
        assert_eq!(bars.len(), 1, "{source:?}");
        assert!(bars[0].close_time > bars[0].open_time, "{source:?}");
        for (timeframe, step) in [(Timeframe::DAY_1, DAY), (Timeframe::MONTH_1, 7 * DAY)] {
            let axis = TimeAxis::new(&bars).of_points(Some(timeframe));
            let ahead = (bars[0].open_time + 3 * step) as f64;
            assert_eq!(axis.x_at(ahead), Some(3.0), "{source:?} {timeframe}");
            let period = axis.bar_period(0.0).expect("a period");
            assert_eq!(period.until - period.from, step, "{source:?} {timeframe}");
        }
    }
}

/// As Polymarket and Kalshi answer: gaps of hours in an hourly line, and daily points seconds
/// after midnight. Neither reaches into a stock's next session.
#[test]
fn a_gap_or_a_late_stamp_does_not_reach_the_next_session() {
    let line = |every, opens: &[i64]| {
        let bars: Vec<Kline> = opens
            .iter()
            .map(|&open| points(open, 0, 1).remove(0))
            .collect();
        TimeAxis::new(Box::leak(bars.into_boxed_slice())).of_points(Some(every))
    };
    // Thursday 12th's last hourly stock bar and Friday 13th's first.
    let hours = candles(
        Some(Grid::UsEquities),
        Timeframe::HOUR_1,
        &[
            date(11) + 20 * HOUR + HOUR / 2,
            date(12) + 14 * HOUR + HOUR / 2,
        ],
    );
    let gappy = line(
        Timeframe::HOUR_1,
        &[date(12) + 7 * HOUR, date(12) + 15 * HOUR],
    );
    assert_eq!(
        marked(&gappy, 0.5, &hours),
        1.0,
        "07:00: the session still to open"
    );
    // Sunday's point runs 45 seconds into Monday: still the weekend, so the next bar, Monday's.
    let stock = weekdays_stamped(Some(Grid::UsEquities), 0);
    let daily = line(
        Timeframe::DAY_1,
        &[date(14) + 17_000, date(15) + 45_000, date(16) + 12_000],
    );
    assert_eq!(marked(&daily, 0.5, &stock), 10.0);
}

/// A session's last hour is cut short at the close, so the evening after it is not that bar's:
/// it marks the next session's first, whether that bar is in or still to come.
#[test]
fn a_sessions_last_bar_ends_at_the_close() {
    let stock = Some(Grid::UsEquities);
    // Friday 13th, 15:30 New York, and Monday 16th, 09:30.
    let friday = date(12) + 20 * HOUR + HOUR / 2;
    let monday = date(15) + 14 * HOUR + HOUR / 2;
    let loaded = candles(stock, Timeframe::HOUR_1, &[friday, monday]);
    let projected = candles(stock, Timeframe::HOUR_1, &[friday]);
    assert_eq!(
        loaded.bar_period(0.5).expect("a bar").until,
        date(12) + 21 * HOUR
    );
    // 16:05 on Friday, and the whole hour from the close.
    for (timeframe, open) in [
        (Timeframe::MINUTE_5, date(12) + 21 * HOUR + HOUR / 12),
        (Timeframe::HOUR_1, date(12) + 21 * HOUR),
    ] {
        let round = candles(Some(Grid::Utc), timeframe, &[open]);
        for follower in [&loaded, &projected] {
            assert_eq!(marked(&round, 0.5, follower), 1.0);
        }
    }
    // A half day closes at 13:00, `^VIX`'s day at 16:15.
    let half = candles(stock, Timeframe::HOUR_1, &[date(26) + 17 * HOUR + HOUR / 2]);
    assert_eq!(
        half.bar_period(0.5).expect("a bar").until,
        date(26) + 18 * HOUR
    );
    let index = candles(Some(Grid::CboeFull), Timeframe::HOUR_1, &[friday]);
    assert_eq!(
        index.bar_period(0.5).expect("a bar").until,
        date(12) + 21 * HOUR + HOUR / 4
    );
}

fn timeframe(count: u16, unit: TimeUnit) -> Timeframe {
    Timeframe::new(count, unit).expect("a timeframe")
}

#[test]
fn a_currency_pairs_days_name_their_trading_date() {
    let pair = Some(Grid::Forex);
    // Each opens 22:00 the evening before: Thursday 12th, Friday 13th, Monday 16th.
    let days = candles(
        pair,
        Timeframe::DAY_1,
        &[
            date(10) + 22 * HOUR,
            date(11) + 22 * HOUR,
            date(14) + 22 * HOUR,
        ],
    );
    let stock = weekdays_stamped(Some(Grid::UsEquities), 5 * HOUR);
    assert_eq!(marked(&days, 1.5, &stock), 9.0);
    assert_eq!(marked(&stock, 9.5, &days), 1.0);
    // Thursday evening, past the rollover, is already Friday for the pair.
    let hours = candles(pair, Timeframe::HOUR_1, &[date(11) + 23 * HOUR]);
    assert_eq!(marked(&hours, 0.5, &days), 1.0);
    // A bar of two days that opens on the weekend covers the two-day bucket of the Monday it
    // trades, and marks that Monday.
    let pairs = candles(pair, timeframe(2, TimeUnit::Day), &[date(13) + 22 * HOUR]);
    let period = pairs.bar_period(0.5).expect("a bar");
    assert!(period.from <= date(15) && period.until == period.from + 2 * DAY);
    assert_eq!(marked(&pairs, 0.5, &stock), 10.0);
}

/// A week or a month on a currency pair's daily chart starts with its first day: that day begins
/// the evening before, and is not for that outweighed by the next one.
#[test]
fn a_currency_pairs_first_day_of_a_period_is_its_first_date() {
    let pair = Some(Grid::Forex);
    // Monday 16th to Wednesday 18th, each from 22:00 the evening before.
    let days = candles(
        pair,
        Timeframe::DAY_1,
        &[
            date(14) + 22 * HOUR,
            date(15) + 22 * HOUR,
            date(16) + 22 * HOUR,
        ],
    );
    for weeks in [
        candles(Some(Grid::Utc), Timeframe::WEEK_1, &[date(15)]),
        candles(pair, Timeframe::WEEK_1, &[date(14) + 22 * HOUR]),
    ] {
        assert_eq!(marked(&weeks, 0.5, &days), 0.0);
        assert_eq!(marked(&days, 2.5, &weeks), 0.0);
    }
}

/// A CoinMarketCap index sends daily points on whatever timeframe the tab is: each is its own.
#[test]
fn daily_points_on_a_monthly_tab_each_mark_themselves() {
    let points: Vec<Kline> = (0..40)
        .map(|day| points(date(day), 0, 1).remove(0))
        .collect();
    let line =
        TimeAxis::new(Box::leak(points.into_boxed_slice())).of_points(Some(Timeframe::MONTH_1));
    for slot in 0..39 {
        assert_eq!(marked(&line, f64::from(slot) + 0.5, &line), f64::from(slot));
    }
}

/// TradingView's own answers (`setExternalPosition` on its chart, 2026-12-04) for AAPL and
/// BTCUSDT around Thanksgiving: Thursday 26 November is a holiday and the 28th a Saturday.
#[test]
fn linked_charts_mark_the_bars_tradingview_marks() {
    let open = |day: i64| on(2026, 11, day) + 14 * HOUR + HOUR / 2;
    let stock = Some(Grid::UsEquities);
    // AAPL's days: 23, 24, 25, 27, 30 November and 1 December.
    let days = candles(
        stock,
        Timeframe::DAY_1,
        &[23, 24, 25, 27, 30, 31].map(|day| on(2026, 11, day)),
    );
    // Its hours: the first of each of those sessions.
    let hours = candles(
        stock,
        Timeframe::HOUR_1,
        &[open(25), open(27), open(30), open(31)],
    );
    let weeks = candles(
        stock,
        Timeframe::WEEK_1,
        &[on(2026, 11, 23), on(2026, 11, 30)],
    );
    let btc = candles(
        Some(Grid::Utc),
        Timeframe::DAY_1,
        &(23..=31).map(|day| on(2026, 11, day)).collect::<Vec<_>>(),
    );
    // AAPL days to BTC days: 25, 27, 30 November, 1 December.
    for (slot, day) in [(2.0, 25), (3.0, 27), (4.0, 30), (5.0, 31)] {
        assert_eq!(
            marked(&days, slot + 0.5, &btc),
            f64::from(day - 23),
            "{day}"
        );
    }
    // AAPL days to AAPL hours: that session's first bar. To weeks: the week holding the day.
    for (slot, hour, week) in [
        (2.0, 0.0, 0.0),
        (3.0, 1.0, 0.0),
        (4.0, 2.0, 1.0),
        (5.0, 3.0, 1.0),
    ] {
        assert_eq!(marked(&days, slot + 0.5, &hours), hour);
        assert_eq!(marked(&days, slot + 0.5, &weeks), week);
    }
    // BTC's holiday and weekend: AAPL marks the next session; its week still holds them.
    for (day, daily, hour, week) in [
        (26, 3.0, 1.0, 0.0),
        (28, 4.0, 2.0, 0.0),
        (29, 4.0, 2.0, 0.0),
        (30, 4.0, 2.0, 1.0),
    ] {
        let x = f64::from(day - 23) + 0.5;
        assert_eq!(marked(&btc, x, &days), daily, "{day}");
        assert_eq!(marked(&btc, x, &hours), hour, "{day}");
        assert_eq!(marked(&btc, x, &weeks), week, "{day}");
    }
}

/// A day on a chart of hours is the moment it opens, as TradingView marks it (2026-12-04): a
/// currency day the evening before, a stock's day its session open, also for a market that never
/// closes.
#[test]
fn a_day_on_a_chart_of_hours_is_the_hour_it_opens() {
    // Every hour from 12:00 on Thursday 12th through Friday 13th.
    let opens: Vec<i64> = (12..48).map(|hour| date(11) + hour * HOUR).collect();
    let round = candles(Some(Grid::Utc), Timeframe::HOUR_1, &opens);
    let slot = |at: i64| ((at - opens[0]) / HOUR) as f64;
    // The currency pair's Friday opened at 22:00 on Thursday.
    let pair = candles(Some(Grid::Forex), Timeframe::DAY_1, &[date(11) + 22 * HOUR]);
    assert_eq!(marked(&pair, 0.5, &round), slot(date(11) + 22 * HOUR));
    // The stock's Friday at 14:30, inside the 14:00 hour.
    let stock = weekdays_stamped(Some(Grid::UsEquities), 0);
    assert_eq!(marked(&stock, 9.5, &round), slot(date(12) + 14 * HOUR));
}

#[test]
fn a_broken_place_or_time_is_answered_without_a_hang() {
    let days = weekdays_stamped(Some(Grid::UsEquities), 0);
    for x in [f64::NAN, f64::INFINITY, 1e12, -1e300] {
        assert_eq!(days.bar_period(x), None, "{x}");
    }
    for from in [i64::MIN, i64::MAX, 1 << 60] {
        let until = from.saturating_add(DAY);
        assert!(
            days.slot_of(BarPeriod {
                from,
                until,
                dated: false,
                opens: from,
            })
            .is_some()
        );
    }
}

// MARK: Uneven slots (Volume Candles)

#[test]
fn a_range_over_uneven_slots_is_the_bars_on_screen_and_comes_back_whole() {
    use crate::model::chart::viewport::BarWidths;
    let data = bars(T0, HOUR, 500);
    let volumes = (0..500).map(|index| if index < 400 { 10.0 } else { 100.0 });
    let widths = BarWidths::by_volume(volumes).expect("volume");
    let axis = TimeAxis::new(&data).weighted(Some(&widths), 10);
    let leader = view(120, 0.0);
    let range = axis.range_of(&leader).expect("bars");
    // The newest 100 bars are wide: far fewer than 120 fill the plot.
    let left = widths.slot_at(widths.units_at(500.0) - 120.0);
    assert!(left > 380.0, "{left}");
    assert!((range.left - axis.time_at(left).expect("bars")).abs() < 1.0);

    // The same chart following that range shows what the leader does, at the same zoom.
    let change = HorizontalChange::between(&view(60, 0.0), &leader, &axis).expect("zoomed");
    let followed = follow(BOTH, &change, None, &axis, &view(60, 0.0));
    assert_eq!(followed.viewport, leader);
    // A chart of even slots shows the same time range, in its own count of bars.
    let even = follow(BOTH, &change, None, &TimeAxis::new(&data), &view(60, 0.0));
    assert_eq!(even.viewport.visible, (500.0 - left).round() as usize);
}

#[test]
fn a_scrolled_back_range_over_uneven_slots_allows_for_the_free_slots_on_bars() {
    use crate::model::chart::viewport::BarWidths;
    let data = bars(T0, HOUR, 500);
    // The oldest 200 are far wider than the rest.
    let volumes = (0..500).map(|index| if index < 200 { 1000.0 } else { 10.0 });
    let widths = BarWidths::by_volume(volumes).expect("volume");
    let axis = TimeAxis::new(&data).weighted(Some(&widths), 10);
    // Wide bars fill the free slots at the right; narrow ones lie further right still.
    let leader = view(40, 305.0);
    let drawn_left = widths.slot_at(widths.units_at(510.0 - 305.0) - 50.0);
    let range = axis.range_of(&leader).expect("bars");
    assert!((range.left - axis.time_at(drawn_left).expect("bars")).abs() < 1.0);

    // As far back as the leader can go, an identical chart follows all the way.
    let mut oldest = view(40, 0.0);
    oldest.right_offset = oldest.offset_limits(BarAxis::new(500, 10, Some(&widths))).1;
    for target in [leader, oldest] {
        let change = HorizontalChange::between(&view(40, 0.0), &target, &axis).expect("moved");
        let followed = follow(POSITION, &change, None, &axis, &view(40, 0.0));
        assert!(followed.reached, "{target:?}");
        assert!(
            (followed.viewport.right_offset - target.right_offset).abs() < 1e-6,
            "{:?} != {target:?}",
            followed.viewport
        );
    }
}

#[test]
fn the_hours_around_a_stocks_session_mark_its_own_date() {
    let days = weekdays_stamped(Some(Grid::UsEquities), 5 * HOUR);
    // Tuesday the 3rd is slot 1. New York is five hours behind UTC: 19:00 there is already
    // Wednesday in UTC.
    let ny = |day: i64, hour: i64| date(day) + (hour + 5) * HOUR;
    let evening = candles(
        Some(Grid::UsExtended),
        Timeframe::HOUR_1,
        &[ny(2, 10), ny(2, 19)],
    );
    assert_eq!(marked(&evening, 0.5, &days), 1.0);
    assert_eq!(marked(&evening, 1.5, &days), 1.0, "post market");
    // A night counts for the date it leads into.
    let night = candles(Some(Grid::Us24h), Timeframe::HOUR_1, &[ny(2, 21), ny(3, 3)]);
    assert_eq!(marked(&night, 0.5, &days), 2.0);
    assert_eq!(marked(&night, 1.5, &days), 2.0);
}
