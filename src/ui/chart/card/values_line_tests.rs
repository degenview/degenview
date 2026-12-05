//! The chart values line through the card's own draw: which bar it names, what it drops when the
//! plot narrows, and that it never reaches past the plot.

use super::canvas_tests::{Harness, series};
use super::values_line::LINE_HEIGHT;
use super::*;
use crate::model::chart::canvas::ChartCanvas;
use eframe::egui::{Rect, Shape, Vec2};

/// The line's items as written, left to right, and the plot they were written in.
fn line(harness: &mut Harness) -> (Vec<(String, Rect)>, Rect) {
    harness.draw();
    let (shapes, _) = harness.frame();
    let probe = harness.card.probe.expect("the chart was drawn");
    // The harness paints no header, so the line starts at the plot's top.
    let top = probe.plot.top();
    let mut items: Vec<(String, Rect)> = shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            Shape::Text(text) => {
                let rect = Rect::from_min_size(text.pos, text.galley.size());
                let centre = rect.center();
                (centre.y > top && centre.y < top + LINE_HEIGHT && centre.x < probe.plot.right())
                    .then(|| (text.galley.job.text.clone(), rect))
            }
            _ => None,
        })
        .collect();
    items.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
    (items, probe.plot)
}

fn words(items: &[(String, Rect)]) -> Vec<String> {
    items.iter().map(|(text, _)| text.clone()).collect()
}

fn names(items: &[(String, Rect)]) -> Vec<String> {
    items
        .iter()
        .map(|(text, _)| text.split(' ').next().unwrap_or_default().to_owned())
        .collect()
}

fn hover(harness: &mut Harness, x_fraction: f64) {
    harness.crosshair = Some(CrosshairInfo {
        frozen: false,
        owner_id: 1,
        x_fraction: x_fraction as _,
        time: None,
        level: None,
    });
}

#[test]
fn every_chart_type_keeps_the_leading_items_inside_the_plot_at_every_width() {
    for chart_type in ChartType::ALL {
        let mut wide = Harness::new(ChartCanvas::default());
        wide.card.set_chart_type(chart_type);
        wide.size = Vec2::new(2000.0, 400.0);
        let (all, _) = line(&mut wide);
        let all = names(&all);

        let mut counts = Vec::new();
        for width in (60..=900).step_by(10) {
            let mut harness = Harness::new(ChartCanvas::default());
            harness.card.set_chart_type(chart_type);
            harness.size = Vec2::new(width as f32, 400.0);
            let (items, plot) = line(&mut harness);
            for (text, rect) in &items {
                assert!(
                    rect.left() >= plot.left() && rect.right() <= plot.right() + 0.5,
                    "{chart_type:?} {width}: {text:?} {rect:?} leaves {plot:?}"
                );
            }
            for pair in items.windows(2) {
                assert!(
                    pair[0].1.right() <= pair[1].1.left() + 0.5,
                    "{chart_type:?} {width}: {pair:?} overlap"
                );
                assert!(
                    (pair[0].1.top() - pair[1].1.top()).abs() < 1.0,
                    "{chart_type:?} {width}: the line wrapped"
                );
            }
            let kept = names(&items);
            assert!(
                all.starts_with(&kept),
                "{chart_type:?} {width}: {kept:?} is not the start of {all:?}"
            );
            counts.push(kept.len());
        }
        assert_eq!(
            counts.iter().max(),
            Some(&all.len()),
            "{chart_type:?}: a wide plot keeps every item"
        );
    }
}

#[test]
fn it_names_the_hovered_bar_and_else_the_last_one() {
    let mut harness = Harness::new(ChartCanvas::default());
    let candles = series(300);
    let format = |harness: &Harness, value| harness.card.price_format().format(value);
    let reads = |harness: &mut Harness, candle: &Kline| {
        let (items, _) = line(harness);
        let wanted = [
            format!("O {}", format(harness, candle.open)),
            format!("H {}", format(harness, candle.high)),
            format!("L {}", format(harness, candle.low)),
            format!("C {}", format(harness, candle.close)),
        ];
        let written = words(&items);
        assert_eq!(&written[..4], &wanted[..], "{written:?}");
    };
    reads(&mut harness, candles.last().expect("candles"));

    // Inside a slot: on an edge the neighbouring bars are both under the pointer.
    let at = 0.503;
    hover(&mut harness, f64::from(at));
    let (items, plot) = line(&mut harness);
    let probe = harness.card.probe.expect("drawn");
    let slot = ((plot.width() * at) / probe.slot_width - probe.lead).floor() as usize;
    let under = &candles[probe.start + slot];
    assert!(
        words(&items).contains(&format!("C {}", format(&harness, under.close))),
        "{items:?} for bar {}",
        probe.start + slot
    );

    harness.crosshair = None;
    reads(&mut harness, candles.last().expect("candles"));
}

#[test]
fn the_last_bar_is_named_while_it_is_panned_out_of_view() {
    let mut harness = Harness::new(ChartCanvas::default());
    let (before, _) = line(&mut harness);
    for offset in [150.0, -150.0] {
        harness.card.viewport.horizontal = crate::model::chart::viewport::HorizontalViewport {
            visible: 60,
            right_offset: offset,
        };
        let (after, _) = line(&mut harness);
        assert_eq!(words(&after), words(&before), "offset {offset}");
    }
}

#[test]
fn a_cursor_without_a_readout_leaves_it_on_the_last_bar() {
    use crate::model::CursorMode;
    for mode in [CursorMode::Demonstration, CursorMode::Eraser] {
        let mut harness = Harness::new(ChartCanvas::default());
        let (last, _) = line(&mut harness);
        harness.card.set_cursor_mode(mode);
        hover(&mut harness, 0.3);
        let (items, _) = line(&mut harness);
        assert_eq!(words(&items), words(&last), "{mode:?}");
    }
}

#[test]
fn a_flat_card_and_a_switched_off_line_draw_nothing_and_do_not_panic() {
    for height in [10.0, 30.0, 45.0, 60.0] {
        let mut harness = Harness::new(ChartCanvas::default());
        harness.size = Vec2::new(600.0, height);
        harness.draw();
    }
    let mut harness = Harness::new(ChartCanvas::default());
    harness.card.appearance_mut().canvas.ohlc_readout = false;
    let (items, _) = line(&mut harness);
    assert!(
        !words(&items).iter().any(|word| word.starts_with("C ")),
        "{items:?}"
    );
}

#[test]
fn no_candles_name_nothing() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.candles = Vec::new();
    harness.draw();
}
