//! Measuring with Shift from the cursor: the two gestures, what takes the measurement off, that
//! it is never a drawing, and that Shift on a drawing or with a tool in hand does what it did.

use super::*;

// Each stands in the middle of a bar's 100 px slot, where a point placed there lands.
const FROM: Pos2 = pos2(250.0, 200.0);
const TO: Pos2 = pos2(450.0, 110.0);
const AWAY: Pos2 = pos2(750.0, 300.0);

/// The measurement's two ends on screen, if one is up.
fn ends(rig: &Rig) -> Option<(Pos2, Pos2)> {
    match rig.layer.measure_drawing()? {
        Drawing::Ruler { a, b, .. } => Some((rig.px(a), rig.px(b))),
        other => panic!("not a measurement: {other:?}"),
    }
}

fn assert_ends(rig: &Rig, from: Pos2, to: Pos2) {
    let (a, b) = ends(rig).expect("a measurement");
    assert!(
        a.distance(from) < 1.0 && b.distance(to) < 1.0,
        "{a:?} {b:?}"
    );
}

/// A click with Shift held, which is let go afterwards.
fn shift_click(rig: &mut Rig, at: Pos2) {
    rig.modifiers = Modifiers::SHIFT;
    rig.click(at);
    rig.modifiers = Modifiers::NONE;
}

fn shift_drag(rig: &mut Rig, from: Pos2, to: Pos2) {
    rig.modifiers = Modifiers::SHIFT;
    rig.drag(from, to);
    rig.modifiers = Modifiers::NONE;
}

fn assert_never_a_drawing(rig: &Rig, drawings: usize) {
    assert_eq!(rig.drawings.len(), drawings);
    assert_eq!(rig.drawings.iter().filter(|d| d.is_ruler()).count(), 0);
}

#[test]
fn shift_and_a_drag_measures_and_leaves_no_drawing() {
    let mut rig = Rig::new();
    rig.modifiers = Modifiers::SHIFT;
    rig.move_to(FROM);
    rig.press(FROM);
    rig.move_to(pos2(300.0, 150.0));
    assert!(rig.layer.claims_drag(), "the chart must not pan");
    rig.move_to(TO);
    rig.release(TO);
    rig.modifiers = Modifiers::NONE;
    rig.move_to(AWAY);
    rig.settle();
    assert_ends(&rig, FROM, TO);
    assert!(
        !rig.layer.claims_drag(),
        "it is fixed: the chart pans again"
    );
    assert_never_a_drawing(&rig, 0);
    assert_eq!(rig.undo_steps, 0);
    assert_eq!(rig.tool, Tool::Cursor);
    assert!(rig.selected.is_empty());
}

#[test]
fn shift_click_then_a_click_measures_with_or_without_shift_still_held() {
    for held in [false, true] {
        let mut rig = Rig::new();
        shift_click(&mut rig, FROM);
        // The end follows the pointer, Shift or not.
        rig.move_to(AWAY);
        assert_ends(&rig, FROM, AWAY);
        // Nothing is held down: a drag begun elsewhere on the chart is not the measurement's.
        assert!(!rig.layer.claims_drag());
        if held {
            shift_click(&mut rig, TO);
        } else {
            rig.click(TO);
        }
        rig.move_to(AWAY);
        assert_ends(&rig, FROM, TO);
        assert!(!rig.layer.claims_drag(), "held: {held}");
        assert_never_a_drawing(&rig, 0);
        assert_eq!(rig.undo_steps, 0);
    }
}

#[test]
fn the_second_point_can_be_dragged_into_place() {
    let mut rig = Rig::new();
    shift_click(&mut rig, FROM);
    rig.drag(AWAY, TO);
    assert_ends(&rig, FROM, TO);
    assert!(!rig.layer.claims_drag());
}

#[test]
fn the_next_click_takes_it_off_and_does_nothing_else() {
    let mut rig = Rig::new();
    let id = rig.rect_with(300.0);
    rig.selected.clear();
    shift_drag(&mut rig, FROM, TO);
    let on_the_rectangle = rig.body(id);
    rig.click(on_the_rectangle);
    assert!(ends(&rig).is_none());
    assert!(rig.selected.is_empty(), "the click was spent on it");
    // The click after that is the cursor's again.
    rig.click(on_the_rectangle);
    assert_eq!(rig.selected, vec![id]);
}

#[test]
fn shift_click_on_a_finished_measurement_starts_the_next() {
    let mut rig = Rig::new();
    shift_drag(&mut rig, FROM, TO);
    shift_click(&mut rig, AWAY);
    rig.move_to(pos2(850.0, 250.0));
    assert_ends(&rig, AWAY, pos2(850.0, 250.0));
}

