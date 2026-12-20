//! A shape's label wraps at the ends of words. A shape is as wide as the chart's zoom makes it, and
//! a label wrapped to a narrow one stood upright, a letter a line. Painted through the real layer on
//! the plot of `line_tests` (100 px per bar).

use super::line_tests::{at, bars, projection, scale};
use super::*;
use eframe::egui::{self, Shape};

/// The lines `text` is painted in on a `tool` drawn through `anchors`.
fn painted_rows(tool: Tool, anchors: &[Anchor], text: &str) -> Vec<String> {
    let data = bars(&[100.0; 10]);
    let scale = scale(false);
    let proj = projection(&data, &scale);
    let ctx = egui::Context::default();
    crate::ui::theme::install_offscreen(&ctx);
    let mut drawing = Drawing::build(tool, 1, anchors, tool.default_style()).expect("built");
    drawing.set_text(text);
    let drawings = [drawing];
    let mut layer = DrawingLayer::default();
    let mut rows = Vec::new();
    // Fonts take effect when a pass begins, so the second frame is the one read.
    for _ in 0..2 {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let frame = DrawingFrame::new(&drawings, Tool::Cursor, None, 2);
            layer.paint(&ui.painter().clone(), &proj, &frame);
        });
        output.textures_delta.clear();
        rows = output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                Shape::Text(shape) if shape.galley.job.text == text => Some(
                    shape
                        .galley
                        .rows
                        .iter()
                        .map(|row| row.text().trim().to_owned())
                        .collect(),
                ),
                _ => None,
            })
            .expect("the label was painted");
    }
    rows
}

/// Each kind of shape that carries a label inside, `bars` bars wide.
fn shapes(bars: f64) -> [(Tool, [Anchor; 2]); 3] {
    let left = at(4, 110.0);
    let spanning = |span: f64, price: f64| Anchor {
        time_ms: left.time_ms + (span * 60_000.0) as i64,
        price,
    };
    let corners = [left, spanning(bars, 90.0)];
    [
        (Tool::Rectangle, corners),
        (Tool::Ellipse, corners),
        (Tool::Circle, [left, spanning(bars / 2.0, 110.0)]),
    ]
}

#[test]
fn a_label_in_a_shape_narrower_than_its_words_keeps_them_whole() {
    // 15 px across: less than any of the words.
    for (tool, anchors) in shapes(0.15) {
        assert_eq!(
            painted_rows(tool, &anchors, "Demand zone"),
            ["Demand", "zone"],
            "{tool:?}"
        );
    }
}

#[test]
fn a_label_in_a_wide_shape_still_wraps_to_it() {
    for (tool, anchors) in shapes(3.0) {
        assert_eq!(
            painted_rows(tool, &anchors, "Demand zone"),
            ["Demand zone"],
            "{tool:?}"
        );
        let long = "Weekly demand zone that held twice and was swept once before the rally";
        assert!(painted_rows(tool, &anchors, long).len() > 1, "{tool:?}");
    }
}

#[test]
fn writing_without_spaces_keeps_a_few_characters_a_line() {
    // Less than one character across, then about three.
    for bars in [0.15, 0.55] {
        let (tool, anchors) = shapes(bars)[0];
        assert_eq!(
            painted_rows(tool, &anchors, "需求区域需求区域需求区域"),
            ["需求区域", "需求区域", "需求区域"],
            "{bars} bars"
        );
    }
    let (tool, anchors) = shapes(0.15)[0];
    let rows = painted_rows(tool, &anchors, "需求区域，很强。");
    assert_eq!(rows.concat(), "需求区域，很强。");
    assert!(
        rows.iter()
            .all(|row| !row.starts_with(['，', '。']) && row.chars().count() > 1),
        "{rows:?}"
    );
}
