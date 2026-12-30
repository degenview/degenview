use super::zoom;
use super::*;

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9 * a.abs().max(b.abs()).max(1.0)
}

// MARK: Uneven slots (Volume Candles)

/// 1000 bars of which every other one trades five times the rest.
fn uneven() -> BarWidths {
    BarWidths::by_volume((0..1000).map(|index| if index % 2 == 0 { 50.0 } else { 10.0 }))
        .expect("volume")
}

/// The units from the first bar to the plot's right edge, 10 slots reserved.
fn edge_units(view: &HorizontalViewport, widths: &BarWidths) -> f64 {
    widths.units_at(1010.0 - view.right_offset)
}

#[test]
fn a_drag_over_uneven_slots_follows_the_pointer_exactly() {
    let widths = uneven();
    let axis = BarAxis::new(1000, 10, Some(&widths));
    let mut view = HorizontalViewport::default();
    let before = edge_units(&view, &widths);
    view.pan(0.0, 100.0, 8.0, axis);
    assert!((before - edge_units(&view, &widths) - 12.5).abs() < 1e-9);
}

#[test]
fn zooming_uneven_slots_keeps_what_is_under_the_pointer() {
    let widths = uneven();
    for anchor in [0.0, 0.3, 1.0] {
        let mut view = HorizontalViewport {
            visible: 120,
            right_offset: 300.0,
        };
        let under = |view: &HorizontalViewport| {
            let shown = (view.visible + 10) as f64;
            widths.slot_at(edge_units(view, &widths) - (1.0 - anchor) * shown)
        };
        let before = under(&view);
        view.zoom_at(60, anchor, BarAxis::new(1000, 10, Some(&widths)));
        assert!((under(&view) - before).abs() < 1e-9, "anchor {anchor}");
    }
}

#[test]
fn a_window_over_uneven_slots_holds_the_plots_units() {
    use crate::model::chart::canvas::visible_window_of;
    let widths = uneven();
    let window = visible_window_of(1000, 120, 0.0, 10, Some(&widths));
    let first = window.start as f64 - f64::from(window.lead);
    assert!((widths.units_at(1010.0) - widths.units_at(first) - 130.0).abs() < 1e-4);
    assert_eq!(window.end, 1000);
}

#[test]
fn uneven_slots_map_bars_to_pixels_and_back() {
    let slots = zoom::Slots {
        first: 100.25,
        left: 40.0,
        width: 6.0,
        widths: Some(std::sync::Arc::new(uneven())),
    };
    let wide = slots.width_of(102.0);
    let narrow = slots.width_of(103.0);
    assert!(wide > narrow, "{wide} {narrow}");
    // Neighbours touch: a slot's right edge is the next one's left.
    assert!((slots.centre(102.0) + wide / 2.0 - (slots.centre(103.0) - narrow / 2.0)).abs() < 1e-3);
    for index in 101..140 {
        let x = slots.centre(f64::from(index));
        assert!(
            (slots.at(x) - f64::from(index) - 0.5).abs() < 1e-4,
            "{index}"
        );
        assert_eq!(slots.middle_under(x + 1.0, (40.0, 800.0)), x);
    }
}

/// 500 bars, the oldest 200 trading a hundred times what the newest 300 do: each is far wider
/// than an ordinary slot.
fn heavy_history() -> BarWidths {
    BarWidths::by_volume((0..500).map(|index| if index < 200 { 1000.0 } else { 10.0 }))
        .expect("volume")
}

/// The slot coordinates at the plot's left and right edges.
fn shown_slots(view: &HorizontalViewport, axis: BarAxis<'_>) -> (f64, f64) {
    let right = axis.right_edge(view.right_offset);
    let across = (view.visible + axis.reserved) as f64;
    (axis.slot_at(right - across), axis.slot_at(right))
}

#[test]
fn panning_back_over_wide_slots_reaches_the_oldest_bar() {
    let widths = heavy_history();
    let axis = BarAxis::new(500, 10, Some(&widths));
    let mut view = HorizontalViewport::default();
    view.pan(0.0, 1.0e7, 8.0, axis);
    let (left, right) = shown_slots(&view, axis);
    assert!(left <= 0.0, "bar 0 is on screen: {left}");
    assert!(right > 0.0, "{right}");
}

#[test]
fn panning_ahead_over_uneven_slots_keeps_the_newest_two_bars() {
    let widths = uneven();
    let axis = BarAxis::new(1000, 10, Some(&widths));
    let mut view = HorizontalViewport::default();
    view.pan(0.0, -1.0e7, 8.0, axis);
    let (left, _) = shown_slots(&view, axis);
    assert!((left - 998.0).abs() < 1e-9, "{left}");
    assert!(view.shows_newest(10));
}

#[test]
fn newest_bars_wider_than_the_plot_leave_the_chart_on_its_newest() {
    // A restored view may be narrower than a chart zooms to; its two newest bars fill it.
    let widths = BarWidths::by_volume((0..300).map(|index| if index < 298 { 1.0 } else { 60.0 }))
        .expect("volume");
    let mut view = HorizontalViewport {
        visible: 5,
        right_offset: 0.0,
    };
    view.clamp(BarAxis::new(300, 0, Some(&widths)));
    assert!(view.follows_latest(), "{}", view.right_offset);
}

#[test]
fn zooming_out_over_wide_slots_can_show_every_bar() {
    let widths = heavy_history();
    let axis = BarAxis::new(500, 10, Some(&widths));
    let mut view = HorizontalViewport::default();
    view.set_visible(usize::MAX, axis);
    assert!(view.visible as f64 >= widths.units_at(500.0));
    let (left, _) = shown_slots(&view, axis);
    assert!(left <= 0.0, "{left}");
}

