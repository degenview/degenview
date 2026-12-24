//! The order the price chart is painted in, as on TradingView: indicators behind the candles,
//! and whatever is hovered or selected over everything.

use super::canvas_tests::{Harness, wait_for_run};
use super::*;
use crate::model::chart::canvas::ChartCanvas;
use crate::model::{BuiltIn, IndicatorKey, Tool};
use crate::ui::chart::indicator_action::Action;
use crate::ui::theme;
use eframe::egui::epaint::ColorMode;
use eframe::egui::{Color32, Pos2};

const PLOT: Color32 = Color32::from_rgb(1, 2, 3);

/// Everything one frame put on screen, in painting order.
fn painted(harness: &mut Harness) -> Vec<Shape> {
    fn flatten(shape: Shape, into: &mut Vec<Shape>) {
        match shape {
            Shape::Vec(shapes) => shapes.into_iter().for_each(|shape| flatten(shape, into)),
            shape => into.push(shape),
        }
    }
    let mut shapes = Vec::new();
    harness
        .frame()
        .0
        .into_iter()
        .filter(|clipped| clipped.clip_rect.width() > 0.0 && clipped.clip_rect.height() > 0.0)
        .for_each(|clipped| flatten(clipped.shape, &mut shapes));
    shapes
}

fn is_plot(shape: &Shape) -> bool {
    matches!(shape, Shape::Path(path) if matches!(path.stroke.color, ColorMode::Solid(PLOT)))
}

/// The candle bodies, each with its place in the painting order.
fn bodies(harness: &Harness, shapes: &[Shape]) -> Vec<(usize, Rect)> {
    let appearance = &harness.card.appearance;
    let rgb = |[r, g, b]: [u8; 3]| Color32::from_rgb(r, g, b);
    let (up, down) = crate::ui::theme::candle_colors(appearance);
    let (up, down) = (rgb(up), rgb(down));
    // The last price's tag, on the axis, is the same colour.
    let plot = harness.card.probe.expect("a plot").plot;
    shapes
        .iter()
        .enumerate()
        .filter_map(|(index, shape)| match shape {
            Shape::Rect(rect)
                if (rect.fill == up || rect.fill == down) && rect.rect.right() <= plot.right() =>
            {
                Some((index, rect.rect))
            }
            _ => None,
        })
        .collect()
}

/// Whether the script's plot is painted over the candles.
fn plot_on_top(harness: &mut Harness) -> bool {
    let shapes = painted(harness);
    let plot = shapes.iter().rposition(is_plot).expect("the plot is drawn");
    let candle = bodies(harness, &shapes).last().expect("candles").0;
    plot > candle
}

/// A point of the plot's line three quarters across the chart, clear of the legend.
fn on_plot(harness: &mut Harness) -> Pos2 {
    let across = harness.size.x * 0.75;
    let shapes = painted(harness);
    let points = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Path(path) if is_plot(shape) => Some(path.points.clone()),
            _ => None,
        })
        .max_by_key(Vec::len)
        .expect("the plot is drawn");
    points
        .windows(2)
        .map(|pair| pair[0].lerp(pair[1], 0.5))
        .min_by(|a, b| (a.x - across).abs().total_cmp(&(b.x - across).abs()))
        .expect("a segment")
}

/// A chart with one overlay script that plots `value`.
fn scripted(declaration: &str, value: &str) -> (Harness, u64) {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.draw();
    let source = format!(
        "//@version=6\nindicator(\"Order\", overlay = true{declaration})\n\
         plot({value}, color = color.rgb(1, 2, 3), linewidth = 2)\n"
    );
    let id = harness.card.add_pine_instance(None, "Order", &source);
    wait_for_run(&mut harness, id);
    harness.draw();
    (harness, id)
}

fn hover(harness: &mut Harness, at: Pos2) {
    harness.pointer = Some(at);
    harness.frame();
    harness.frame();
}

#[test]
fn a_script_is_behind_the_candles_unless_it_says_otherwise() {
    for (declaration, on_top) in [
        ("", false),
        (", behind_chart = true", false),
        (", behind_chart = false", true),
    ] {
        let (mut harness, _) = scripted(declaration, "close");
        assert_eq!(plot_on_top(&mut harness), on_top, "{declaration}");
    }
}

#[test]
fn a_built_in_average_is_behind_the_candles() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.indicators.show_ema = true;
    harness.draw();
    let shapes = painted(&mut harness);
    let line = shapes
        .iter()
        .rposition(|shape| {
            matches!(shape, Shape::LineSegment { stroke, .. } if stroke.color == theme::EMA)
        })
        .expect("the average is drawn");
    let first = bodies(&harness, &shapes).first().expect("candles").0;
    assert!(line < first);
}

