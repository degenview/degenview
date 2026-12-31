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