#[test]
fn escape_takes_it_off_and_keeps_the_selection() {
    for finished in [false, true] {
        let mut rig = Rig::new();
        let id = rig.rect_with(300.0);
        rig.selected = vec![id];
        if finished {
            shift_drag(&mut rig, FROM, TO);
        } else {
            shift_click(&mut rig, FROM);
        }
        rig.selected = vec![id];
        rig.escape_consumed = false;
        rig.key(Key::Escape);
        assert!(ends(&rig).is_none(), "finished: {finished}");
        assert!(rig.escape_consumed, "the workspace must not act on it too");
        assert_eq!(rig.selected, vec![id]);
        assert!(!rig.layer.claims_drag());
    }
}

#[test]
fn escape_during_a_drag_leaves_nothing_holding_the_chart() {
    let mut rig = Rig::new();
    rig.modifiers = Modifiers::SHIFT;
    rig.move_to(FROM);
    rig.press(FROM);
    rig.move_to(TO);
    rig.key(Key::Escape);
    assert!(ends(&rig).is_none());
    // egui ends a drag on Escape: the rest of the press neither measures nor stays claimed.
    rig.move_to(AWAY);
    rig.release(AWAY);
    rig.modifiers = Modifiers::NONE;
    rig.settle();
    assert!(ends(&rig).is_none());
    assert!(!rig.layer.claims_drag());
}

#[test]
fn a_right_click_takes_it_off_without_a_menu() {
    for finished in [false, true] {
        let mut rig = Rig::new();
        if finished {
            shift_drag(&mut rig, FROM, TO);
        } else {
            shift_click(&mut rig, FROM);
        }
        rig.right_click(AWAY);
        assert!(ends(&rig).is_none(), "finished: {finished}");
        assert!(rig.background_click.is_none(), "finished: {finished}");
        rig.right_click(AWAY);
        assert!(
            rig.background_click.is_some(),
            "the next one is the chart's"
        );
    }
}

#[test]
fn dragging_the_chart_takes_a_finished_measurement_off() {
    let mut rig = Rig::new();
    shift_drag(&mut rig, FROM, TO);
    rig.move_to(AWAY);
    rig.press(AWAY);
    rig.move_to(AWAY + vec2(60.0, 0.0));
    assert!(ends(&rig).is_none());
    assert!(!rig.layer.claims_drag(), "so the chart pans");
    rig.release(AWAY + vec2(60.0, 0.0));
}

#[test]
fn shift_on_a_drawing_selects_on_a_click_and_measures_on_a_drag() {
    let mut rig = Rig::new();
    let id = rig.rect_with(0.0);
    rig.selected.clear();
    let before = rig.drawings.clone();
    let at = rig.body(id);
    // A drag over a drawing outside the selection measures and moves nothing, as on TradingView.
    rig.modifiers = Modifiers::SHIFT;
    rig.move_to(at);
    rig.press(at);
    rig.move_to(at + vec2(80.0, 30.0));
    assert!(rig.layer.claims_drag());
    assert!(ends(&rig).is_some(), "the drag measures");
    rig.release(at + vec2(80.0, 30.0));
    rig.modifiers = Modifiers::NONE;
    assert_eq!(rig.drawings, before);
    // Let go, it stays up; the click below takes it off with the selection.
    // A click adds it to the selection, and takes it out again.
    shift_click(&mut rig, at);
    assert_eq!(rig.selected, vec![id]);
    assert!(ends(&rig).is_none());
    shift_click(&mut rig, at);
    assert!(rig.selected.is_empty());
    // So does one that also takes a finished measurement off.
    shift_drag(&mut rig, TO, AWAY);
    shift_click(&mut rig, at);
    assert!(ends(&rig).is_none());
    assert_eq!(rig.selected, vec![id]);
}

#[test]
fn shift_on_empty_chart_keeps_the_selection() {
    let mut rig = Rig::new();
    let id = rig.rect_with(0.0);
    rig.selected = vec![id];
    rig.settle();
    shift_click(&mut rig, AWAY);
    assert_eq!(rig.selected, vec![id]);
    rig.click(TO);
    assert_eq!(rig.selected, vec![id]);
    shift_drag(&mut rig, AWAY, TO);
    assert_eq!(rig.selected, vec![id]);
}

