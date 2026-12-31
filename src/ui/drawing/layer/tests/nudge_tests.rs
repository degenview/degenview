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
fn arrows_move_a_candle_across_and_a_tick_up_or_down() {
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

    // The rig's candles are written in whole numbers, so their tick is 1.
    rig.key(Key::ArrowUp);
    for (after, before) in anchors(&rig, id).iter().zip(&before) {
        assert_eq!(after.time_ms, before.time_ms);
        assert_eq!(after.price, before.price + 1.0);
    }
    rig.key(Key::ArrowDown);
    for (after, before) in anchors(&rig, id).iter().zip(&before) {
        assert!((after.price - before.price).abs() < 1e-9);
    }
    assert_eq!(rig.undo_steps, steps + 4, "each press is a step");
}

#[test]
fn the_tick_is_the_markets_own_where_it_has_one() {
    let finer = |mut bar: Kline| {
        bar.close = 105.25;
        bar
    };
    let declared = |rig: &mut Rig| rig.price_step = PriceStep::even(0.5);
    let from_candles = |rig: &mut Rig| {
        rig.data = std::mem::take(&mut rig.data)
            .into_iter()
            .map(finer)
            .collect()
    };
    type Setup<'a> = &'a dyn Fn(&mut Rig);
    let cases: [(Setup, f64); 2] = [(&declared, 0.5), (&from_candles, 0.01)];
    for (setup, tick) in cases {
        let (mut rig, id) = selected_rect();
        setup(&mut rig);
        let before = anchors(&rig, id);
        rig.key(Key::ArrowUp);
        let after = anchors(&rig, id);
        assert!(
            (after[0].price - before[0].price - tick).abs() < 1e-9,
            "{tick}"
        );
    }
}

#[test]
fn the_tick_is_the_one_at_the_first_points_price() {
    let (mut rig, id) = selected_rect();
    rig.price_step = Some(PriceStep::Banded(&[(0.0, 0.05), (100.0, 0.1)]));
    rig.drawings[0].anchors_mut()[0].price = 100.0;
    let second = anchors(&rig, id)[1].price;
    for (key, by) in [
        (Key::ArrowDown, -0.05),
        (Key::ArrowUp, 0.0),
        (Key::ArrowUp, 0.1),
    ] {
        rig.key(key);
        let after = anchors(&rig, id);
        assert!((after[0].price - 100.0 - by).abs() < 1e-9, "{by}");
        assert!((after[1].price - second - by).abs() < 1e-9, "{by}");
    }
}

#[test]
fn a_selection_on_two_sides_of_an_edge_moves_as_one() {
    let mut rig = Rig::new();
    let (a, b) = (rig.rect_with(0.0), rig.rect_with(300.0));
    rig.selected = vec![a, b];
    rig.price_step = Some(PriceStep::Banded(&[(0.0, 0.05), (100.0, 0.1)]));
    rig.drawings[0].anchors_mut()[0].price = 99.9;
    rig.drawings[1].anchors_mut()[0].price = 100.5;

    // 99.95, 100, 100.1, 100.2, 100.3.
    for _ in 0..5 {
        rig.key(Key::ArrowUp);
    }

    for (id, price) in [(a, 100.3), (b, 100.9)] {
        let after = anchors(&rig, id)[0].price;
        assert!((after - price).abs() < 1e-9, "{after}, not {price}");
    }
}

