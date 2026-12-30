//! A shape's label wraps at the ends of words. A shape is as wide as the chart's zoom makes it, and
//! a label wrapped to a narrow one stood upright, a letter a line. Painted through the real layer on
//! the plot of `line_tests`.

use super::line_tests::{at, bars, projection, scale};
use super::*;
use eframe::egui::{self, Shape};

/// The lines `text` is painted in on a `tool` drawn through `anchors` ([`shapes`]),
/// `width` px across.
fn painted_rows(tool: Tool, anchors: &[Anchor], width: f32, text: &str) -> Vec<String> {
    let data = bars(&[100.0; 10]);
    let scale = scale(false);
    let proj = Projection {
        slot_width: width / 2.0,
        ..projection(&data, &scale)
    };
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

/// Each kind of shape that carries a label inside, two bars wide.
fn shapes() -> [(Tool, [Anchor; 2]); 3] {
    let left = at(4, 110.0);
    let corners = [left, at(6, 90.0)];
    [
        (Tool::Rectangle, corners),
        (Tool::Ellipse, corners),
        (Tool::Circle, [left, at(5, 110.0)]),
    ]
}

#[test]
fn a_label_in_a_shape_narrower_than_its_words_keeps_them_whole() {
    // 15 px across: less than any of the words.
    for (tool, anchors) in shapes() {
        assert_eq!(
            painted_rows(tool, &anchors, 15.0, "Demand zone"),
            ["Demand", "zone"],
            "{tool:?}"
        );
    }
}

#[test]
fn a_label_in_a_wide_shape_still_wraps_to_it() {
    for (tool, anchors) in shapes() {
        assert_eq!(
            painted_rows(tool, &anchors, 300.0, "Demand zone"),
            ["Demand zone"],
            "{tool:?}"
        );
        let long = "Weekly demand zone that held twice and was swept once before the rally";
        assert!(
            painted_rows(tool, &anchors, 300.0, long).len() > 1,
            "{tool:?}"
        );
    }
}

#[test]
fn writing_without_spaces_keeps_a_few_characters_a_line() {
    // Less than one character across, then about three.
    let (tool, anchors) = shapes()[0];
    for width in [15.0, 55.0] {
        assert_eq!(
            painted_rows(tool, &anchors, width, "需求区域需求区域需求区域"),
            ["需求区域", "需求区域", "需求区域"],
            "{width} px"
        );
    }
    let rows = painted_rows(tool, &anchors, 15.0, "需求区域，很强。");
    assert_eq!(rows.concat(), "需求区域，很强。");
    assert!(
        rows.iter()
            .all(|row| !row.starts_with(['，', '。']) && row.chars().count() > 1),
        "{rows:?}"
    );
}