#[test]
fn a_picture_of_uneven_slots_keeps_a_whole_unit_of_bars() {
    let widths = uneven();
    let axis = BarAxis::new(1000, 0, Some(&widths));
    for offset in [-1.0e6, 1.0e6] {
        let view = HorizontalViewport {
            visible: 40,
            right_offset: offset,
        }
        .keeping_a_bar(axis);
        let right = axis.right_edge(view.right_offset);
        let bars = widths.units_at(1000.0);
        let held = right.min(bars) - (right - 40.0).max(0.0);
        assert!((held - 1.0).abs() < 1e-9, "{offset}: {held}");
    }
}

// MARK: Horizontal

#[test]
fn dragging_right_reveals_older_bars_and_left_newer_ones() {
    let mut view = HorizontalViewport::default();
    view.pan(0.0, 50.0, 5.0, 1000);
    assert!(close(view.right_offset, 10.0), "ten bars back in time");
    view.pan(10.0, -30.0, 5.0, 1000);
    assert!(close(view.right_offset, 4.0), "six bars toward the newest");
}

#[test]
fn a_short_series_zooms_from_the_default_width_without_jumping() {
    // A young pool holding 60 bars: the first zoom step must not snap to 60 bars.
    let mut view = HorizontalViewport::default();
    view.set_visible(110, 60);
    assert_eq!(view.visible, 110);
    view.set_visible(400, 60);
    assert_eq!(
        view.visible, DEFAULT_VISIBLE,
        "never wider than a deep chart's default"
    );
    view.set_visible(1, 60);
    assert_eq!(view.visible, MIN_VISIBLE);
    // A deep series still zooms out to everything it holds.
    view.set_visible(5_000, 800);
    assert_eq!(view.visible, 800);
}

#[test]
fn a_drag_keeps_the_fraction_of_a_bar() {
    let mut view = HorizontalViewport::default();
    view.pan(0.0, 7.0, 20.0, 1000);
    assert!(close(view.right_offset, 0.35));
}

#[test]
fn the_same_drag_moves_further_when_bars_are_narrower() {
    let (mut wide, mut narrow) = (HorizontalViewport::default(), HorizontalViewport::default());
    wide.pan(0.0, 100.0, 20.0, 1000);
    narrow.pan(0.0, 100.0, 4.0, 1000);
    assert!(close(wide.right_offset, 5.0) && close(narrow.right_offset, 25.0));
}

#[test]
fn a_drag_is_measured_from_where_it_began_not_accumulated() {
    let mut view = HorizontalViewport::default();
    for dx in [3.0, 9.0, 14.0, 20.0] {
        view.pan(2.0, dx, 10.0, 1000);
    }
    assert!(close(view.right_offset, 4.0));
}

/// The slot coordinate under `anchor` (a fraction of the plot's width), counted from the first bar.
fn slot_under(view: &HorizontalViewport, anchor: f64, reserved: usize, total: usize) -> f64 {
    let slots = (view.visible + reserved) as f64;
    let right_edge = (total + reserved) as f64 - view.right_offset;
    right_edge - slots * (1.0 - anchor)
}

#[test]
fn zooming_keeps_the_slot_under_the_pointer_in_place() {
    let (total, reserved) = (1000, 5);
    for anchor in [0.0, 0.25, 0.5, 0.9, 1.0] {
        for (offset, count) in [(100.0, 60), (100.0, 240), (-10.0, 60), (0.0, 30)] {
            let mut view = HorizontalViewport {
                right_offset: offset,
                ..HorizontalViewport::default()
            };
            let before = slot_under(&view, anchor, reserved, total);
            view.zoom_at(count, anchor, BarAxis::new(total, reserved, None));
            assert_eq!(view.visible, count);
            assert!(
                close(slot_under(&view, anchor, reserved, total), before),
                "anchor {anchor}, {count} bars from offset {offset}"
            );
        }
    }
}

#[test]
fn zooming_at_the_right_edge_is_the_zoom_that_keeps_the_newest_bar_put() {
    let start = HorizontalViewport {
        right_offset: 37.0,
        ..HorizontalViewport::default()
    };
    let (mut anchored, mut plain) = (start, start);
    anchored.zoom_at(50, 1.0, BarAxis::new(1000, 5, None));
    plain.set_visible(50, 1000);
    assert_eq!(anchored, plain);
}

#[test]
fn zooming_in_at_the_left_edge_shifts_the_view_toward_older_bars() {
    let mut view = HorizontalViewport::default();
    view.zoom_at(60, 0.0, 1000);
    assert!(
        close(view.right_offset, 60.0),
        "the 60 bars cut came off the right"
    );
}

#[test]
fn an_anchor_outside_the_plot_acts_as_the_right_edge() {
    for anchor in [f64::NAN, f64::INFINITY, 4.0] {
        let mut view = HorizontalViewport::default();
        view.zoom_at(60, anchor, 1000);
        assert!(close(view.right_offset, 0.0), "{anchor}");
    }
}

#[test]
fn an_anchored_zoom_stays_inside_the_limits() {
    let mut view = HorizontalViewport::default();
    view.zoom_at(5_000, 0.0, 300);
    assert_eq!(view.visible, 300, "never more than the series holds");
    assert!(view.right_offset >= view.offset_limits(300).0);
    assert!(view.right_offset <= view.offset_limits(300).1);
    view.zoom_at(1, 0.0, 300);
    assert_eq!(view.visible, MIN_VISIBLE);
    assert!(view.right_offset <= view.offset_limits(300).1);
}