#[test]
fn a_drag_without_shift_measures_nothing() {
    let mut rig = Rig::new();
    rig.drag(FROM, TO);
    rig.click(AWAY);
    assert!(ends(&rig).is_none());
    assert!(!rig.layer.claims_drag());
}

#[test]
fn with_a_tool_in_hand_shift_constrains_as_before() {
    let mut rig = Rig::with_tool(Tool::TrendLine);
    shift_click(&mut rig, FROM);
    shift_click(&mut rig, pos2(400.0, 190.0));
    assert!(ends(&rig).is_none());
    let line = rig.last().anchors();
    assert!((rig.px(line[1]).y - FROM.y).abs() < 1.0, "held level");
}

#[test]
fn another_tool_or_cursor_takes_the_measurement() {
    let take: [fn(&mut Rig); 4] = [
        |rig| rig.tool = Tool::TrendLine,
        |rig| rig.cursor = CursorMode::Eraser,
        |rig| rig.cursor = CursorMode::Demonstration,
        |rig| rig.layer.abandon(),
    ];
    for (index, take) in take.into_iter().enumerate() {
        let mut rig = Rig::new();
        shift_drag(&mut rig, FROM, TO);
        take(&mut rig);
        rig.settle();
        assert!(ends(&rig).is_none(), "case {index}");
    }
}

#[test]
fn the_other_picking_cursors_measure_too() {
    for cursor in [CursorMode::Dot, CursorMode::Arrow] {
        let mut rig = Rig::new();
        rig.cursor = cursor;
        shift_drag(&mut rig, FROM, TO);
        assert_ends(&rig, FROM, TO);
    }
}

#[test]
fn losing_focus_drops_an_unfinished_measurement_and_keeps_a_finished_one() {
    let mut rig = Rig::new();
    shift_click(&mut rig, FROM);
    rig.focused = false;
    rig.settle();
    assert!(ends(&rig).is_none());
    rig.focused = true;
    shift_drag(&mut rig, FROM, TO);
    rig.focused = false;
    rig.settle();
    assert_ends(&rig, FROM, TO);
}

#[test]
fn a_measurement_of_nothing_is_dropped() {
    let mut rig = Rig::new();
    shift_click(&mut rig, FROM);
    rig.click(FROM);
    assert!(ends(&rig).is_none());
    assert!(!rig.layer.claims_drag());
}

/// A click is judged by how far the pointer went, not by the bars its ends land on.
#[test]
fn a_wobble_onto_the_next_bar_is_still_the_first_click() {
    let mut rig = Rig::new();
    rig.modifiers = Modifiers::SHIFT;
    wobble_across_a_bar_edge(&mut rig);
    rig.modifiers = Modifiers::NONE;
    // Still waiting for the second click.
    rig.move_to(AWAY);
    assert_ends(&rig, FROM, AWAY);
    assert!(!rig.layer.claims_drag());
}

#[test]
fn shift_does_not_turn_the_magnet_off_for_a_measurement() {
    let mut rig = Rig::new();
    rig.magnet = MagnetMode::Strong;
    // Between the high (110) and the close (105) of the third bar, nearer the high.
    let at = pos2(250.0, rig.scale.y(109.0));
    shift_click(&mut rig, at);
    rig.click(TO);
    let (from, _) = ends(&rig).expect("a measurement");
    assert!((from.y - rig.scale.y(110.0)).abs() < 0.5, "{from:?}");
}

/// Presses with Shift held, then lets go of the button and of Shift within one frame.
fn shift_click_letting_go_at_once(rig: &mut Rig, at: Pos2) {
    rig.modifiers = Modifiers::SHIFT;
    rig.move_to(at);
    rig.press(at);
    let release = rig.button(at, false, PointerButton::Primary);
    rig.modifiers = Modifiers::NONE;
    rig.sent_modifiers = Modifiers::NONE;
    rig.frame(vec![release, Event::ModifiersChanged(Modifiers::NONE)]);
}

#[test]
fn a_click_means_the_modifiers_it_was_made_with() {
    let mut rig = Rig::new();
    shift_click_letting_go_at_once(&mut rig, FROM);
    rig.move_to(TO);
    assert_ends(&rig, FROM, TO);

    // The same click on a drawing adds it to the selection.
    let mut rig = Rig::new();
    let id = rig.rect_with(0.0);
    rig.selected.clear();
    let first = rig.rect_with(300.0);
    rig.selected = vec![first];
    rig.settle();
    let at = rig.body(id);
    shift_click_letting_go_at_once(&mut rig, at);
    assert!(rig.selected.contains(&first) && rig.selected.contains(&id));
}
