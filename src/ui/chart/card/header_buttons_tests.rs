//! A card's own buttons, through the card's own draw: when they are seen, and what a press on them
//! does.

use super::canvas_tests::{Drawn, Harness, gather};
use super::*;
use crate::model::chart::canvas::ChartCanvas;
use eframe::egui::{PointerButton, Pos2, Rect, Shape, Vec2, vec2};

/// A chart that stands beside others in a grid, nothing pointing at it.
fn card(size: Vec2) -> Harness {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.size = size;
    harness.header = true;
    harness.card.set_closable(true);
    settle(&mut harness);
    harness
}

/// Frames until the fades are over; what the last one drew.
fn settle(harness: &mut Harness) -> Drawn {
    let mut shapes = Vec::new();
    for _ in 0..12 {
        harness.clock += 0.05;
        shapes = harness.frame().0;
    }
    gather(&shapes)
}

/// Where the star, the grip and the cross stand: the header's rightmost control.
fn group(harness: &Harness) -> Rect {
    let controls = harness.card.header_control_rects();
    controls
        .into_iter()
        .max_by(|a, b| a.right().total_cmp(&b.right()))
        .expect("the header was drawn")
}

fn star(harness: &Harness) -> Pos2 {
    group(harness).left_center() + vec2(12.0, 0.0)
}

fn cross(harness: &Harness) -> Pos2 {
    group(harness).right_center() - vec2(12.0, 0.0)
}

/// Whether the group and the price scale's button are painted, settled.
fn seen(harness: &mut Harness) -> [bool; 2] {
    let drawn = settle(harness);
    let group = group(harness);
    let plot = harness.card.probe.expect("the chart was drawn").plot;
    let scale = scale_menu::corner(plot, harness.card.body_rect).expect("room for it");
    [
        drawn.rects.iter().any(|(rect, _)| *rect == group),
        drawn
            .paths
            .iter()
            .flatten()
            .chain(drawn.segments.iter().flat_map(|(ends, _)| ends))
            .any(|point| scale.shrink(1.0).contains(*point)),
    ]
}

fn tap(harness: &mut Harness, at: Pos2) {
    harness.pointer = Some(at);
    harness.tap = true;
    harness.frame();
    harness.frame();
}

#[test]
fn a_cards_own_buttons_are_seen_only_while_the_pointer_is_on_it() {
    let mut harness = card(vec2(640.0, 400.0));
    assert_eq!(seen(&mut harness), [false; 2], "at rest");
    harness.pointer = Some(harness.card.body_rect.center());
    assert_eq!(seen(&mut harness), [true; 2], "under the pointer");
    harness.pointer = None;
    assert_eq!(seen(&mut harness), [false; 2], "once it has left");
}

#[test]
fn a_touch_screen_has_no_pointer_to_bring_them_up_so_they_stay() {
    let mut harness = card(vec2(640.0, 400.0));
    harness.finger = true;
    let centre = harness.card.body_rect.center();
    tap(&mut harness, centre);
    harness.pointer = None;
    assert_eq!(seen(&mut harness), [true; 2]);
}

#[test]
fn a_press_on_a_button_counts_once_it_can_be_seen() {
    let mut harness = card(vec2(640.0, 400.0));
    let (star, cross) = (star(&harness), cross(&harness));
    tap(&mut harness, cross);
    assert!(
        !harness.asked.remove_requested,
        "nothing was there to press"
    );

    settle(&mut harness);
    tap(&mut harness, cross);
    assert!(harness.asked.remove_requested);
    assert!(!harness.asked.toggle_favorite);
    tap(&mut harness, star);
    assert!(harness.asked.toggle_favorite);
}

#[test]
fn the_trade_pills_and_the_group_each_take_their_own_presses() {
    use degenview_brokers::Side;

    let mut harness = card(vec2(520.0, 400.0));
    let live = &mut harness.card.live;
    live.order_entry = Some(Ok(()));
    live.broker_name = "Coinbase".to_owned();
    live.bid = Some("74,380.32".to_owned());
    live.ask = Some("74,396.74".to_owned());
    harness.pointer = Some(harness.card.body_rect.center());
    settle(&mut harness);
    let row = group(&harness).center().y;
    // What a press does along the header's first row, from its left end.
    let mut found = Vec::new();
    for x in (4..516).step_by(4) {
        harness.asked = ChartCardAction::default();
        tap(&mut harness, Pos2::new(x as f32, row));
        let did = match harness.asked.live_trade {
            Some(Side::Sell) => "sell",
            Some(Side::Buy) => "buy",
            None if harness.asked.toggle_favorite => "star",
            None if harness.asked.remove_requested => "cross",
            None => continue,
        };
        if found.last() != Some(&did) {
            found.push(did);
        }
    }
    assert_eq!(found, ["sell", "buy", "star", "cross"]);
}

#[test]
fn the_group_stays_while_the_stars_menu_is_open() {
    let mut harness = card(vec2(640.0, 400.0));
    harness.pointer = Some(star(&harness));
    settle(&mut harness);
    harness.held_button = PointerButton::Secondary;
    harness.tap = true;
    harness.frame();
    harness.pointer = None;
    let [group, scale] = seen(&mut harness);
    assert!(egui::Popup::is_any_open(&harness.ctx), "the star's menu");
    assert!(group && !scale);
}

#[test]
fn nothing_the_header_writes_runs_under_the_group() {
    for width in (200..=900).step_by(20) {
        let mut harness = card(vec2(width as f32, 400.0));
        let group = group(&harness);
        let mut found = 0;
        for clipped in harness.frame().0 {
            let Shape::Text(text) = &clipped.shape else {
                continue;
            };
            let words = text.galley.text();
            // The name, the timeframe and the change, and not the price axis under the group.
            if matches!(words, "BTCUSDT" | "1h") || words.ends_with("%)") {
                let written = text.visual_bounding_rect();
                assert!(
                    !written.intersects(group),
                    "{words:?} at {written:?} is under {group:?} at {width}"
                );
                found += 1;
            }
        }
        assert!(found >= 2, "the name and the change at {width}");
    }
}