#[test]
fn history_stops_where_a_few_bars_remain() {
    let mut view = HorizontalViewport::default();
    view.pan(0.0, 1.0e6, 5.0, 300);
    assert!(close(view.right_offset, (300 - MIN_VISIBLE) as f64));
}

#[test]
fn the_chart_can_be_dragged_into_empty_space_but_only_so_far() {
    let mut view = HorizontalViewport::default();
    view.pan(0.0, -100.0, 10.0, 1000);
    assert!(close(view.right_offset, -10.0), "ten bars of empty space");
    view.pan(0.0, -1.0e6, 10.0, 1000);
    assert!(
        close(
            view.right_offset,
            -((DEFAULT_VISIBLE - MIN_BARS_AHEAD) as f64)
        ),
        "never unbounded"
    );
    assert!(!view.follows_latest());
}

#[test]
fn a_short_series_can_still_be_dragged_into_the_future() {
    let view = HorizontalViewport::default();
    let (low, high) = view.offset_limits(5);
    assert!(low < 0.0 && high >= low, "{low} {high}");
}

#[test]
fn follow_latest_is_the_unscrolled_state() {
    let mut view = HorizontalViewport::default();
    assert!(view.follows_latest());
    view.pan(view.right_offset, 4.0, 10.0, 500);
    assert!(!view.follows_latest());
    view.pan(view.right_offset, -4.0, 10.0, 500);
    assert!(view.follows_latest());
}

#[test]
fn the_newest_bar_is_shown_until_it_is_scrolled_out_on_the_right() {
    let mut view = HorizontalViewport::default();
    for offset in [
        0.0,
        -10.0,
        -((DEFAULT_VISIBLE - MIN_BARS_AHEAD) as f64),
        3.0,
        10.0,
    ] {
        view.right_offset = offset;
        assert!(view.shows_newest(10), "{offset}");
    }
    view.right_offset = 10.4;
    assert!(view.shows_newest(10), "its centre is still inside");
    view.right_offset = 10.5;
    assert!(!view.shows_newest(10), "its centre is on the edge");
    view.right_offset = 11.0;
    assert!(!view.shows_newest(10));
    view.right_offset = 0.5;
    assert!(
        !view.shows_newest(0),
        "with no margin it leaves at half a bar"
    );
}

#[test]
fn a_bad_offset_or_slot_width_cannot_poison_the_view() {
    let mut view = HorizontalViewport {
        right_offset: f64::NAN,
        ..Default::default()
    };
    view.clamp(500);
    assert_eq!(view.right_offset, 0.0);
    view.right_offset = 3.0;
    view.pan(3.0, 40.0, 0.0, 500);
    assert_eq!(view.right_offset, 3.0, "no slot width, no movement");
    view.pan(f64::INFINITY, 1.0, 5.0, 500);
    assert_eq!(view.right_offset, 0.0);
}

#[test]
fn zoom_clamps_to_the_series_and_keeps_the_offset_valid() {
    let mut view = HorizontalViewport {
        visible: 120,
        right_offset: -90.0,
    };
    view.set_visible(30, 500);
    assert_eq!(view.visible, 30);
    assert!(close(view.right_offset, -28.0), "{}", view.right_offset);
    view.set_visible(5, 500);
    assert_eq!(view.visible, MIN_VISIBLE);
    view.set_visible(10_000, 400);
    assert_eq!(view.visible, 400);
}

#[test]
fn stretching_the_time_axis_scales_from_where_the_drag_began() {
    let mut view = HorizontalViewport::default();
    view.stretch(120, 2.0, 1000);
    assert_eq!(view.visible, 240);
    view.stretch(120, 0.5, 1000);
    assert_eq!(view.visible, 60);
    view.stretch(120, f64::NAN, 1000);
    assert_eq!(view.visible, 60);
}

// MARK: Vertical

fn range(minimum: f64, maximum: f64) -> PriceRange {
    PriceRange::new(minimum, maximum)
}

#[test]
fn dragging_down_shows_higher_prices() {
    let mut vertical = VerticalViewport::default();
    vertical.pan(range(100.0, 200.0), 50.0, 500.0, false);
    let shown = vertical.manual.expect("a drag switches autoscale off");
    assert!(close(shown.minimum, 110.0) && close(shown.maximum, 210.0));
    assert!(!vertical.is_auto());
}

#[test]
fn dragging_up_shows_lower_prices() {
    let mut vertical = VerticalViewport::default();
    vertical.pan(range(100.0, 200.0), -250.0, 500.0, false);
    let shown = vertical.manual.unwrap();
    assert!(close(shown.minimum, 50.0) && close(shown.maximum, 150.0));
}

#[test]
fn a_pan_keeps_the_height_of_the_range() {
    let mut vertical = VerticalViewport::default();
    vertical.pan(range(100.0, 200.0), 123.0, 400.0, false);
    let shown = vertical.manual.unwrap();
    assert!(close(shown.maximum - shown.minimum, 100.0));
}

