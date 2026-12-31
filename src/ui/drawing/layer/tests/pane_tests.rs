//! Drawing on a script's pane, as TradingView does it: the first click fixes the pane, the points
//! are the pane's own values, and lines across the panes are seen from each.

use super::*;

const PANE: u64 = 3;

fn on_pane() -> Rig {
    let mut rig = Rig::new();
    rig.pane = Some(PANE);
    rig
}

#[test]
fn a_drawing_made_on_a_pane_is_filed_under_it_in_the_panes_values() {
    let mut rig = on_pane();
    rig.place(Tool::TrendLine);
    let line = rig.last();
    assert_eq!(line.pane(), Some(PANE));
    let first = line.anchors()[0];
    let expected = rig.scale.price(POINTS[0].y);
    assert!(
        (first.price - expected).abs() < 1e-3,
        "{first:?} is the pane's value under the pointer"
    );
}

#[test]
fn a_drawing_made_on_the_price_plot_has_no_pane() {
    let mut rig = Rig::new();
    rig.place(Tool::TrendLine);
    assert_eq!(rig.last().pane(), None);
}

#[test]
fn a_ruler_measured_on_a_pane_is_of_that_pane() {
    let mut rig = on_pane();
    rig.modifiers = Modifiers::SHIFT;
    rig.click(POINTS[0]);
    rig.modifiers = Modifiers::NONE;
    rig.move_to(POINTS[1]);
    let measure = rig.layer.measure_drawing().expect("a measurement");
    assert_eq!(measure.pane(), Some(PANE));
}

#[test]
fn a_drag_that_leaves_the_pane_ends_on_its_edge() {
    let mut rig = on_pane();
    rig.tool = Tool::TrendLine;
    rig.drag(POINTS[0], pos2(1300.0, 700.0));
    let ends = rig.last().anchors();
    let (bottom, right) = (rig.scale.price(PLOT.bottom()), PLOT.right());
    assert!(
        (ends[1].price - bottom).abs() < 1e-3,
        "the end is held to the pane's bottom, not {}",
        ends[1].price
    );
    assert!(rig.proj().point(ends[1]).x <= right);
}

#[test]
fn a_pane_drawing_is_picked_only_on_its_own_pane() {
    let mut rig = on_pane();
    rig.place(Tool::TrendLine);
    let id = rig.last().id();
    rig.tool = Tool::Cursor;
    let middle = rig
        .px(rig.last().anchors()[0])
        .lerp(rig.px(rig.last().anchors()[1]), 0.5);

    rig.pane = None;
    rig.selected.clear();
    rig.click(middle);
    assert!(rig.selected.is_empty(), "the price plot does not see it");

    rig.pane = Some(PANE + 1);
    rig.click(middle);
    assert!(rig.selected.is_empty(), "another pane does not either");

    rig.pane = Some(PANE);
    rig.click(middle);
    assert_eq!(rig.selected, vec![id]);
}

#[test]
fn a_price_drawing_is_not_seen_on_a_pane() {
    let mut rig = Rig::new();
    rig.place(Tool::TrendLine);
    rig.tool = Tool::Cursor;
    let middle = rig
        .px(rig.last().anchors()[0])
        .lerp(rig.px(rig.last().anchors()[1]), 0.5);
    rig.pane = Some(PANE);
    rig.click(middle);
    assert!(rig.selected.is_empty());
}

#[test]
fn a_vertical_line_is_picked_from_every_pane() {
    let mut rig = on_pane();
    rig.place(Tool::VerticalLine);
    let line = rig.last().clone();
    assert_eq!(line.pane(), Some(PANE));
    let x = rig.px(line.anchors()[0]).x;
    rig.tool = Tool::Cursor;
    for pane in [None, Some(PANE + 1), Some(PANE)] {
        rig.pane = pane;
        rig.selected.clear();
        rig.click(pos2(x, 60.0));
        assert_eq!(rig.selected, vec![line.id()], "picked from {pane:?}");
    }
}

#[test]
fn a_crossline_reaches_other_panes_as_its_vertical_line_only() {
    let mut rig = on_pane();
    rig.place(Tool::Crossline);
    let line = rig.last().clone();
    let at = rig.px(line.anchors()[0]);
    rig.tool = Tool::Cursor;

    // From another pane its horizontal part is not there to be picked, and its vertical part is
    // only seen.
    rig.pane = None;
    rig.selected.clear();
    rig.click(pos2(at.x + 200.0, at.y));
    assert!(
        rig.selected.is_empty(),
        "no horizontal line on the price plot"
    );
    rig.click(pos2(at.x, at.y + 60.0));
    assert!(rig.selected.is_empty(), "not picked there");
    let seen = rig
        .layer
        .cache
        .get(&(line.id(), None))
        .and_then(|entry| entry.screen.clone())
        .expect("painted on the price plot");
    assert!(
        seen.lines.iter().all(|path| path
            .windows(2)
            .all(|pair| (pair[0].x - pair[1].x).abs() < 0.01)),
        "only a vertical line"
    );

    rig.pane = Some(PANE);
    rig.click(pos2(at.x + 200.0, at.y));
    assert_eq!(
        rig.selected,
        vec![line.id()],
        "its horizontal line on its own pane"
    );
}

