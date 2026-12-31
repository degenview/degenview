//! Ctrl/⌘-drag on empty chart selects the drawings its box touches.

use super::*;

/// Two rectangles apart: their corners stand on the bars at 250 and 350, and at 550 and 650, and
/// both run from y 200 to 260.
fn two_rectangles() -> (Rig, u64, u64) {
    let mut rig = Rig::new();
    let a = rig.rect_with(0.0);
    let b = rig.rect_with(300.0);
    rig.selected.clear();
    rig.settle();
    (rig, a, b)
}

fn select_box(rig: &mut Rig, from: Pos2, to: Pos2) {
    rig.modifiers = Modifiers::COMMAND;
    rig.drag(from, to);
    rig.modifiers = Modifiers::NONE;
}

#[test]
fn a_box_adds_what_it_touches_and_delete_takes_all_of_it_in_one_step() {
    let (mut rig, a, b) = two_rectangles();
    // Over one edge of the first only: touching is enough.
    select_box(&mut rig, pos2(180.0, 180.0), pos2(260.0, 300.0));
    assert_eq!(rig.selected, [a]);
    select_box(&mut rig, pos2(700.0, 300.0), pos2(500.0, 150.0));
    assert_eq!(rig.selected, [a, b]);
    // An empty box keeps the selection.
    select_box(&mut rig, pos2(850.0, 40.0), pos2(900.0, 90.0));
    assert_eq!(rig.selected, [a, b]);

    let steps = rig.undo_steps;
    rig.key(Key::Delete);
    assert!(rig.drawings.is_empty());
    assert_eq!(rig.undo_steps, steps + 1);
}

#[test]
fn a_box_takes_every_kind_of_drawing() {
    let mut missed = Vec::new();
    for tool in Tool::GROUPED {
        let mut rig = Rig::new();
        rig.place(tool);
        let id = rig.last().id();
        rig.tool = Tool::Cursor;
        rig.selected.clear();
        rig.settle();
        // A small box where a click would pick it, then one over the whole chart.
        let at = rig.body(id);
        let small = Rect::from_center_size(at, vec2(6.0, 6.0));
        if !rig.screen_of(id).touches(small, false) {
            missed.push(format!("{tool:?}: a small box at {at:?}"));
        }
        select_box(&mut rig, pos2(1.0, 1.0), pos2(999.0, 399.0));
        if rig.selected != [id] {
            missed.push(format!("{tool:?}: a box over the whole chart"));
        }
    }
    assert!(missed.is_empty(), "{missed:#?}");
}

#[test]
fn the_inside_of_a_shape_is_not_touched() {
    let (mut rig, ..) = two_rectangles();
    select_box(&mut rig, pos2(280.0, 215.0), pos2(320.0, 245.0));
    assert!(rig.selected.is_empty(), "{:?}", rig.selected);
}

#[test]
fn escape_mid_drag_puts_the_selection_back() {
    let (mut rig, a, b) = two_rectangles();
    rig.selected = vec![a];
    rig.settle();
    rig.modifiers = Modifiers::COMMAND;
    let from = pos2(500.0, 150.0);
    rig.move_to(from);
    rig.press(from);
    rig.move_to(pos2(700.0, 300.0));
    assert_eq!(rig.selected, [a, b]);
    rig.key(Key::Escape);
    assert_eq!(rig.selected, [a]);
    assert!(rig.escape_consumed);
    rig.release(pos2(700.0, 300.0));
    assert_eq!(rig.selected, [a]);
}

#[test]
fn without_command_a_drag_of_empty_chart_is_the_charts() {
    let (mut rig, a, _) = two_rectangles();
    rig.selected = vec![a];
    rig.settle();
    rig.drag(pos2(500.0, 150.0), pos2(700.0, 300.0));
    assert!(rig.selected.is_empty());
    assert!(!rig.layer.claims_drag());
}