#[test]
fn a_logarithmic_pan_moves_by_ratio_and_never_leaves_the_positive_prices() {
    let mut vertical = VerticalViewport::default();
    let origin = range(10.0, 1000.0);
    vertical.pan(origin, -500.0, 500.0, true);
    let low = vertical.manual.unwrap();
    assert!(low.minimum > 0.0 && low.is_valid(true), "{low:?}");
    assert!(close(low.maximum / low.minimum, 100.0), "the ratio is kept");
    vertical.pan(origin, -1.0e9, 500.0, true);
    assert_eq!(
        vertical.manual,
        Some(low),
        "a drag too far to draw is refused"
    );
    vertical.pan(origin, 100.0, 500.0, true);
    let shown = vertical.manual.unwrap();
    assert!(close(shown.minimum.ln() - 10f64.ln(), 0.2 * 100f64.ln()));
}

#[test]
fn an_undrawable_pan_leaves_the_range_alone() {
    let mut vertical = VerticalViewport::default();
    vertical.pan(range(1.0, 2.0), f32::NAN, 500.0, false);
    assert!(vertical.is_auto());
    vertical.pan(range(1.0, 2.0), 10.0, 0.0, false);
    assert!(vertical.is_auto());
    vertical.pan(range(f64::NAN, 2.0), 10.0, 100.0, false);
    assert!(vertical.is_auto());
    vertical.pan(range(-5.0, 2.0), 10.0, 100.0, true);
    assert!(vertical.is_auto(), "a log scale has no negative prices");
}

#[test]
fn autoscale_returns_the_range_the_data_asks_for() {
    let mut vertical = VerticalViewport::default();
    let auto = range(100.0, 200.0);
    assert_eq!(vertical.resolve(auto, false), auto);
    vertical.pan(auto, 100.0, 500.0, false);
    assert_ne!(vertical.resolve(auto, false), auto);
    vertical.reset();
    assert_eq!(vertical.resolve(auto, false), auto);
    assert!(vertical.is_default());
}

#[test]
fn a_manual_range_does_not_follow_the_data() {
    let mut vertical = VerticalViewport::default();
    vertical.pan(range(100.0, 200.0), 50.0, 500.0, false);
    let first = vertical.resolve(range(100.0, 200.0), false);
    let later = vertical.resolve(range(5000.0, 6000.0), false);
    assert_eq!(
        first, later,
        "it would snap back on the next frame otherwise"
    );
}

#[test]
fn a_saved_range_a_log_scale_cannot_draw_falls_back_to_autoscale() {
    let vertical = VerticalViewport {
        zoom: 1.0,
        manual: Some(range(-5.0, 10.0)),
    };
    let auto = range(1.0, 2.0);
    assert_eq!(vertical.resolve(auto, true), auto);
}

#[test]
fn the_axis_drag_stretches_the_automatic_range_about_its_centre() {
    let origin = VerticalViewport::default();
    let mut vertical = origin;
    vertical.stretch(&origin, 0.5, false);
    assert!(close(vertical.zoom, 2.0));
    let shown = vertical.resolve(range(100.0, 200.0), false);
    assert!(close(shown.minimum, 125.0) && close(shown.maximum, 175.0));
    assert!(vertical.is_auto(), "autoscale keeps following the bars");
}

#[test]
fn the_axis_drag_is_limited() {
    let origin = VerticalViewport::default();
    let mut vertical = origin;
    vertical.stretch(&origin, 1.0e-9, false);
    assert_eq!(vertical.zoom, ZOOM_LIMITS.1);
    vertical.stretch(&origin, 1.0e9, false);
    assert_eq!(vertical.zoom, ZOOM_LIMITS.0);
}

#[test]
fn the_axis_drag_scales_a_manual_range_where_it_stands() {
    let origin = VerticalViewport {
        zoom: 1.0,
        manual: Some(range(100.0, 200.0)),
    };
    let mut vertical = origin;
    vertical.stretch(&origin, 2.0, false);
    let shown = vertical.manual.unwrap();
    assert!(close(shown.minimum, 50.0) && close(shown.maximum, 250.0));
}

#[test]
fn the_logarithmic_axis_drag_scales_in_log_space() {
    let range = range(10.0, 1000.0);
    let scaled = range.scaled(2.0, true).unwrap();
    assert!(close(scaled.minimum, 1.0) && close(scaled.maximum, 10000.0));
}

#[test]
fn a_range_never_collapses_to_nothing() {
    assert!(range(100.0, 200.0).scaled(1.0e-30, false).is_none());
    assert!(range(100.0, 200.0).scaled(0.0, false).is_none());
    assert!(range(100.0, 200.0).scaled(f64::NAN, false).is_none());
    assert!(range(200.0, 100.0).scaled(2.0, false).is_none());
}

// MARK: Whole view

#[test]
fn resetting_returns_to_the_newest_bars_at_the_natural_scale() {
    let mut view = ChartViewport::default();
    view.horizontal.visible = 40;
    view.horizontal.right_offset = 12.5;
    view.vertical.manual = Some(range(1.0, 2.0));
    view.vertical.zoom = 3.0;
    view.reset();
    assert_eq!(view, ChartViewport::default());
}

#[test]
fn a_saved_view_comes_back_as_it_was() {
    let mut view = ChartViewport::default();
    view.horizontal.right_offset = -7.25;
    view.vertical.manual = Some(range(60_000.0, 70_000.0));
    let json = serde_json::to_string(&view.saved()).unwrap();
    let mut restored = ChartViewport::default();
    restored.restore(serde_json::from_str(&json).unwrap());
    assert_eq!(restored.horizontal.right_offset, -7.25);
    assert_eq!(restored.vertical.manual, view.vertical.manual);
}

