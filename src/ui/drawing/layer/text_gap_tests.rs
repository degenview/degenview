//! A line is not stroked through the text set on it: painted through the real layer on the plot
//! of `line_tests` (100 px per bar, bar `i` centred on x = 50 + 100 i, prices 80 to 120 down a
//! 400 px plot), the text's box and the strokes that are left are compared, never the code that
//! cuts them.

use super::line_tests::{at, bars, projection, scale};
use super::*;
use crate::model::drawings::style::{HorizontalAlign, TextOrientation, VerticalAlign};
use crate::model::fib::style::FibStyle;
use eframe::egui::{self, Shape, Vec2, vec2};

/// What one frame painted: the text boxes (centre, size, turn) by their text, and every stroke.
struct Painted {
    texts: Vec<(String, Pos2, Vec2, f32)>,
    strokes: Vec<Vec<Pos2>>,
}

fn paint_drawing(drawing: Drawing, selected: Option<u64>) -> Painted {
    let data = bars(&[100.0; 10]);
    let scale = scale(false);
    let proj = projection(&data, &scale);
    let ctx = egui::Context::default();
    let drawings = [drawing];
    let mut layer = DrawingLayer::default();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        let frame = DrawingFrame::new(&drawings, Tool::Cursor, selected, 2);
        layer.paint(&ui.painter().clone(), &proj, &frame);
    });
    output.textures_delta.clear();
    let mut painted = Painted {
        texts: Vec::new(),
        strokes: Vec::new(),
    };
    for clipped in &output.shapes {
        match &clipped.shape {
            Shape::Text(text) => {
                // A label is painted five times (a halo, then the text): the last is the text.
                let (sin, cos) = text.angle.sin_cos();
                let middle = text.galley.rect.center().to_vec2();
                let turned = vec2(
                    middle.x * cos - middle.y * sin,
                    middle.x * sin + middle.y * cos,
                );
                let string = text.galley.job.text.clone();
                painted.texts.retain(|(other, ..)| *other != string);
                painted
                    .texts
                    .push((string, text.pos + turned, text.galley.size(), text.angle));
            }
            Shape::Path(path) => painted.strokes.push(path.points.clone()),
            Shape::LineSegment { points, .. } => painted.strokes.push(points.to_vec()),
            _ => {}
        }
    }
    painted
}

impl Painted {
    /// The length (px) of stroke inside the box of `text`, shrunk by `inset` on every side.
    fn struck(&self, text: &str, inset: f32) -> f32 {
        let (_, center, size, angle) = self
            .texts
            .iter()
            .find(|(string, ..)| string == text)
            .unwrap_or_else(|| panic!("{text:?} was painted"));
        let (sin, cos) = angle.sin_cos();
        let mut inside = 0.0;
        for stroke in &self.strokes {
            for pair in stroke.windows(2) {
                let steps = ((pair[1] - pair[0]).length() * 2.0).ceil().max(1.0) as usize;
                for step in 0..steps {
                    let point = pair[0].lerp(pair[1], (step as f32 + 0.5) / steps as f32);
                    let d = point - *center;
                    let local = vec2(d.x * cos + d.y * sin, -d.x * sin + d.y * cos);
                    if local.x.abs() < size.x / 2.0 - inset && local.y.abs() < size.y / 2.0 - inset
                    {
                        inside += (pair[1] - pair[0]).length() / steps as f32;
                    }
                }
            }
        }
        inside
    }

    /// The strokes of two points that lie on the horizontal at `y`, left to right.
    fn on_row(&self, y: f32) -> Vec<(f32, f32)> {
        let mut row: Vec<(f32, f32)> = self
            .strokes
            .iter()
            .filter(|stroke| stroke.len() == 2 && stroke.iter().all(|p| (p.y - y).abs() < 0.01))
            .map(|stroke| (stroke[0].x.min(stroke[1].x), stroke[0].x.max(stroke[1].x)))
            .collect();
        row.sort_by(|a, b| a.0.total_cmp(&b.0));
        row
    }
}

const WORDS: &str = "Hello world";

