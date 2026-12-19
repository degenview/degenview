//! Moving the selection with the arrow keys.

use super::*;

/// One key event; egui itself tells a first press from a repeat.
fn key_event(key: Key, pressed: bool) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

/// A rectangle, selected.
fn selected_rect() -> (Rig, u64) {
    let mut rig = Rig::new();
    let id = rig.rect_with(0.0);
    rig.selected = vec![id];
    (rig, id)
}

fn anchors(rig: &Rig, id: u64) -> Vec<Anchor> {
    let drawing = rig.drawings.iter().find(|d| d.id() == id).unwrap();
    drawing.anchors().to_vec()
}

#[test]
fn arrows_move_a_candle_across_and_a_step_up_or_down() {
    let (mut rig, id) = selected_rect();
    let before = anchors(&rig, id);
    let steps = rig.undo_steps;

    rig.key(Key::ArrowRight);
    for (after, before) in anchors(&rig, id).iter().zip(&before) {
        assert_eq!(after.time_ms, before.time_ms + 60_000);
        assert_eq!(after.price, before.price);
    }
    rig.key(Key::ArrowLeft);
    assert_eq!(anchors(&rig, id), before);

    rig.key(Key::ArrowUp);
    for (after, before) in anchors(&rig, id).iter().zip(&before) {
        assert_eq!(after.time_ms, before.time_ms);
        assert!(after.price > before.price);
    }
    rig.key(Key::ArrowDown);
    for (after, before) in anchors(&rig, id).iter().zip(&before) {
        assert!((after.price - before.price).abs() < 1e-3);
    }
    assert_eq!(rig.undo_steps, steps + 4, "each press is a step");
}

#[test]
fn a_held_arrow_is_one_move_and_one_undo_step() {
    let (mut rig, id) = selected_rect();
    let before = anchors(&rig, id);
    let steps = rig.undo_steps;

    for _ in 0..30 {
        rig.frame(vec![key_event(Key::ArrowRight, true)]);
    }
    assert_eq!(rig.undo_steps, steps, "nothing is stored while held");
    rig.frame(vec![key_event(Key::ArrowRight, false)]);

    assert_eq!(
        anchors(&rig, id)[0].time_ms,
        before[0].time_ms + 30 * 60_000
    );
    assert_eq!(rig.undo_steps, steps + 1);
}

#[test]
fn the_whole_selection_moves_in_one_step() {
    let mut rig = Rig::new();
    let a = rig.rect_with(0.0);
    let b = rig.rect_with(300.0);
    rig.selected = vec![a, b];
    let before = [anchors(&rig, a), anchors(&rig, b)];
    let steps = rig.undo_steps;

    rig.key(Key::ArrowRight);

    for (id, before) in [a, b].into_iter().zip(&before) {
        assert_eq!(anchors(&rig, id)[0].time_ms, before[0].time_ms + 60_000);
    }
    assert_eq!(rig.undo_steps, steps + 1);
}

#[test]
fn an_arrow_with_a_modifier_moves_nothing() {
    for modifiers in [Modifiers::SHIFT, Modifiers::ALT, primary_key()] {
        let (mut rig, id) = selected_rect();
        let before = anchors(&rig, id);
        let steps = rig.undo_steps;
        rig.modifiers = modifiers;
        rig.key(Key::ArrowRight);
        assert_eq!(anchors(&rig, id), before, "{modifiers:?}");
        assert_eq!(rig.undo_steps, steps, "{modifiers:?}");
    }
}

#[test]
fn drawings_locked_or_out_of_sight_stay_where_they_are() {
    type Setup = fn(&mut Rig, u64);
    let cases: [(&str, Setup); 3] = [
        ("locked", |rig, id| rig.run(Action::ToggleLock, &[id])),
        ("all hidden", |rig, _| rig.hide_all = true),
        ("hidden", |rig, id| rig.run(Action::Hide, &[id])),
    ];
    for (case, setup) in cases {
        let (mut rig, id) = selected_rect();
        setup(&mut rig, id);
        rig.selected = vec![id];
        let before = anchors(&rig, id);
        let steps = rig.undo_steps;
        rig.key(Key::ArrowRight);
        assert_eq!(anchors(&rig, id), before, "{case}");
        assert_eq!(rig.undo_steps, steps, "{case}");
    }
}

#[test]
fn escape_puts_a_held_move_back() {
    let (mut rig, id) = selected_rect();
    let before = anchors(&rig, id);
    let steps = rig.undo_steps;

    rig.frame(vec![key_event(Key::ArrowRight, true)]);
    rig.frame(vec![key_event(Key::Escape, true)]);
    // The key still down repeats, and starts nothing.
    rig.frame(vec![key_event(Key::ArrowRight, true)]);
    rig.frame(vec![key_event(Key::ArrowRight, false)]);

    assert_eq!(anchors(&rig, id), before);
    assert_eq!(rig.undo_steps, steps);
}

#[test]
fn another_key_stores_a_held_move_before_doing_its_own_work() {
    let (mut rig, _) = selected_rect();
    let steps = rig.undo_steps;

    rig.frame(vec![key_event(Key::ArrowRight, true)]);
    rig.frame(vec![key_event(Key::Delete, true)]);

    assert!(rig.drawings.is_empty(), "Delete still deletes");
    assert_eq!(rig.undo_steps, steps + 1);
}

#[test]
fn arrows_do_nothing_without_a_selection() {
    let (mut rig, id) = selected_rect();
    rig.selected.clear();
    let before = anchors(&rig, id);
    let steps = rig.undo_steps;

    for key in [
        Key::ArrowRight,
        Key::ArrowLeft,
        Key::ArrowUp,
        Key::ArrowDown,
    ] {
        rig.key(key);
        assert_eq!(anchors(&rig, id), before, "{key:?}");
    }
    assert_eq!(rig.undo_steps, steps);
}