#[test]
fn a_layout_saved_before_the_viewport_decodes_as_the_newest_bars() {
    let saved: SavedViewport = serde_json::from_str("{}").unwrap();
    assert_eq!(saved, SavedViewport::default());
    let mut view = ChartViewport::default();
    view.restore(saved);
    assert!(view.horizontal.follows_latest() && view.vertical.is_auto());
}

#[test]
fn a_corrupt_saved_view_is_not_restored() {
    let mut view = ChartViewport::default();
    view.restore(SavedViewport {
        margin_folded: false,
        right_offset: f64::NAN,
        price_range: Some(range(5.0, 1.0)),
    });
    assert!(view.horizontal.follows_latest() && view.vertical.is_auto());
}

// MARK: Pan gesture

fn gesture(view: &ChartViewport) -> PanGesture {
    PanGesture::begin(view, range(100.0, 200.0))
}

#[test]
fn a_horizontal_drag_leaves_autoscale_on_despite_a_shaky_hand() {
    let mut view = ChartViewport::default();
    let mut drag = gesture(&view);
    drag.update(&mut view, (80.0, 2.5), 10.0, 400.0, 1000, false);
    assert!(close(view.horizontal.right_offset, 8.0));
    assert!(view.vertical.is_auto());
}

#[test]
fn a_vertical_drag_takes_the_price_range_with_the_whole_distance() {
    let mut view = ChartViewport::default();
    let mut drag = gesture(&view);
    drag.update(&mut view, (0.0, 3.0), 10.0, 400.0, 1000, false);
    assert!(view.vertical.is_auto(), "not yet");
    drag.update(&mut view, (0.0, 40.0), 10.0, 400.0, 1000, false);
    let shown = view.vertical.manual.expect("autoscale is off");
    assert!(
        close(shown.minimum, 110.0) && close(shown.maximum, 210.0),
        "the distance before the lock-in counts: {shown:?}"
    );
}

#[test]
fn a_diagonal_drag_moves_both_ways_at_once() {
    let mut view = ChartViewport::default();
    let mut drag = gesture(&view);
    drag.update(&mut view, (-50.0, -100.0), 10.0, 400.0, 1000, false);
    assert!(close(view.horizontal.right_offset, -5.0));
    let shown = view.vertical.manual.unwrap();
    assert!(close(shown.minimum, 75.0) && close(shown.maximum, 175.0));
}

#[test]
fn dragging_back_to_the_start_returns_the_chart_where_it_was() {
    let mut view = ChartViewport::default();
    let mut drag = gesture(&view);
    drag.update(&mut view, (90.0, 60.0), 10.0, 400.0, 1000, false);
    drag.update(&mut view, (0.0, 0.0), 10.0, 400.0, 1000, false);
    assert!(close(view.horizontal.right_offset, 0.0));
    let shown = view.vertical.manual.unwrap();
    assert!(close(shown.minimum, 100.0) && close(shown.maximum, 200.0));
}

#[test]
fn a_new_drag_starts_from_the_manual_range_the_last_one_left() {
    let mut view = ChartViewport::default();
    let mut first = gesture(&view);
    first.update(&mut view, (0.0, 40.0), 10.0, 400.0, 1000, false);
    let shown = view.vertical.manual.unwrap();
    let mut second = PanGesture::begin(&view, shown);
    second.update(&mut view, (0.0, 40.0), 10.0, 400.0, 1000, false);
    let shown = view.vertical.manual.unwrap();
    assert!(close(shown.minimum, 120.0) && close(shown.maximum, 220.0));
}

// MARK: Zoom to a rectangle

mod zoom_to_a_rectangle {
    use super::super::zoom::{self, MIN_SELECTION, Selection, Slots};
    use super::*;
    use crate::model::chart::canvas::visible_window;

    const PLOT: (f32, f32, f32, f32) = (100.0, 20.0, 700.0, 420.0);

    /// The slots a plot of `PLOT`'s width lays over `view`, as the card computes them.
    fn slots_of(view: &HorizontalViewport, total: usize, reserved: usize) -> Slots {
        let window = visible_window(total, view.visible, view.right_offset, reserved);
        Slots {
            widths: None,
            first: window.start as f64 - f64::from(window.lead),
            left: f64::from(PLOT.0),
            width: f64::from(PLOT.2 - PLOT.0) / (view.visible + reserved) as f64,
        }
    }

    /// The slot coordinates the plot's left and right edges show for `view`.
    fn edges(view: &HorizontalViewport, total: usize, reserved: usize) -> (f64, f64) {
        let right = (total + reserved) as f64 - view.right_offset;
        (right - (view.visible + reserved) as f64, right)
    }

    #[test]
    fn corners_dragged_in_any_direction_give_the_same_rectangle() {
        let (a, b) = ((200.0, 80.0), (320.0, 260.0));
        let expected = Selection::between(a, b, PLOT);
        assert_eq!(Selection::between(b, a, PLOT), expected);
        assert_eq!(Selection::between((a.0, b.1), (b.0, a.1), PLOT), expected);
        assert_eq!(Selection::between((b.0, a.1), (a.0, b.1), PLOT), expected);
        assert_eq!((expected.left, expected.right), (200.0, 320.0));
        assert_eq!((expected.top, expected.bottom), (80.0, 260.0));
    }

    #[test]
    fn a_rectangle_is_cut_to_the_plot_and_never_not_a_number() {
        let s = Selection::between((-50.0, -50.0), (5000.0, 5000.0), PLOT);
        assert_eq!((s.left, s.top, s.right, s.bottom), PLOT);
        let s = Selection::between((f32::NAN, 100.0), (f32::INFINITY, f32::NAN), PLOT);
        assert!(
            [s.left, s.right, s.top, s.bottom]
                .iter()
                .all(|v| v.is_finite())
        );
        assert!(s.left <= s.right && s.top <= s.bottom);
    }

