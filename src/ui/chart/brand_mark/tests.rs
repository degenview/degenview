use super::*;

const NAME: f32 = 60.0;

fn pane(width: f32, height: f32) -> Rect {
    Rect::from_min_size(pos2(100.0, 50.0), vec2(width, height))
}

#[test]
fn the_mark_stands_inside_the_panes_bottom_left_corner() {
    let pane = pane(400.0, 200.0);
    let place = place(pane, NAME).expect("room for it");
    assert_eq!(place.icon.size(), vec2(HEIGHT, HEIGHT));
    assert_eq!(place.icon.left(), pane.left() + INSET);
    assert_eq!(place.icon.bottom(), pane.bottom() - INSET);
    let from = place.name_from.expect("the name fits");
    assert!(from > place.icon.right(), "the name follows the icon");
    assert!(from + NAME <= pane.right() - INSET, "and stays inside");
}

#[test]
fn a_narrow_pane_keeps_the_icon_alone_and_a_tiny_one_nothing() {
    let icon_only = place(pane(HEIGHT + 2.0 * INSET + 5.0, 200.0), NAME).expect("the icon fits");
    assert_eq!(icon_only.name_from, None);
    assert_eq!(place(pane(HEIGHT + 2.0 * INSET - 1.0, 200.0), NAME), None);
    assert_eq!(place(pane(400.0, MIN_PANE_HEIGHT - 1.0), NAME), None);
    assert!(place(pane(400.0, MIN_PANE_HEIGHT), NAME).is_some());
    // Exactly the room it needs, name included.
    let full = HEIGHT + HEIGHT * GAP_SHARE + NAME + 2.0 * INSET;
    assert!(place(pane(full, 200.0), NAME).is_some_and(|place| place.name_from.is_some()));
    assert!(place(pane(full - 0.5, 200.0), NAME).is_some_and(|place| place.name_from.is_none()));
}

#[test]
fn the_ink_reads_against_the_corner_it_stands_on() {
    assert_eq!(ink_on(Color32::BLACK), Color32::from_rgb(0xf4, 0xf6, 0xf8));
    assert_eq!(ink_on(Color32::WHITE), Color32::from_rgb(0x14, 0x17, 0x1c));
}