#[test]
fn a_box_on_a_pane_takes_that_panes_drawings_and_keeps_the_price_plots() {
    let mut rig = Rig::new();
    let price = rig.rect_with(0.0);
    rig.pane = Some(3);
    let own = rig.rect_with(300.0);
    rig.selected = vec![price];
    rig.settle();
    select_box(&mut rig, pos2(100.0, 100.0), pos2(900.0, 350.0));
    assert_eq!(rig.selected, [price, own]);
}

#[test]
fn a_box_takes_locked_drawings_but_none_that_are_hidden() {
    let (mut rig, a, b) = two_rectangles();
    let mut locked = rig.drawings[0].clone();
    locked.set_locked(true);
    rig.drawings[0] = locked;
    select_box(&mut rig, pos2(100.0, 100.0), pos2(900.0, 350.0));
    assert_eq!(rig.selected, [a, b]);

    rig.selected.clear();
    rig.hide_all = true;
    rig.settle();
    select_box(&mut rig, pos2(100.0, 100.0), pos2(900.0, 350.0));
    assert!(rig.selected.is_empty(), "{:?}", rig.selected);
}

#[test]
fn a_box_let_go_outside_the_plot_ends_there() {
    let (mut rig, a, b) = two_rectangles();
    select_box(&mut rig, pos2(100.0, 100.0), pos2(1400.0, 700.0));
    assert_eq!(rig.selected, [a, b]);
    assert!(rig.layer.gesture.is_none());
    assert!(!rig.layer.claims_drag());
}

#[test]
fn a_box_does_not_outlive_its_button() {
    // The window loses focus, or another tab is shown, and the release never reaches the chart.
    for away in ["focus", "tab"] {
        let (mut rig, ..) = two_rectangles();
        rig.modifiers = Modifiers::COMMAND;
        rig.move_to(pos2(100.0, 100.0));
        rig.press(pos2(100.0, 100.0));
        rig.move_to(pos2(150.0, 150.0));
        rig.modifiers = Modifiers::NONE;
        let at = pos2(150.0, 150.0);
        if away == "focus" {
            rig.focused = false;
            rig.frame(vec![Event::WindowFocused(false)]);
            rig.settle();
            rig.focused = true;
            rig.frame(vec![Event::WindowFocused(true)]);
        } else {
            let up = rig.button(at, false, PointerButton::Primary);
            rig.skip_frames(vec![up]);
        }
        rig.settle();
        rig.move_to(pos2(800.0, 350.0));
        rig.settle();
        assert!(rig.layer.gesture.is_none(), "{away}: a box is still held");
        assert!(rig.selected.is_empty(), "{away}: {:?}", rig.selected);
    }
}

#[test]
fn keys_and_tools_taken_up_under_a_held_box_leave_nothing_behind() {
    let (mut rig, a, b) = two_rectangles();
    rig.selected = vec![a];
    rig.settle();
    rig.modifiers = Modifiers::COMMAND;
    rig.move_to(pos2(500.0, 150.0));
    rig.press(pos2(500.0, 150.0));
    rig.move_to(pos2(700.0, 300.0));
    assert_eq!(rig.selected, [a, b]);
    rig.modifiers = Modifiers::NONE;
    rig.key(Key::Delete);
    rig.move_to(pos2(710.0, 300.0));
    assert!(
        rig.selected
            .iter()
            .all(|id| rig.drawings.iter().any(|drawing| drawing.id() == *id)),
        "selected {:?}, there is {:?}",
        rig.selected,
        rig.drawings.iter().map(Drawing::id).collect::<Vec<_>>()
    );
    rig.tool = Tool::TrendLine;
    rig.move_to(pos2(720.0, 300.0));
    rig.release(pos2(720.0, 300.0));
    rig.settle();
    assert!(rig.layer.gesture.is_none());
    let left = rig.drawings.len();
    rig.settle();
    assert_eq!(rig.drawings.len(), left);
}