    #[test]
    fn a_click_sized_rectangle_zooms_nothing() {
        let view = HorizontalViewport::default();
        let slots = slots_of(&view, 1000, 10);
        let thin = Selection::between((300.0, 100.0), (300.0 + MIN_SELECTION - 0.5, 300.0), PLOT);
        assert!(!thin.spans_time());
        assert_eq!(zoom::horizontal(&thin, &slots, 1000, 10, 120), None);
        let flat = Selection::between((300.0, 100.0), (400.0, 100.0 + MIN_SELECTION - 0.5), PLOT);
        assert!(flat.spans_time() && !flat.spans_price());
        assert!(zoom::horizontal(&flat, &slots, 1000, 10, 120).is_some());
        let zero = Selection::between((300.0, 100.0), (300.0, 100.0), PLOT);
        assert_eq!(zoom::horizontal(&zero, &slots, 1000, 10, 120), None);
    }

    #[test]
    fn the_selected_bars_fill_the_plot_within_half_a_bar() {
        for (offset, reserved) in [(0.0, 10), (0.0, 0), (250.0, 10), (-6.5, 4), (333.3, 0)] {
            let view = HorizontalViewport {
                visible: 120,
                right_offset: offset,
            };
            let total = 1000;
            let slots = slots_of(&view, total, reserved);
            let s = Selection::between((220.0, 60.0), (520.0, 200.0), PLOT);
            let zoomed = zoom::horizontal(&s, &slots, total, reserved, 120).expect("zooms");
            let (first, last) = edges(&zoomed, total, reserved);
            let (want_first, want_last) = (slots.at(s.left), slots.at(s.right));
            assert!(
                (first - want_first).abs() <= 0.5 + 1e-9,
                "offset {offset}: left edge {first} vs {want_first}"
            );
            assert!(
                (last - want_last).abs() <= 0.5 + 1e-9,
                "offset {offset}: right edge {last} vs {want_last}"
            );
            assert!(zoomed.visible < view.visible, "it zooms in");
        }
    }

    #[test]
    fn a_zoom_into_old_history_stays_there() {
        let view = HorizontalViewport {
            visible: 120,
            right_offset: 600.0,
        };
        let slots = slots_of(&view, 1000, 10);
        let s = Selection::between((150.0, 60.0), (400.0, 200.0), PLOT);
        let zoomed = zoom::horizontal(&s, &slots, 1000, 10, 120).expect("zooms");
        assert!(
            zoomed.right_offset > 500.0,
            "still hundreds of bars back, not at the newest: {}",
            zoomed.right_offset
        );
        assert!(!zoomed.follows_latest());
    }

    #[test]
    fn a_narrow_selection_grows_to_the_fewest_bars_about_its_centre() {
        let view = HorizontalViewport::default();
        let total = 1000;
        let slots = slots_of(&view, total, 0);
        // 20 points wide is under 4 bars of 5 points each.
        let s = Selection::between((300.0, 60.0), (320.0, 200.0), PLOT);
        let zoomed = zoom::horizontal(&s, &slots, total, 0, 120).expect("zooms");
        assert_eq!(zoomed.visible, MIN_VISIBLE);
        let (first, last) = edges(&zoomed, total, 0);
        let centre = (slots.at(s.left) + slots.at(s.right)) / 2.0;
        assert!(((first + last) / 2.0 - centre).abs() < 1e-6);
    }

    #[test]
    fn the_result_always_respects_the_pan_limits() {
        // A selection in the empty space past the newest bar cannot push the view out of bounds.
        let view = HorizontalViewport {
            visible: 120,
            right_offset: -80.0,
        };
        let total = 300;
        let slots = slots_of(&view, total, 5);
        let s = Selection::between((500.0, 60.0), (700.0, 200.0), PLOT);
        let zoomed = zoom::horizontal(&s, &slots, total, 5, 120).expect("zooms");
        let (low, high) = zoomed.offset_limits(total);
        assert!(zoomed.right_offset >= low && zoomed.right_offset <= high);
        assert!(zoomed.right_offset.is_finite());
        assert!(zoomed.visible >= MIN_VISIBLE);
    }

    #[test]
    fn unusable_geometry_is_refused_not_propagated() {
        let s = Selection::between((200.0, 60.0), (400.0, 200.0), PLOT);
        let slots = |first, width| Slots {
            widths: None,
            first,
            left: 100.0,
            width,
        };
        assert_eq!(zoom::horizontal(&s, &slots(0.0, 0.0), 10, 0, 120), None);
        assert_eq!(
            zoom::horizontal(&s, &slots(0.0, f64::NAN), 10, 0, 120),
            None
        );
        assert_eq!(
            zoom::horizontal(&s, &slots(f64::NAN, 5.0), 10, 0, 120),
            None
        );
        assert_eq!(
            zoom::horizontal(&s, &slots(0.0, f64::INFINITY), 10, 0, 120),
            None
        );
        // An empty chart still gives a clamped, finite answer or nothing.
        if let Some(view) = zoom::horizontal(&s, &slots(0.0, 5.0), 0, 0, 120) {
            assert!(view.right_offset.is_finite());
        }
    }

