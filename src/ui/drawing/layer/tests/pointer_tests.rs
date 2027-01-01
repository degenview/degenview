//! How the pointer finds, selects and moves drawings: the margins, the press, the cursors.
//! Measured on TradingView (docs/drawing-tools.md).

use super::*;
use egui::CursorIcon;

const EMPTY: Pos2 = pos2(600.0, 400.0);

/// Where the rectangle `id` stands on screen: its anchors snap to bars, so not quite where it
/// was clicked.
fn bounds(rig: &mut Rig, id: u64) -> egui::Rect {
    let screen = rig.screen_of(id);
    egui::Rect::from_points(&screen.handles.iter().map(|h| h.pos).collect::<Vec<_>>())
}

/// On the top edge, between two handles.
fn edge(rect: egui::Rect) -> Pos2 {
    pos2(rect.left() + rect.width() / 4.0, rect.top())
}

/// Clear of the lines and the handles.
fn inside(rect: egui::Rect) -> Pos2 {
    rect.left_top() + rect.size() / 4.0
}

fn rectangle() -> (Rig, u64, egui::Rect) {
    let mut rig = Rig::new();
    let id = rig.rect_with(0.0);
    rig.selected.clear();
    rig.settle();
    let rect = bounds(&mut rig, id);
    (rig, id, rect)
}

#[test]
fn a_line_is_picked_within_three_points_of_its_paint() {
    let mut rig = Rig::new();
    rig.tool = Tool::TrendLine;
    rig.click(pos2(200.0, 300.0));
    rig.click(pos2(500.0, 300.0));
    rig.tool = Tool::Cursor;
    let id = rig.last().id();
    let width = rig.last().style().expect("styled").stroke.width;
    let reach = 3.0 + width / 2.0;
    for (offset, picked) in [(reach - 0.5, true), (reach + 1.0, false)] {
        rig.selected.clear();
        rig.settle();
        rig.click(pos2(300.0, 300.0 + offset));
        assert_eq!(rig.selected == [id], picked, "{offset}");
    }
}

#[test]
fn the_press_selects_and_a_drag_of_empty_chart_lets_go() {
    let (mut rig, id, rect) = rectangle();
    let at = edge(rect);
    rig.move_to(at);
    rig.press(at);
    assert_eq!(rig.selected, [id], "before the button comes up");
    rig.release(at);
    rig.drag(EMPTY, EMPTY + vec2(40.0, 0.0));
    assert!(rig.selected.is_empty());
}

#[test]
fn the_inside_moves_a_rectangle_only_once_it_is_selected() {
    let (mut rig, id, rect) = rectangle();
    let before = rig.drawings.clone();
    let at = inside(rect);
    rig.drag(at, at + vec2(60.0, 40.0));
    assert_eq!(rig.drawings, before, "the drag is the chart's");
    assert!(rig.selected.is_empty());

    rig.selected = vec![id];
    rig.settle();
    rig.drag(at, at + vec2(60.0, 40.0));
    assert_ne!(rig.drawings, before);
    assert_eq!(rig.selected, [id]);
}

#[test]
fn a_handle_drags_without_selecting_first_and_leaves_one_selected() {
    let (mut rig, id, rect) = rectangle();
    let other = rig.rect_with(300.0);
    rig.selected = vec![other];
    rig.settle();
    let before = rig.drawings[0].anchors();
    rig.drag(rect.left_top(), rect.left_top() - vec2(40.0, 30.0));
    assert_ne!(rig.drawings[0].anchors(), before);
    assert_eq!(rig.drawings.len(), 2);
    assert_eq!(rig.selected, [id]);
}

#[test]
fn command_and_a_drag_moves_a_copy_and_leaves_the_original() {
    let (mut rig, id, rect) = rectangle();
    let before = rig.drawings[0].anchors();
    let steps = rig.undo_steps;
    rig.modifiers = Modifiers::COMMAND;
    rig.drag(edge(rect), edge(rect) + vec2(0.0, 80.0));
    rig.modifiers = Modifiers::NONE;
    assert_eq!(rig.drawings.len(), 2);
    assert_eq!(rig.drawings[0].anchors(), before);
    assert_ne!(rig.drawings[1].anchors(), before);
    assert_eq!(rig.selected, [rig.drawings[1].id()]);
    assert_ne!(rig.selected, [id]);
    assert_eq!(rig.undo_steps, steps + 1);
}

#[test]
fn the_pointer_says_what_a_drag_would_do() {
    let (mut rig, _, rect) = rectangle();
    for (at, icon) in [
        (edge(rect), CursorIcon::PointingHand),
        (rect.left_top(), CursorIcon::ResizeNwSe),
        (rect.center_top(), CursorIcon::ResizeVertical),
        (rect.left_center(), CursorIcon::ResizeHorizontal),
    ] {
        rig.move_to(at);
        rig.settle();
        assert_eq!(rig.icon, icon, "{at:?}");
    }
    rig.move_to(inside(rect));
    rig.settle();
    assert!(!rig.layer.is_over_drawing());

    // With a drawing tool in hand nothing is picked up.
    rig.tool = Tool::TrendLine;
    rig.move_to(rect.left_top());
    rig.settle();
    assert!(!rig.layer.is_over_drawing());
    assert_eq!(rig.icon, CursorIcon::Crosshair);
}

