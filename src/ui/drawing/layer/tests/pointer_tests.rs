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
            .plates
            .get(&id)
            .into_iter()
            .flatten()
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