#[test]
fn the_script_under_the_pointer_comes_to_the_front() {
    // Well under every candle, so the pointer is on the line and nothing else.
    let (mut harness, _) = scripted("", "low - 15");
    let at = on_plot(&mut harness);
    assert!(!plot_on_top(&mut harness));
    hover(&mut harness, at);
    assert!(plot_on_top(&mut harness));
    hover(&mut harness, at - egui::vec2(0.0, 60.0));
    assert!(!plot_on_top(&mut harness));
}

#[test]
fn an_armed_tool_lifts_nothing() {
    let (mut harness, _) = scripted("", "low - 15");
    let at = on_plot(&mut harness);
    harness.tool = Tool::TrendLine;
    hover(&mut harness, at);
    assert!(!plot_on_top(&mut harness));
}

#[test]
fn the_candles_under_the_pointer_come_over_a_script_in_front() {
    let (mut harness, _) = scripted(", behind_chart = false", "close");
    assert!(plot_on_top(&mut harness));
    let shapes = painted(&mut harness);
    let across = harness.size.x * 0.75;
    // The foot of a body, away from the line along the closes.
    let body = bodies(&harness, &shapes)
        .into_iter()
        .map(|(_, rect)| rect)
        .filter(|rect| rect.height() > 3.0 && rect.center().x > across)
        .max_by(|a, b| a.height().total_cmp(&b.height()))
        .expect("a candle with a body");
    hover(
        &mut harness,
        Pos2::new(body.center().x, body.bottom() + 10.0),
    );
    assert!(
        plot_on_top(&mut harness),
        "beside the candle, nothing moves"
    );
    // Low in the body, where the line along the closes is not within reach.
    let (mut far, _) = scripted(", behind_chart = false", "low - 15");
    let shapes = painted(&mut far);
    let body = bodies(&far, &shapes)
        .into_iter()
        .map(|(_, rect)| rect)
        .find(|rect| rect.center().x > across)
        .expect("a candle");
    hover(&mut far, body.center());
    assert!(!plot_on_top(&mut far));
}

#[test]
fn a_click_on_a_line_selects_its_script_and_a_selected_one_stays_in_front() {
    let (mut harness, id) = scripted("", "low - 15");
    let at = on_plot(&mut harness);
    hover(&mut harness, at);
    harness.tap = true;
    assert_eq!(
        harness.frame().1.overlay_action,
        Some(Action::Select(IndicatorKey::Script(id)))
    );
    harness
        .card
        .set_selected_indicator(Some(IndicatorKey::Script(id)));
    hover(&mut harness, at - egui::vec2(0.0, 60.0));
    assert!(plot_on_top(&mut harness));
}

#[test]
fn a_click_on_an_average_selects_it() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.indicators.show_bollinger = true;
    harness.draw();
    let across = harness.size.x * 0.75;
    let plot = harness.card.probe.expect("a plot").plot;
    // The upper band runs above the candles for most of its length.
    let shapes = painted(&mut harness);
    let candidates: Vec<Pos2> = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::LineSegment { points, .. } => Some(points[0].lerp(points[1], 0.5)),
            _ => None,
        })
        .filter(|at| plot.contains(*at) && at.x > across)
        .collect();
    let selected = candidates.into_iter().any(|at| {
        hover(&mut harness, at);
        harness.tap = true;
        harness.frame().1.overlay_action
            == Some(Action::Select(IndicatorKey::BuiltIn(BuiltIn::Bollinger)))
    });
    assert!(selected);
}

#[test]
fn a_compared_market_under_the_pointer_comes_to_the_front() {
    use super::overlay_tests::{harness, market};
    // The first colour a compared market is given.
    let line = Color32::from_rgb(0x29, 0x62, 0xFF);
    let mut harness = harness(&[("ETHUSDT", market(300, |n| 4_000.0 + n as f64))]);
    harness.draw();
    let is_line = |shape: &Shape| matches!(shape, Shape::Path(path) if path.stroke.color == ColorMode::Solid(line));
    let on_top = |harness: &mut Harness| {
        let shapes = painted(harness);
        let drawn = shapes.iter().rposition(is_line).expect("the line is drawn");
        drawn > bodies(harness, &shapes).last().expect("candles").0
    };
    assert!(!on_top(&mut harness));
    let points: Vec<Pos2> = painted(&mut harness)
        .iter()
        .find_map(|shape| match shape {
            Shape::Path(path) if is_line(shape) => Some(path.points.clone()),
            _ => None,
        })
        .expect("the line is drawn");
    // Somewhere along it no candle is in the way.
    let lifted = points.iter().skip(points.len() / 2).any(|at| {
        hover(&mut harness, *at);
        on_top(&mut harness)
    });
    assert!(lifted);
}