    #[test]
    fn a_huge_history_keeps_its_precision() {
        let total = 2_000_000;
        let view = HorizontalViewport {
            visible: 120,
            right_offset: 1_500_000.5,
        };
        let slots = slots_of(&view, total, 10);
        let s = Selection::between((200.0, 60.0), (420.0, 200.0), PLOT);
        let zoomed = zoom::horizontal(&s, &slots, total, 10, 120).expect("zooms");
        let (first, last) = edges(&zoomed, total, 10);
        assert!((first - slots.at(s.left)).abs() <= 0.5 + 1e-6);
        assert!((last - slots.at(s.right)).abs() <= 0.5 + 1e-6);
    }

    #[test]
    fn a_portion_shows_the_bars_across_it_however_few_and_keeps_the_middle() {
        let view = HorizontalViewport::default();
        let total = 1000;
        let slots = slots_of(&view, total, 0);
        // 20 points wide is 4 bars of 5 points: a chart grows that to 20, a picture keeps it.
        let s = Selection::between((300.0, 60.0), (320.0, 200.0), PLOT);
        let portion = zoom::portion(&s, &slots, total).expect("a portion");
        assert_eq!(portion.visible, 4);
        let (first, last) = edges(&portion, total, 0);
        let centre = (slots.at(s.left) + slots.at(s.right)) / 2.0;
        assert!(((first + last) / 2.0 - centre).abs() < 1e-6);
        assert_eq!(
            zoom::horizontal(&s, &slots, total, 0, 120).unwrap().visible,
            20
        );
    }

    #[test]
    fn a_portion_agrees_with_a_zoom_where_the_chart_may_show_that_many_bars() {
        for (offset, reserved) in [(0.0, 10), (250.0, 0), (-6.5, 4)] {
            let view = HorizontalViewport {
                visible: 120,
                right_offset: offset,
            };
            let total = 1000;
            let slots = slots_of(&view, total, reserved);
            let s = Selection::between((220.0, 60.0), (520.0, 200.0), PLOT);
            let portion = zoom::portion(&s, &slots, total).expect("a portion");
            let zoomed = zoom::horizontal(&s, &slots, total, reserved, 120).expect("zooms");
            // The same slots, which the picture counts with none reserved.
            assert_eq!(
                (portion.visible, edges(&portion, total, 0)),
                (zoomed.visible + reserved, edges(&zoomed, total, reserved)),
                "offset {offset}, reserved {reserved}"
            );
        }
    }

    #[test]
    fn a_portion_may_lie_in_the_empty_space_past_the_newest_bar() {
        let view = HorizontalViewport {
            visible: 40,
            right_offset: -4.0,
        };
        let total = 300;
        let slots = slots_of(&view, total, 5);
        let s = Selection::between((500.0, 60.0), (700.0, 200.0), PLOT);
        let portion = zoom::portion(&s, &slots, total).expect("a portion");
        assert!(portion.right_offset < 0.0, "{}", portion.right_offset);
        let (first, last) = edges(&portion, total, 0);
        assert!((first - slots.at(s.left)).abs() <= 0.5 + 1e-9);
        assert!((last - slots.at(s.right)).abs() <= 0.5 + 1e-9);
    }

    #[test]
    fn a_portion_always_leaves_a_bar_to_draw() {
        let slots = Slots {
            widths: None,
            first: 0.0,
            left: PLOT.0 as f64,
            width: 10.0,
        };
        // Far past the newest bar, and far before the oldest.
        let s = Selection::between((100.0, 60.0), (700.0, 200.0), PLOT);
        for first in [-100_000.0, 100_000.0] {
            let portion = zoom::portion(
                &s,
                &Slots {
                    first,
                    ..slots.clone()
                },
                50,
            )
            .expect("a portion");
            let window = visible_window(50, portion.visible, portion.right_offset, 0);
            assert!(window.count() >= 1, "first {first}: {portion:?}");
        }
        let s = Selection::between((200.0, 60.0), (400.0, 200.0), PLOT);
        assert_eq!(zoom::portion(&s, &slots, 0), None, "no bars, no portion");
    }

    #[test]
    fn a_portion_refuses_what_a_zoom_refuses() {
        let slots = slots_of(&HorizontalViewport::default(), 1000, 10);
        let thin = Selection::between((300.0, 100.0), (300.0 + MIN_SELECTION - 0.5, 300.0), PLOT);
        assert_eq!(zoom::portion(&thin, &slots, 1000), None);
        let s = Selection::between((200.0, 60.0), (400.0, 200.0), PLOT);
        let flat = |first, width| Slots {
            widths: None,
            first,
            left: 100.0,
            width,
        };
        assert_eq!(zoom::portion(&s, &flat(0.0, 0.0), 10), None);
        assert_eq!(zoom::portion(&s, &flat(f64::NAN, 5.0), 10), None);
    }

    #[test]
    fn a_price_range_is_sorted_and_valid_for_the_scale() {
        assert_eq!(
            zoom::price_range(110.0, 90.0, false),
            Some(PriceRange::new(90.0, 110.0))
        );
        // Negative prices are fine on a linear scale and refused on a log one.
        assert!(zoom::price_range(-5.0, 5.0, false).is_some());
        assert_eq!(zoom::price_range(-5.0, 5.0, true), None);
        assert_eq!(zoom::price_range(0.0, 5.0, true), None);
        assert!(zoom::price_range(0.5, 5.0, true).is_some());
    }