#[test]
fn a_label_picks_and_moves_its_drawing() {
    for tool in [Tool::PositionForecast, Tool::PriceRange, Tool::InfoLine] {
        let mut rig = Rig::new();
        rig.place(tool);
        let id = rig.last().id();
        rig.tool = Tool::Cursor;
        rig.selected = vec![id];
        rig.settle();
        let screen = rig.screen_of(id);
        let width = rig.last().style().expect("styled").stroke.width;
        // A point of a label that is clear of the shape itself.
        let at = rig
            .layer
            .painted
            .get(&id)
            .into_iter()
            .flat_map(|words| &words.plates)
            .map(|plate| plate.center())
            .find(|at| {
                !screen.hits_body(*at, 3.0 + width / 2.0, false, false)
                    && screen.handle_at(*at, 8.0).is_none()
                    && PLOT.contains(*at)
            })
            .unwrap_or_else(|| panic!("{tool:?} has no label clear of its lines"));
        let before = rig.last().anchors();
        rig.drag(at, at + vec2(40.0, 20.0));
        assert_ne!(rig.last().anchors(), before, "{tool:?}");
        assert_eq!(rig.selected, [id], "{tool:?}");
    }
}

#[test]
fn a_dragged_copy_is_a_duplicate_it_keeps_group_and_sharing_in_one_step() {
    use crate::model::drawings::filing::GroupTag;
    use crate::model::drawings::synced::{FIRST_ID, Reach};

    let (mut rig, first, _) = rectangle();
    let second = rig.rect_with(300.0);
    rig.selected.clear();
    for drawing in &mut rig.drawings {
        let filing = drawing.filing_mut().expect("filed");
        filing.groups = vec![GroupTag {
            id: 7,
            name: "Levels".to_owned(),
            rev: 0,
        }];
        filing.reach = Some(Reach::Global);
    }
    // The first is one every chart of the market shows.
    rig.drawings[0] = rig.drawings[0].clone().with_id(FIRST_ID + 5);
    assert_ne!(first, second);
    rig.selected = vec![FIRST_ID + 5, second];
    rig.settle();
    let rect = bounds(&mut rig, second);
    let steps = rig.undo_steps;
    rig.modifiers = Modifiers::COMMAND;
    rig.drag(edge(rect), edge(rect) + vec2(0.0, 80.0));
    rig.modifiers = Modifiers::NONE;

    assert_eq!(rig.drawings.len(), 4);
    assert_eq!(rig.undo_steps, steps + 1);
    let copies = &rig.drawings[2..];
    assert!(copies[0].id() >= FIRST_ID && copies[0].id() != FIRST_ID + 5);
    for (copy, original) in copies.iter().zip(&rig.drawings[..2]) {
        assert_eq!(copy.filing(), original.filing());
    }
}

#[test]
fn a_channels_width_handle_shows_the_up_and_down_arrow() {
    let mut rig = Rig::new();
    rig.place(Tool::ParallelChannel);
    let id = rig.last().id();
    rig.tool = Tool::Cursor;
    rig.selected = vec![id];
    rig.settle();
    let handles = rig.screen_of(id).handles.clone();
    for (index, spot) in handles.iter().take(3).enumerate() {
        if !PLOT.contains(spot.pos) {
            continue;
        }
        rig.move_to(spot.pos);
        let icon = if index == 2 {
            CursorIcon::ResizeVertical
        } else {
            CursorIcon::Default
        };
        assert_eq!(rig.icon, icon, "{index}");
    }
}

#[test]
fn a_positions_handles_each_change_one_thing() {
    for tool in [Tool::LongPosition, Tool::ShortPosition] {
        let mut rig = Rig::new();
        rig.place(tool);
        let id = rig.last().id();
        rig.tool = Tool::Cursor;
        rig.selected = vec![id];
        rig.settle();
        // Dragged both across and down, so that what must not move would show it.
        let by = vec2(120.0, 20.0);
        for (index, icon) in [
            (1, CursorIcon::ResizeVertical),
            (2, CursorIcon::ResizeVertical),
            (3, CursorIcon::ResizeHorizontal),
            (0, CursorIcon::Default),
        ] {
            let at = rig.screen_of(id).handles[index].pos;
            rig.move_to(at);
            assert_eq!(rig.icon, icon, "{tool:?} {index}");
            let [entry, target, stop] = rig.last().anchors()[..] else {
                panic!("{tool:?} has three anchors");
            };
            rig.drag(at, at + by);
            let [new_entry, new_target, new_stop] = rig.last().anchors()[..] else {
                panic!("{tool:?} has three anchors");
            };
            assert_eq!(new_stop.time_ms, new_target.time_ms, "{tool:?} {index}");
            let kept = match index {
                1 => new_entry == entry && new_stop == stop && new_target.time_ms == target.time_ms,
                2 => new_entry == entry && new_target == target && new_stop.time_ms == stop.time_ms,
                3 => {
                    new_entry == entry
                        && new_target.price == target.price
                        && new_stop.price == stop.price
                }
                _ => new_target == target && new_stop == stop,
            };
            assert!(kept, "{tool:?} {index}");
            assert_ne!(
                [new_entry, new_target, new_stop],
                [entry, target, stop],
                "{tool:?} {index}"
            );
            rig.selected = vec![id];
            rig.settle();
        }
    }
}

