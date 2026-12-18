//! A middle click removes what the pointer is on, as on TradingView: the drawing, or the whole
//! selection it belongs to, in one undo step.

use super::*;
use crate::model::CursorMode;

/// A point inside the rectangle `rect_with(0.0)` makes, away from its edges: its corners stand on
/// the bars at 250 and 350.
const INSIDE: Pos2 = pos2(300.0, 215.0);

fn lock(rig: &mut Rig, index: usize) {
    rig.drawings[index].set_locked(true);
}

#[test]
fn it_removes_every_kind_of_drawing_in_one_undo_step() {
    for tool in Tool::GROUPED {
        let mut rig = Rig::new();
        rig.place(tool);
        let id = rig.last().id();
        rig.tool = Tool::Cursor;
        rig.selected.clear();
        rig.settle();
        let at = rig.body(id);
        let steps = rig.undo_steps;
        rig.middle_click(at);
        assert!(rig.drawings.is_empty(), "{tool:?} stayed at {at:?}");
        assert_eq!(rig.undo_steps, steps + 1, "{tool:?}: one step");
    }
}

#[test]
fn it_works_with_a_tool_armed_and_with_the_eraser_but_not_under_demonstration() {
    for (tool, cursor, removed) in [
        (Tool::TrendLine, CursorMode::Cross, true),
        (Tool::Cursor, CursorMode::Eraser, true),
        (Tool::Cursor, CursorMode::Demonstration, false),
    ] {
        let mut rig = Rig::new();
        let id = rig.rect_with(0.0);
        let at = rig.body(id);
        rig.selected.clear();
        rig.tool = tool;
        rig.cursor = cursor;
        rig.settle();
        rig.middle_click(at);
        assert_eq!(rig.drawings.is_empty(), removed, "{tool:?} {cursor:?}");
    }
}

#[test]
fn the_inside_of_a_filled_shape_is_a_target_only_while_it_is_selected() {
    let mut rig = Rig::new();
    let id = rig.rect_with(0.0);
    rig.selected.clear();
    rig.settle();
    rig.middle_click(INSIDE);
    assert_eq!(rig.ids(), [id]);
    rig.click(INSIDE);
    assert!(rig.selected.is_empty());
    rig.selected = vec![id];
    rig.settle();
    rig.middle_click(INSIDE);
    assert!(rig.drawings.is_empty());
}

#[test]
fn on_a_selected_drawing_it_takes_the_selection_and_on_another_only_that_one() {
    let mut rig = Rig::new();
    let a = rig.rect_with(0.0);
    let b = rig.rect_with(300.0);
    let c = rig.rect_with(600.0);
    rig.selected = vec![a, b];
    rig.settle();
    let (on_c, on_a) = (rig.body(c), rig.body(a));
    rig.middle_click(on_c);
    assert_eq!(rig.ids(), [a, b]);
    rig.selected = vec![a, b];
    let steps = rig.undo_steps;
    rig.middle_click(on_a);
    assert!(rig.drawings.is_empty());
    assert!(rig.selected.is_empty());
    assert_eq!(rig.undo_steps, steps + 1);
}

#[test]
fn a_locked_drawing_stays() {
    let mut rig = Rig::new();
    let id = rig.rect_with(0.0);
    let at = rig.body(id);
    lock(&mut rig, 0);
    rig.selected.clear();
    rig.settle();
    let steps = rig.undo_steps;
    rig.middle_click(at);
    assert_eq!(rig.ids(), [id]);
    assert_eq!(rig.undo_steps, steps);
}

#[test]
fn a_selection_holding_a_locked_drawing_is_asked_about_as_delete_does() {
    let mut rig = Rig::new();
    let a = rig.rect_with(0.0);
    let b = rig.rect_with(300.0);
    lock(&mut rig, 1);
    rig.selected = vec![a, b];
    rig.settle();
    let at = rig.body(a);
    rig.middle_click(at);
    assert_eq!(rig.ids(), [a, b], "nothing half done");
    assert_eq!(rig.remove_requested, Some(vec![a, b]));
}

#[test]
fn a_middle_drag_removes_nothing() {
    let mut rig = Rig::new();
    let id = rig.rect_with(0.0);
    let at = rig.body(id);
    rig.settle();
    rig.move_to(at);
    let down = rig.button(at, true, PointerButton::Middle);
    rig.frame(vec![down]);
    let to = at + vec2(60.0, 40.0);
    rig.move_to(to);
    rig.move_to(at);
    let up = rig.button(at, false, PointerButton::Middle);
    rig.frame(vec![up]);
    assert_eq!(rig.ids(), [id]);
}

#[test]
fn it_lands_where_the_button_came_up_though_the_pointer_has_moved_on_in_the_same_frame() {
    let mut rig = Rig::new();
    let id = rig.rect_with(0.0);
    let on = rig.body(id);
    let empty = pos2(900.0, 380.0);
    rig.selected.clear();
    rig.settle();

    let click = |rig: &mut Rig, at: Pos2, then: Pos2| {
        rig.move_to(at);
        let down = rig.button(at, true, PointerButton::Middle);
        rig.frame(vec![down]);
        let up = rig.button(at, false, PointerButton::Middle);
        rig.frame(vec![up, Event::PointerMoved(then)]);
    };
    click(&mut rig, empty, on);
    assert_eq!(rig.ids(), [id], "empty chart was clicked");
    click(&mut rig, on, on + vec2(0.0, 2.0));
    assert!(rig.drawings.is_empty(), "the drawing was clicked");
}

#[test]
fn a_left_and_a_right_click_land_where_the_button_came_up_too() {
    let mut rig = Rig::new();
    let id = rig.rect_with(0.0);
    let on = rig.body(id);
    let empty = pos2(900.0, 380.0);
    for button in [PointerButton::Primary, PointerButton::Secondary] {
        rig.selected.clear();
        rig.settle();
        rig.move_to(empty);
        let down = rig.button(empty, true, button);
        rig.frame(vec![down]);
        let up = rig.button(empty, false, button);
        rig.frame(vec![up, Event::PointerMoved(on)]);
        assert!(rig.selected.is_empty(), "{button:?} on empty chart");
        assert!(rig.layer.menu.is_none(), "{button:?} on empty chart");
    }
}