#[test]
fn tools_that_read_the_candles_are_refused_on_a_pane() {
    let refused = [
        Tool::RegressionTrend,
        Tool::LongPosition,
        Tool::ShortPosition,
        Tool::PositionForecast,
        Tool::BarsPattern,
        Tool::GhostFeed,
        Tool::AnchoredVwap,
        Tool::FixedRangeVolumeProfile,
        Tool::AnchoredVolumeProfile,
    ];
    for tool in Tool::GROUPED {
        assert_eq!(
            tool.reads_candles(),
            refused.contains(&tool),
            "{tool:?} and the candles"
        );
    }
    for tool in refused {
        let mut rig = Rig::new();
        rig.place(tool);
        assert_eq!(
            rig.drawings.len(),
            1,
            "{tool:?} is placed on the price plot"
        );

        let mut rig = on_pane();
        rig.tool = tool;
        let count = match tool.spec().placement {
            Placement::Points(count) => usize::from(count),
            _ => 1,
        };
        for point in &POINTS[..count] {
            rig.click(*point);
        }
        assert!(rig.drawings.is_empty(), "{tool:?} is not placed on a pane");
        assert!(!rig.drafting(), "{tool:?} starts nothing on a pane");
    }
}

#[test]
fn the_magnet_has_no_candle_to_take_a_pane_value_from() {
    // A point between the candles' prices (low 90, open 100): 95.
    let between = pos2(250.0, 250.0);
    for (pane, snaps) in [(None, true), (Some(PANE), false)] {
        let mut rig = Rig::new();
        rig.pane = pane;
        rig.magnet = MagnetMode::Strong;
        rig.tool = Tool::TrendLine;
        rig.click(between);
        rig.click(pos2(650.0, 250.0));
        let first = rig.last().anchors()[0];
        let under_pointer = rig.scale.price(between.y);
        assert_eq!(
            (first.price - under_pointer).abs() > 1e-3,
            snaps,
            "{pane:?}: {first:?} against the {under_pointer} under the pointer"
        );
    }
}

#[test]
fn a_pane_drawing_takes_a_chart_own_id_and_is_never_offered_to_share() {
    let mut rig = on_pane();
    rig.place(Tool::HorizontalLine);
    let line = rig.last().clone();
    assert!(
        !menu::is_price_line(&line),
        "a value is not a price to alert"
    );
    assert!(line.id() < crate::model::drawings::synced::FIRST_ID);
}

#[test]
fn a_gesture_stays_on_the_pane_it_began_on() {
    let mut rig = on_pane();
    rig.tool = Tool::ParallelChannel;
    assert_eq!(rig.layer.engaged_pane(), None);
    rig.click(POINTS[0]);
    rig.click(POINTS[1]);
    assert!(rig.drafting());
    assert_eq!(rig.layer.engaged_pane(), Some(Some(PANE)));
    rig.click(POINTS[2]);
    assert!(!rig.drafting());
    rig.tool = Tool::Cursor;
    rig.settle();
    assert_eq!(rig.layer.engaged_pane(), None, "nothing is held any more");
    assert_eq!(rig.last().pane(), Some(PANE));
}

#[test]
fn the_editor_of_a_text_not_yet_added_floats_over_its_own_pane() {
    let mut rig = on_pane();
    rig.tool = Tool::Text;
    rig.click(POINTS[0]);
    assert!(rig.layer.is_editing_text());
    let frame = DrawingFrame::new(&rig.drawings, rig.tool, None, rig.next_id);
    assert_eq!(rig.layer.overlay_pane(&frame), Some(PANE));
}

#[test]
fn what_is_abandoned_with_its_pane_leaves_the_chart_to_the_pointer() {
    let mut rig = on_pane();
    rig.modifiers = Modifiers::COMMAND;
    rig.move_to(POINTS[0]);
    rig.press(POINTS[0]);
    rig.move_to(POINTS[1]);
    assert_eq!(rig.layer.engaged_pane(), Some(Some(PANE)));
    // The pane is removed under the held box: the card abandons it and must be free to run the
    // layer on the pane under the pointer again.
    rig.layer.abandon();
    assert_eq!(rig.layer.engaged_pane(), None);
}
