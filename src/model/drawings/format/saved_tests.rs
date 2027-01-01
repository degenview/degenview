//! The text every drawing is saved as, pinned in `testdata/saved_drawings.txt`.
//!
//! Layouts, templates, undo, iCloud and MCP clients all hold this text, and another computer may
//! run an older build. So an existing line never changes: a new tool adds its own, and a new field
//! is left out of a drawing that does not use it (see [`DRAWING_FORMAT`]).

use super::*;
use crate::model::drawings::filing;
use crate::model::drawings::style::{DrawingStyle, Visibility};
use crate::model::drawings::tool::{Placement, Tool};
use crate::model::fib::style::FibStyle;
use serde::{Deserialize, Serialize};

const PINNED: &str = include_str!("testdata/saved_drawings.txt");

#[derive(Deserialize, Serialize)]
struct Holder {
    #[serde(with = "lenient")]
    drawings: Vec<Drawing>,
}

/// As a chart saves it, and back.
fn saved(drawing: &Drawing) -> String {
    let holder = Holder {
        drawings: vec![drawing.clone()],
    };
    serde_json::to_string(&holder).unwrap()
}

fn loaded(text: &str) -> Drawing {
    let holder: Holder = serde_json::from_str(text).unwrap();
    holder.drawings.into_iter().next().unwrap()
}

/// Anchors no two of which share a time or a price, with prices that need every digit.
fn anchors(tool: Tool) -> Vec<Anchor> {
    let count = match tool.spec().placement {
        Placement::Points(count) => usize::from(count),
        Placement::Single => 1,
        Placement::Freehand | Placement::Open { .. } => 3,
    };
    (0..count as i64)
        .map(|index| Anchor {
            time_ms: 1_700_000_000_123 + index * 3_600_001,
            price: 0.1 + 0.2 + index as f64 * (1.0 - 0.37 * index as f64),
        })
        .collect()
}

/// Every option away from its default.
fn unusual_style() -> DrawingStyle {
    use crate::model::chart::kind::{LineDash, PriceSource};
    use crate::model::drawings::style::{Emoji, LineEnd, TextOrientation};
    let mut style = DrawingStyle::colored([1, 2, 3, 4], 5, true);
    style.stroke.width = 3.25;
    style.stroke.dash = LineDash::Dotted;
    style.text.size = 21.5;
    style.text.italic = true;
    style.text.orientation = TextOrientation::Vertical;
    style.extend_left = true;
    style.head_start = LineEnd::Arrow;
    style.middle_point = true;
    style.stats.angle = true;
    style.pitchfork_levels[3].ratio = 0.7;
    style.channel_levels[1].line.enabled = true;
    style.regression.source = PriceSource::Hl2;
    style.pattern.precision = 5;
    style.position.account = 25_000.0;
    style.ghost.average = 1.25;
    style.vwap.bands[2].enabled = true;
    style.profile.rows = 48;
    style.measure.volume = false;
    style.fib = FibStyle::for_tool(Tool::GannSquare);
    style.use_one_color = true;
    style.time_label = true;
    style.hide_text = true;
    style.border.enabled = true;
    style.emoji = Emoji::ALL[7];
    style.emoji_shown = true;
    style.emoji_fill = [9, 8, 7, 6];
    style.wrap = true;
    style.box_width = 180.0;
    style
}

/// A drawing with everything beside its geometry set too.
fn unusual(tool: Tool) -> Drawing {
    let mut drawing = Drawing::sample(tool, 1 << 40, &anchors(tool), unusual_style()).unwrap();
    drawing.set_text("two\nlines \"quoted\" é");
    drawing.set_locked(true);
    drawing.set_hidden(true);
    drawing.set_visibility(
        Visibility::ALL.with_row(crate::model::drawings::style::VisibilityRow::Hours, false),
    );
    drawing.set_pane(Some(12));
    let filing = drawing.filing_mut().unwrap();
    filing.name = "Mine".into();
    filing.z = Some(-3);
    filing.groups = vec![filing::GroupTag {
        id: 77,
        name: "Levels".into(),
        rev: 2,
    }];
    drawing
}