#[test]
fn on_a_logarithmic_scale_a_nudge_keeps_the_shape() {
    let (mut rig, id) = selected_rect();
    rig.scale = scale(true);
    let before = anchors(&rig, id);

    rig.key(Key::ArrowUp);

    let after = anchors(&rig, id);
    assert!((after[0].price - before[0].price - 1.0).abs() < 1e-9);
    let ratio = |anchors: &[Anchor]| anchors[1].price / anchors[0].price;
    assert!((ratio(&after) - ratio(&before)).abs() < 1e-12);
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

#[test]
fn presses_read_with_a_release_in_one_frame_are_not_lost() {
    let (press, release) = (
        key_event(Key::ArrowRight, true),
        key_event(Key::ArrowRight, false),
    );
    // With the key already down, a slow frame holds: another tap, or a last repeat.
    let cases = [
        ("tap", vec![release.clone(), press.clone(), release.clone()]),
        ("repeat", vec![press.clone(), release]),
    ];
    for (case, late) in cases {
        let (mut rig, id) = selected_rect();
        let before = anchors(&rig, id);
        rig.frame(vec![press.clone()]);
        rig.frame(late);
        let after = anchors(&rig, id);
        assert_eq!(after[0].time_ms, before[0].time_ms + 2 * 60_000, "{case}");
    }
}

#[test]
fn a_move_does_not_overwrite_a_change_made_under_it() {
    // An undo, another Mac or an MCP client, while the arrow or the button is still down.
    type Hold<'a> = &'a dyn Fn(&mut Rig, u64);
    type LetGo<'a> = &'a dyn Fn(&mut Rig);
    let arrow: (Hold, LetGo) = (
        &|rig, _| rig.frame(vec![key_event(Key::ArrowRight, true)]),
        &|rig| rig.frame(vec![key_event(Key::ArrowRight, false)]),
    );
    let mouse: (Hold, LetGo) = (
        &|rig, id| {
            let at = rig.body(id);
            rig.move_to(at);
            rig.press(at);
            rig.move_to(at + vec2(150.0, 0.0));
            rig.move_to(at + vec2(200.0, 0.0));
        },
        &|rig| {
            let at = rig.ctx.input(|input| input.pointer.latest_pos());
            rig.release(at.expect("a pointer"));
        },
    );
    for (case, (hold, let_go)) in [("arrow", arrow), ("mouse", mouse)] {
        let (mut rig, id) = selected_rect();
        hold(&mut rig, id);
        assert!(rig.layer.gesture.is_some(), "{case}: a move is under way");
        for anchor in rig.drawings[0].anchors_mut() {
            anchor.price += 5.0;
        }
        let changed = anchors(&rig, id);
        rig.settle();
        let_go(&mut rig);
        rig.settle();
        assert_eq!(anchors(&rig, id), changed, "{case}");
    }
}

#[test]
fn a_click_that_ends_a_move_finds_the_drawing_where_it_is_shown() {
    let (mut rig, id) = selected_rect();
    let from = rig.body(id);
    for _ in 0..3 {
        rig.frame(vec![key_event(Key::ArrowRight, true)]);
    }
    // The press arrives while the arrow is still down: what is on screen is the moved drawing.
    rig.click(from + vec2(300.0, 0.0));
    assert_eq!(rig.selected, vec![id]);
}

#[test]
fn escape_and_a_release_read_in_one_frame_are_taken_in_order() {
    let (press, release, escape) = (
        key_event(Key::ArrowRight, true),
        key_event(Key::ArrowRight, false),
        key_event(Key::Escape, true),
    );
    let cases = [
        ("escape first", [escape.clone(), release.clone()], 0),
        ("release first", [release, escape], 1),
    ];
    for (case, late, stored) in cases {
        let (mut rig, id) = selected_rect();
        let before = anchors(&rig, id);
        rig.frame(vec![press.clone()]);
        rig.frame(late.to_vec());
        let after = anchors(&rig, id);
        assert_eq!(
            after[0].time_ms,
            before[0].time_ms + stored * 60_000,
            "{case}"
        );
    }
}

#[test]
fn a_drag_ended_for_undo_is_not_stored_when_let_go() {
    let (mut rig, id) = selected_rect();
    let before = anchors(&rig, id);
    let steps = rig.undo_steps;
    let at = rig.body(id);
    rig.move_to(at);
    rig.press(at);
    rig.move_to(at + vec2(150.0, 0.0));
    rig.move_to(at + vec2(200.0, 0.0));
    assert!(rig.layer.gesture.is_some(), "a drag is under way");

    assert!(rig.layer.end_move_for_history().is_none());
    rig.release(at + vec2(200.0, 0.0));

    assert_eq!(anchors(&rig, id), before);
    assert_eq!(rig.undo_steps, steps);
}