fn with_text(tool: Tool, anchors: &[Anchor], look: impl Fn(&mut DrawingStyle)) -> Drawing {
    let mut style = tool.default_style();
    style.text.align = HorizontalAlign::Center;
    style.text.valign = VerticalAlign::Middle;
    look(&mut style);
    let mut drawing = Drawing::build(tool, 1, anchors, style).expect("built");
    drawing.set_text(WORDS);
    drawing
}

#[test]
fn text_on_a_line_clears_it_at_every_slope_and_turn() {
    // Flat, then 30, 45 and 72 degrees: the text turns with the line (or stays level, or reads
    // across it) and the line stops short of the box on both sides, not just on the flat ones.
    let lines = [
        [at(1, 100.0), at(6, 100.0)],
        [at(1, 100.0), at(6, 128.8)],
        [at(1, 100.0), at(6, 150.0)],
        [at(2, 85.0), at(3, 115.0)],
    ];
    for anchors in lines {
        for orientation in [
            TextOrientation::Along,
            TextOrientation::Horizontal,
            TextOrientation::Vertical,
        ] {
            let drawing = with_text(Tool::TrendLine, &anchors, |style| {
                style.text.orientation = orientation;
            });
            let painted = paint_drawing(drawing, None);
            let struck = painted.struck(WORDS, 1.0);
            assert!(
                struck < 0.01,
                "{anchors:?} {orientation:?}: {struck} px struck"
            );
            // Cut in two, each side still reaching its end of the line.
            assert_eq!(painted.strokes.len(), 2, "{anchors:?} {orientation:?}");
        }
    }
}

#[test]
fn the_gap_is_the_text_and_a_little_room_not_more() {
    let drawing = with_text(Tool::TrendLine, &[at(1, 100.0), at(6, 100.0)], |_| {});
    let painted = paint_drawing(drawing, None);
    let (_, _, size, _) = painted.texts[0];
    let row = painted.on_row(200.0);
    assert_eq!(row.len(), 2, "{row:?}");
    let gap = row[1].0 - row[0].1;
    assert!(
        gap >= size.x && gap <= size.x + 2.0 * (draw::TEXT_GAP + 1.0),
        "gap {gap} for text {}",
        size.x
    );
}

#[test]
fn text_left_or_right_on_the_line_clears_it_too() {
    for align in [HorizontalAlign::Left, HorizontalAlign::Right] {
        let drawing = with_text(Tool::TrendLine, &[at(1, 100.0), at(6, 100.0)], |style| {
            style.text.align = align;
        });
        let painted = paint_drawing(drawing, None);
        assert!(painted.struck(WORDS, 1.0) < 0.01, "{align:?}");
    }
}

#[test]
fn text_above_or_below_the_line_leaves_it_whole() {
    for valign in [VerticalAlign::Top, VerticalAlign::Bottom] {
        let drawing = with_text(Tool::TrendLine, &[at(1, 100.0), at(6, 100.0)], |style| {
            style.text.valign = valign;
        });
        let painted = paint_drawing(drawing, None);
        assert_eq!(painted.on_row(200.0), [(150.0, 650.0)], "{valign:?}");
    }
}

#[test]
fn a_line_with_hidden_or_no_text_is_not_cut() {
    let hidden = with_text(Tool::TrendLine, &[at(1, 100.0), at(6, 100.0)], |style| {
        style.hide_text = true;
    });
    assert_eq!(paint_drawing(hidden, None).on_row(200.0), [(150.0, 650.0)]);
    let mut empty = with_text(Tool::TrendLine, &[at(1, 100.0), at(6, 100.0)], |_| {});
    empty.set_text("");
    assert_eq!(paint_drawing(empty, None).on_row(200.0), [(150.0, 650.0)]);
}

#[test]
fn a_channel_is_cut_on_the_edge_that_has_the_text_only() {
    // The text is on the first edge (y = 200); the other (y = 120) has none.
    for tool in [
        Tool::ParallelChannel,
        Tool::FlatChannel,
        Tool::DisjointChannel,
    ] {
        let anchors = [at(1, 100.0), at(6, 100.0), at(1, 108.0)];
        let painted = paint_drawing(with_text(tool, &anchors, |_| {}), None);
        assert_eq!(painted.on_row(120.0).len(), 1, "{tool:?} other edge");
        assert_eq!(painted.on_row(200.0).len(), 2, "{tool:?} text edge");
        assert!(painted.struck(WORDS, 1.0) < 0.01, "{tool:?}");
    }
}