    #[test]
    fn a_degenerate_price_range_is_refused() {
        assert_eq!(zoom::price_range(10.0, 10.0, false), None);
        assert_eq!(zoom::price_range(f64::NAN, 10.0, false), None);
        assert_eq!(zoom::price_range(1.0, f64::INFINITY, false), None);
        // Thinner than a billionth of the price cannot be drawn.
        assert_eq!(zoom::price_range(1e6, 1e6 + 1e-4, false), None);
        // A tiny instrument is fine when the range is relatively wide.
        assert!(zoom::price_range(1.0e-7, 1.5e-7, false).is_some());
        assert!(zoom::price_range(1.0e-7, 1.5e-7, true).is_some());
    }

    #[test]
    fn a_log_range_keeps_its_ratio() {
        // The card reads these prices from the log scale's inverse; the range stores them as is.
        let (low, high) = (0.002_f64, 0.5_f64);
        let range = zoom::price_range(high, low, true).expect("valid");
        assert!(close(range.maximum / range.minimum, high / low));
        assert!(range.minimum > 0.0);
    }
}

#[test]
fn the_slot_middle_under_a_point_stays_inside_the_plot() {
    use super::zoom::Slots;
    // Slots 10 wide from x = 100; the plot ends in the middle of one and begins 7 into one.
    let slots = Slots {
        widths: None,
        first: 5.7,
        left: 100.0,
        width: 10.0,
    };
    let plot = (100.0, 200.0);
    assert!((slots.middle_under(144.0, plot) - 148.0).abs() < 1e-3);
    assert!((slots.middle_under(152.9, plot) - 148.0).abs() < 1e-3);
    assert!((slots.middle_under(153.1, plot) - 158.0).abs() < 1e-3);
    // The cut slot at the left has its middle at 98, off the plot: the next one stands in.
    assert!((slots.middle_under(101.0, plot) - 108.0).abs() < 1e-3);
    assert!((slots.middle_under(200.0, plot) - 198.0).abs() < 1e-3);
    // No slot middle to stand on, or no slots at all: the point stays.
    assert_eq!(slots.middle_under(101.0, (100.0, 102.0)), 101.0);
    let none = Slots {
        widths: None,
        width: 0.0,
        ..slots
    };
    assert_eq!(none.middle_under(150.0, (150.0, 150.0)), 150.0);
}

// MARK: Zoom transitions

/// The ease for a zoom from `from_span` to `to_span` slots about the point `f` of the way across
/// the plot, and the units that point lies at.
fn anchored_ease(
    axis: BarAxis<'_>,
    (from_span, from_offset): (f64, f64),
    to_span: f64,
    f: f64,
) -> (ease::HorizontalEase, f64) {
    let anchor = axis.right_edge(from_offset) - (1.0 - f) * from_span;
    let ease = ease::HorizontalEase {
        from_span,
        from_offset,
        to_span,
        to_offset: axis.offset_at(anchor + (1.0 - f) * to_span),
    };
    (ease, anchor)
}

#[test]
fn a_zoom_transition_keeps_the_anchor_still_on_even_and_uneven_slots() {
    let widths = uneven();
    for (axis, f) in [
        (BarAxis::new(1000, 10, None), 0.3),
        (BarAxis::new(1000, 10, Some(&widths)), 0.7),
        (BarAxis::new(1000, 10, Some(&widths)), 1.0),
    ] {
        for (from, to) in [((110.0, 200.0), 330.0), ((330.0, 40.0), 30.0)] {
            let (ease, anchor) = anchored_ease(axis, from, to, f);
            for progress in [0.0, 0.1, 0.5, 0.9, 1.0] {
                let (span, offset) = ease.at(progress, axis);
                let seen = axis.right_edge(offset) - (1.0 - f) * span;
                assert!(close(seen, anchor), "{progress}: {seen} vs {anchor}");
            }
            let (span, offset) = ease.at(1.0, axis);
            assert!(close(span, to) && close(offset, ease.to_offset));
            let (span, offset) = ease.at(0.0, axis);
            assert!(close(span, from.0) && close(offset, from.1));
        }
    }
}

#[test]
fn a_zoom_transition_changes_spacing_at_an_even_pace_and_never_overshoots() {
    let axis = BarAxis::new(1000, 0, None);
    let (ease, _) = anchored_ease(axis, (100.0, 50.0), 25.0, 0.5);
    let spacing = |progress: f64| 1.0 / ease.at(progress, axis).0;
    let step = spacing(0.25) - spacing(0.0);
    assert!(close(spacing(0.5) - spacing(0.25), step));
    assert!(close(spacing(1.0) - spacing(0.75), step));
    assert_eq!(ease::cubic_out(0.0), 0.0);
    assert_eq!(ease::cubic_out(1.0), 1.0);
    assert!(ease::cubic_out(0.5) > 0.5 && ease::cubic_out(2.0) == 1.0);
}

#[test]
fn bars_that_arrive_move_both_ends_of_a_transition() {
    let axis = BarAxis::new(1000, 0, None);
    let (mut ease, _) = anchored_ease(axis, (100.0, 50.0), 50.0, 1.0);
    let before = ease.at(0.5, axis).1;
    ease.arrived(3.0);
    assert!(close(ease.at(0.5, axis).1, before + 3.0));
}

#[test]
fn a_view_fitted_tighter_than_the_floor_zooms_both_ways() {
    let mut view = HorizontalViewport::default();
    view.fit(3, 1000);
    view.set_visible(2, 1000);
    assert_eq!(view.visible, 2);
    view.set_visible(10, 1000);
    view.set_visible(4, 1000);
    assert_eq!(view.visible, 4);
    // Back at the usual floor, it is the floor again.
    view.set_visible(40, 1000);
    view.set_visible(4, 1000);
    assert_eq!(view.visible, MIN_VISIBLE);
}