/// Rows older builds wrote, rows a newer one will and damaged ones.
const OTHERS: [(&str, &str); 12] = [
    (
        "brush before styles",
        r#"{"Brush":{"id":3,"points":[{"time_ms":1,"price":1.0}],"width":2.0,"locked":false}}"#,
    ),
    (
        "shape before text",
        r#"{"Shape":{"id":4,"geometry":{"rectangle":{"a":{"time_ms":1,"price":1.0},"b":{"time_ms":2,"price":3}}}}}"#,
    ),
    (
        "style before levels",
        r#"{"Shape":{"id":5,"style":{"stroke":{"width":3.0}},"geometry":{"trend_line":{"a":{"time_ms":1,"price":1.0},"b":{"time_ms":2,"price":3}}}}}"#,
    ),
    (
        "flat channel left behind",
        r#"{"Shape":{"id":6,"geometry":{"flat_channel":{"a":{"time_ms":5,"price":1.0},"b":{"time_ms":2,"price":3},"c":{"time_ms":90,"price":4}}}}}"#,
    ),
    (
        "signpost left behind",
        r#"{"Shape":{"id":7,"geometry":{"signpost":{"anchor":{"time_ms":5,"price":1.0},"label":{"time_ms":2,"price":3}}}}}"#,
    ),
    (
        "known format",
        r#"{"Shape":{"id":8,"since":4,"market":"x","geometry":{"vwap":{"at":{"time_ms":5,"price":1.0}}}}}"#,
    ),
    (
        "newer format",
        r#"{"Shape":{"id":9,"since":5,"extra":[1],"geometry":{"vwap":{"at":{"time_ms":5,"price":1.0}}}}}"#,
    ),
    (
        "newer tool",
        r#"{"Shape":{"id":10,"geometry":{"hologram":{"z":1}}}}"#,
    ),
    ("newer kind of drawing", r#"{"Cloud":{"id":11}}"#),
    (
        "wrong pivots",
        r#"{"Shape":{"id":12,"geometry":{"fib":{"kind":"retracement","points":[{"time_ms":5,"price":1.0}]}}}}"#,
    ),
    (
        "open triangle",
        r#"{"Shape":{"id":13,"geometry":{"polyline":{"closed":true,"points":[{"time_ms":5,"price":1.0},{"time_ms":6,"price":1.0}]}}}}"#,
    ),
    ("damage", r#"[1,"two",null]"#),
];

/// Every line of the pinned file, as this build writes it.
fn lines() -> Vec<String> {
    let plain = [Tool::Brush, Tool::Ruler]
        .into_iter()
        .chain(
            Tool::GROUPED
                .into_iter()
                .filter(|tool| *tool != Tool::Brush),
        )
        .map(|tool| {
            let drawing = Drawing::sample(tool, 7, &anchors(tool), tool.default_style())
                .unwrap_or_else(|| panic!("{tool:?}"));
            // In the order the fields are declared, which is how one drawing alone is written.
            format!("{tool:?}: {}", serde_json::to_string(&drawing).unwrap())
        });
    let unusual = [Tool::Brush, Tool::Rectangle]
        .map(|tool| format!("unusual {tool:?}: {}", saved(&unusual(tool))));
    let others = OTHERS.map(|(name, row)| {
        let read = loaded(&format!(r#"{{"drawings":[{row}]}}"#));
        format!("{name}: {}", saved(&read))
    });
    plain.chain(unusual).chain(others).collect()
}

#[test]
fn every_drawing_is_saved_as_it_always_was() {
    let pinned: Vec<&str> = PINNED.lines().collect();
    let lines = lines();
    for (now, was) in lines.iter().zip(&pinned) {
        assert_eq!(now, was);
    }
    assert_eq!(
        lines.len(),
        pinned.len(),
        "a new tool adds its line to testdata/saved_drawings.txt: {:?}",
        lines.last()
    );
}

#[test]
fn what_was_saved_loads_and_is_saved_again_the_same() {
    for line in PINNED.lines() {
        let (name, text) = line.split_once(": ").unwrap();
        // Written by a chart, or one drawing alone: a chart widens every `f32` to an `f64`.
        let (drawing, again) = if text.starts_with(r#"{"drawings""#) {
            let drawing = loaded(text);
            let again = saved(&drawing);
            (drawing, again)
        } else {
            let drawing = loaded(&format!(r#"{{"drawings":[{text}]}}"#));
            let again = serde_json::to_string(&drawing).unwrap();
            (drawing, again)
        };
        assert_eq!(again, text, "{name}");
        assert_eq!(loaded(&saved(&drawing)), drawing, "{name}");
    }
}

#[test]
fn a_tools_geometry_is_saved_the_same_whatever_else_the_drawing_carries() {
    let json = |drawing: &Drawing| serde_json::to_value(drawing).unwrap();
    let mut rest = json(&unusual(Tool::Rectangle));
    for tool in Tool::GROUPED
        .into_iter()
        .filter(|tool| *tool != Tool::Brush)
    {
        let plain = Drawing::sample(tool, 7, &anchors(tool), tool.default_style()).unwrap();
        rest["Shape"]["geometry"] = json(&plain)["Shape"]["geometry"].take();
        let drawing = unusual(tool);
        assert_eq!(json(&drawing), rest, "{tool:?}");
        assert_eq!(loaded(&saved(&drawing)), drawing, "{tool:?}");
    }
}
