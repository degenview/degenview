//! A line is not stroked through the text set on it: painted through the real layer on the plot
//! of `line_tests` (100 px per bar, bar `i` centred on x = 50 + 100 i, prices 80 to 120 down a
//! 400 px plot), the text's box and the strokes that are left are compared, never the code that
//! cuts them.

use super::line_tests::{at, bars, projection, scale};
use super::*;
use crate::model::drawings::style::{HorizontalAlign, TextOrientation, VerticalAlign};
use crate::model::drawings::tool::{Caps, Placement, ToolGroup};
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
        gap >= size.x && gap <= size.x + 2.0 * (draw::CUT_MARGIN + 1.0),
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
        // No stray dot where the text starts a few pixels from the line's end.
        for stroke in &painted.strokes {
            let length: f32 = stroke.windows(2).map(|p| (p[1] - p[0]).length()).sum();
            assert!(length >= 3.0, "{align:?}: a piece {length} px long");
        }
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

// MARK: Every tool

/// A drawing of `tool` on the plot: as many of seven anchors as it takes, none on another's bar
/// or price.
fn built_for(tool: Tool, style: DrawingStyle) -> Drawing {
    let anchors = [
        at(1, 90.0),
        at(5, 110.0),
        at(3, 95.0),
        at(6, 105.0),
        at(2, 100.0),
        at(4, 92.0),
        at(7, 108.0),
    ];
    let count = match tool.spec().placement {
        Placement::Points(count) => usize::from(count),
        Placement::Single => 1,
        _ => 3,
    };
    Drawing::sample(tool, 1, &anchors[..count], style).expect("builds")
}

const ALIGNS: [HorizontalAlign; 3] = [
    HorizontalAlign::Left,
    HorizontalAlign::Center,
    HorizontalAlign::Right,
];
const VALIGNS: [VerticalAlign; 3] = [
    VerticalAlign::Top,
    VerticalAlign::Middle,
    VerticalAlign::Bottom,
];

#[test]
fn every_label_names_lines_the_shape_has_whatever_its_placement() {
    let data = bars(&[100.0; 10]);
    let scale = scale(false);
    let proj = projection(&data, &scale);
    for tool in Tool::GROUPED {
        let Some(fib) = FibStyle::for_tool(tool) else {
            continue;
        };
        for (horizontal, vertical) in ALIGNS
            .into_iter()
            .flat_map(|h| VALIGNS.into_iter().map(move |v| (h, v)))
        {
            let mut style = tool.default_style();
            style.fib = Some(FibStyle {
                label_h: horizontal,
                label_v: vertical,
                ..fib
            });
            let drawing = built_for(tool, style);
            let screen = shape::build(&drawing, &proj).expect("projected");
            for label in &screen.labels {
                assert!(
                    label.on_lines.start <= label.on_lines.end
                        && label.on_lines.end <= screen.styled.len(),
                    "{tool:?} {horizontal:?} {vertical:?}: {:?} of {} lines",
                    label.on_lines,
                    screen.styled.len()
                );
            }
            // And it paints, with its labels cut behind them, without a panic.
            paint_drawing(drawing, None);
        }
    }
}

#[test]
fn text_on_any_line_tool_clears_the_line_at_every_alignment() {
    for tool in Tool::GROUPED {
        // The trend angle draws its angle mark (a reference line and an arc) at the left end,
        // which is not the line and may cross text set there.
        let group = tool.spec().group;
        if !matches!(group, ToolGroup::TrendLines | ToolGroup::Channels)
            || !tool.caps().has(Caps::INLINE_TEXT)
            || tool == Tool::TrendAngle
        {
            continue;
        }
        for (horizontal, orientation) in ALIGNS.into_iter().flat_map(|h| {
            [
                TextOrientation::Along,
                TextOrientation::Horizontal,
                TextOrientation::Vertical,
            ]
            .into_iter()
            .map(move |o| (h, o))
        }) {
            let mut style = tool.default_style();
            style.text.align = horizontal;
            style.text.valign = VerticalAlign::Middle;
            style.text.orientation = orientation;
            let mut drawing = built_for(tool, style);
            drawing.set_text(WORDS);
            let painted = paint_drawing(drawing, None);
            // A vertical line reads up the line, not along a text place of its own.
            if painted.texts.iter().all(|(text, ..)| text != WORDS) {
                continue;
            }
            let struck = painted.struck(WORDS, 1.0);
            assert!(
                struck < 0.01,
                "{tool:?} {horizontal:?} {orientation:?}: {struck} px struck"
            );
        }
    }
}

#[test]
fn a_time_line_label_set_on_its_vertical_line_has_the_line_cut_behind_it() {
    // A time zone's labels sit on the line itself when centred, at the middle of the plot.
    let tool = Tool::FibTimeZone;
    let anchors = [at(1, 100.0), at(2, 100.0)];
    let painted = with_labels(
        tool,
        &anchors,
        HorizontalAlign::Center,
        VerticalAlign::Middle,
    );
    assert!(painted.texts.len() >= 4);
    for (text, center, ..) in &painted.texts {
        let struck = painted.struck(text, 1.0);
        assert!(struck < 0.01, "{text:?} at {center:?}: {struck} px struck");
    }
    // Beside the line (the default is right of it) leaves every line whole.
    let beside = with_labels(
        tool,
        &anchors,
        HorizontalAlign::Right,
        VerticalAlign::Middle,
    );
    for (text, ..) in &beside.texts {
        assert!(beside.struck(text, 1.0) < 0.01, "{text:?}");
    }
}

