use super::*;
use eframe::egui::vec2;

#[test]
fn a_pane_too_small_for_the_mark_has_none() {
    let place = |width: f32, height: f32| {
        let pane = Rect::from_min_size(pos2(100.0, 50.0), vec2(width, height));
        let mark = place(pane);
        assert!(mark.is_none_or(|mark| pane.contains_rect(mark)));
        mark
    };
    let least = SIZE + 2.0 * INSET;
    assert!(place(least, MIN_PANE_HEIGHT).is_some());
    assert_eq!(place(least - 1.0, MIN_PANE_HEIGHT), None);
    assert_eq!(place(least, MIN_PANE_HEIGHT - 1.0), None);
}

#[test]
fn the_ink_reads_against_the_corner_it_stands_on() {
    assert_eq!(ink_on(Color32::BLACK), Color32::from_rgb(0xf4, 0xf6, 0xf8));
    assert_eq!(ink_on(Color32::WHITE), Color32::from_rgb(0x14, 0x17, 0x1c));
}