#[test]
fn a_rotated_rectangles_width_arrow_follows_its_tilt() {
    // The axis on screen, and the arrow square to it.
    for (end, icon) in [
        (pos2(450.0, 250.0), CursorIcon::ResizeVertical),
        (pos2(400.0, 100.0), CursorIcon::ResizeNwSe),
        (pos2(400.0, 400.0), CursorIcon::ResizeNeSw),
    ] {
        let mut rig = Rig::new();
        rig.tool = Tool::RotatedRectangle;
        rig.click(pos2(250.0, 250.0));
        rig.click(end);
        rig.click(pos2(300.0, 330.0));
        rig.tool = Tool::Cursor;
        let id = rig.last().id();
        rig.selected = vec![id];
        rig.settle();
        let at = rig.screen_of(id).handles[2].pos;
        rig.move_to(at);
        assert_eq!(rig.icon, icon, "{end:?}");
    }
}

#[test]
fn a_copy_drag_is_decided_by_the_keys_at_the_press() {
    let (mut rig, _, rect) = rectangle();
    let at = edge(rect);
    rig.modifiers = Modifiers::COMMAND;
    rig.move_to(at);
    rig.press(at);
    // Let go of before the pointer has gone far enough to be a drag.
    rig.modifiers = Modifiers::NONE;
    rig.move_to(at + vec2(0.0, 40.0));
    rig.move_to(at + vec2(0.0, 80.0));
    rig.release(at + vec2(0.0, 80.0));
    assert_eq!(rig.drawings.len(), 2);
}

#[test]
fn a_click_that_wobbles_off_the_line_is_still_on_it() {
    let (mut rig, id, rect) = rectangle();
    let at = edge(rect);
    let off = at - vec2(0.0, 5.0);
    rig.move_to(at);
    rig.press(at);
    rig.move_to(off);
    rig.release(off);
    assert_eq!(rig.selected, [id]);
}

#[test]
fn a_command_click_within_one_frame_adds_to_what_is_selected_now() {
    let (mut rig, first, rect) = rectangle();
    let second = rig.rect_with(300.0);
    let third = rig.rect_with(150.0);
    rig.selected.clear();
    rig.settle();
    // A drag, and then the selection changed elsewhere (the Object tree).
    rig.drag(edge(rect), edge(rect) + vec2(0.0, 20.0));
    assert_eq!(rig.selected, [first]);
    rig.selected = vec![third];
    rig.settle();
    let rect = bounds(&mut rig, second);
    let at = edge(rect);
    rig.modifiers = Modifiers::COMMAND;
    rig.move_to(at);
    let down = rig.button(at, true, PointerButton::Primary);
    let up = rig.button(at, false, PointerButton::Primary);
    rig.frame(vec![down, up]);
    rig.settle();
    assert_eq!(rig.selected, [third, second]);
}

#[test]
fn an_empty_press_lets_go_of_a_selection_on_another_chart() {
    // The selection is the workspace's: this chart's own part of it is empty.
    let (mut rig, _, _) = rectangle();
    rig.let_go = false;
    rig.move_to(EMPTY);
    rig.press(EMPTY);
    assert!(rig.let_go);
    rig.release(EMPTY);

    // Command keeps it, on the press and on the click.
    rig.let_go = false;
    rig.modifiers = Modifiers::COMMAND;
    rig.click(EMPTY);
    assert!(!rig.let_go);
}

#[test]
fn a_positions_levels_stay_on_their_own_sides_of_the_entry() {
    for (tool, up) in [(Tool::LongPosition, 1.0), (Tool::ShortPosition, -1.0)] {
        // The handle, and where on screen it is dragged to: right across the other levels.
        for index in [0, 1, 2] {
            let mut rig = Rig::new();
            rig.place(tool);
            let id = rig.last().id();
            rig.tool = Tool::Cursor;
            rig.selected = vec![id];
            rig.settle();
            let at = rig.screen_of(id).handles[index].pos;
            // Target away from its side, stop likewise, the entry past the target.
            let to_y = match (index, up > 0.0) {
                (2, true) | (1, false) | (0, true) => 10.0,
                _ => 390.0,
            };
            rig.drag(at, pos2(at.x, to_y));
            let [entry, target, stop] = rig.last().anchors()[..] else {
                panic!("{tool:?} has three anchors");
            };
            assert!(up * target.price > up * entry.price, "{tool:?} {index}");
            assert!(up * stop.price < up * entry.price, "{tool:?} {index}");
        }
    }
}