// MARK: Gallery

/// Writes `drawings` as `name`.png in the gallery folder (`DEGENVIEW_GALLERY_DIR`), painted by the
/// layer on a plot of 1000 x 400 at 2x with the app's own rasterizer, to look at the way a person
/// would. Writes nothing without the variable.
fn gallery(name: &str, drawings: &[Drawing], selected: Option<u64>) {
    use crate::ui::render_tests::{Screen, gallery_dir};
    if gallery_dir().is_none() {
        return;
    }
    let data = bars(&[100.0; 10]);
    let scale = scale(false);
    let proj = projection(&data, &scale);
    let mut screen = Screen::new(vec2(1000.0, 400.0));
    let mut layer = DrawingLayer::default();
    // Twice: the first frame only sends the fonts' textures.
    let mut output = None;
    for _ in 0..2 {
        output = Some(screen.run(Vec::new(), |ui| {
            let frame = DrawingFrame::new(drawings, Tool::Cursor, selected, 100);
            layer.paint(&ui.painter().clone(), &proj, &frame);
        }));
    }
    screen.save(name, output.expect("ran"));
}

fn worded(tool: Tool, id: u64, anchors: &[Anchor], look: impl Fn(&mut DrawingStyle)) -> Drawing {
    let mut style = tool.default_style();
    style.text.align = HorizontalAlign::Center;
    style.text.valign = VerticalAlign::Middle;
    look(&mut style);
    let mut drawing = Drawing::build(tool, id, anchors, style).expect("built");
    drawing.set_text(WORDS);
    drawing
}

/// The pictures of the line-around-text change: `DEGENVIEW_GALLERY_DIR=<folder> cargo test -p
/// degenview --lib text_gap_gallery -- --ignored`.
#[test]
#[ignore = "writes pictures to DEGENVIEW_GALLERY_DIR, to be looked at"]
fn text_gap_gallery() {
    let along = |_: &mut DrawingStyle| {};
    let lines = [
        worded(Tool::TrendLine, 1, &[at(0, 90.0), at(4, 90.0)], along),
        worded(Tool::TrendLine, 2, &[at(0, 94.0), at(4, 104.0)], along),
        worded(Tool::TrendLine, 3, &[at(5, 85.0), at(6, 115.0)], along),
        worded(Tool::TrendLine, 4, &[at(7, 85.0), at(9, 115.0)], |style| {
            style.text.orientation = TextOrientation::Horizontal;
        }),
        worded(Tool::HorizontalLine, 5, &[at(2, 110.0)], along),
        worded(Tool::VerticalLine, 6, &[at(8, 100.0)], along),
        worded(Tool::TrendLine, 7, &[at(0, 112.0), at(4, 112.0)], |style| {
            style.text.align = HorizontalAlign::Left;
            style.stroke.dash = crate::model::chart::kind::LineDash::Dashed;
        }),
    ];
    gallery("lines", &lines, None);
    gallery("lines-selected", &lines[..2], Some(2));
    let channel = worded(
        Tool::ParallelChannel,
        1,
        &[at(1, 90.0), at(7, 100.0), at(1, 106.0)],
        |_| {},
    );
    gallery("channel", &[channel], None);
    let fib = |tool: Tool, id: u64, anchors: &[Anchor], h: HorizontalAlign, v: VerticalAlign| {
        let mut style = tool.default_style();
        let mut fib = style
            .fib
            .unwrap_or_else(|| FibStyle::for_tool(tool).unwrap());
        fib.label_h = h;
        fib.label_v = v;
        style.fib = Some(fib);
        Drawing::build(tool, id, anchors, style).expect("built")
    };
    let wide = [at(1, 85.0), at(8, 115.0)];
    for (name, h) in [
        ("fib-left", HorizontalAlign::Left),
        ("fib-center", HorizontalAlign::Center),
        ("fib-right", HorizontalAlign::Right),
    ] {
        let drawing = fib(Tool::FibRetracement, 1, &wide, h, VerticalAlign::Middle);
        gallery(name, &[drawing], None);
    }
    let below = fib(
        Tool::FibRetracement,
        1,
        &wide,
        HorizontalAlign::Center,
        VerticalAlign::Bottom,
    );
    gallery("fib-below", &[below], None);
    let channel = Drawing::build(
        Tool::FibChannel,
        1,
        &[at(1, 100.0), at(8, 106.0), at(1, 116.0)],
        Tool::FibChannel.default_style(),
    )
    .expect("built");
    gallery("fib-channel", &[channel], None);
    let circles = Drawing::build(
        Tool::FibCircles,
        1,
        &[at(1, 82.0), at(7, 118.0)],
        Tool::FibCircles.default_style(),
    )
    .expect("built");
    gallery("fib-circles", &[circles], None);
    let zone = fib(
        Tool::FibTimeZone,
        1,
        &[at(0, 100.0), at(1, 100.0)],
        HorizontalAlign::Center,
        VerticalAlign::Middle,
    );
    gallery("fib-time-zone", &[zone], None);
}