fn with_labels(
    tool: Tool,
    anchors: &[Anchor],
    horizontal: HorizontalAlign,
    vertical: VerticalAlign,
) -> Painted {
    let mut style = tool.default_style();
    let mut fib = style
        .fib
        .unwrap_or_else(|| FibStyle::for_tool(tool).unwrap());
    fib.label_h = horizontal;
    fib.label_v = vertical;
    // The trend line between the anchors is another line, which may cross a label at their end.
    fib.trend_line = false;
    style.fib = Some(fib);
    let drawing = Drawing::build(tool, 1, anchors, style).expect("built");
    paint_drawing(drawing, None)
}

#[test]
fn a_level_label_set_on_its_line_has_the_line_cut_behind_it_wherever_it_hangs() {
    // 300 px of price: the levels are at least 35 px apart, so no label is moved off its line.
    let anchors = [at(1, 85.0), at(5, 115.0)];
    for horizontal in [
        HorizontalAlign::Left,
        HorizontalAlign::Center,
        HorizontalAlign::Right,
    ] {
        let painted = with_labels(
            Tool::FibRetracement,
            &anchors,
            horizontal,
            VerticalAlign::Middle,
        );
        assert!(painted.texts.len() >= 5, "{horizontal:?}");
        for (text, ..) in &painted.texts {
            assert!(
                painted.struck(text, 1.0) < 0.01,
                "{horizontal:?} {text:?}: {} px struck",
                painted.struck(text, 1.0)
            );
        }
    }
}

#[test]
fn a_level_label_above_or_below_its_line_leaves_the_line_whole() {
    let anchors = [at(1, 85.0), at(5, 115.0)];
    for vertical in [VerticalAlign::Top, VerticalAlign::Bottom] {
        let painted = with_labels(
            Tool::FibRetracement,
            &anchors,
            HorizontalAlign::Center,
            vertical,
        );
        let levels = painted.texts.len();
        let whole = painted
            .strokes
            .iter()
            .filter(|stroke| {
                stroke.len() == 2
                    && stroke[0].y == stroke[1].y
                    && (stroke[0].x - 150.0).abs() < 0.01
            })
            .count();
        assert_eq!(whole, levels, "{vertical:?}");
    }
}

#[test]
fn the_fib_channel_made_with_a_label_on_the_line_is_cut_behind_it() {
    // The channel's own default: labels on the line, hanging off its left end.
    let tool = Tool::FibChannel;
    let anchors = [at(1, 100.0), at(6, 104.0), at(1, 116.0)];
    let drawing = Drawing::build(tool, 1, &anchors, tool.default_style()).expect("built");
    let painted = paint_drawing(drawing, None);
    assert!(!painted.texts.is_empty());
    let struck: f32 = painted
        .texts
        .iter()
        .map(|(text, ..)| painted.struck(text, 1.0))
        .sum();
    // The levels are 19 px apart or more and nearly level, so no other line meets a label.
    assert!(struck < 0.01, "{struck} px struck");
}

#[test]
fn a_ring_label_set_on_its_curve_has_the_curve_cut_behind_it() {
    // The circles, speed arcs and wedge print a ratio on their curve. Big rings, so the labels
    // are never moved aside and no other ring comes near one.
    for tool in [Tool::FibCircles, Tool::FibSpeedArcs, Tool::FibWedge] {
        let anchors = [at(1, 82.0), at(7, 118.0), at(4, 115.0)];
        let count = if tool == Tool::FibWedge { 3 } else { 2 };
        let mut style = tool.default_style();
        // The line between the anchors is another line, which may cross a label.
        style.fib = style.fib.map(|fib| FibStyle {
            trend_line: false,
            ..fib
        });
        let drawing = Drawing::build(tool, 1, &anchors[..count], style).expect("built");
        let painted = paint_drawing(drawing, None);
        assert!(!painted.texts.is_empty(), "{tool:?}");
        for (text, center, ..) in &painted.texts {
            let struck = painted.struck(text, 1.0);
            assert!(
                struck < 0.01,
                "{tool:?} {text:?} at {center:?}: {struck} px struck"
            );
        }
    }
}
