use super::*;
use crate::model::drawings::Geometry;
use crate::model::drawings::style::DrawingStyle;
use crate::model::drawings::tool::Tool;
use serde::{Deserialize, Serialize};

fn anchor(time_ms: i64, price: f64) -> Anchor {
    Anchor { time_ms, price }
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
struct Holder {
    #[serde(default, with = "lenient")]
    drawings: Vec<Drawing>,
}

#[test]
fn rows_written_before_styles_existed_decode_unchanged() {
    // The exact JSON the previous version wrote for each original drawing.
    let old = r#"[
        {"Brush":{"id":3,"points":[{"time_ms":1,"price":1.0}],"width":2.0,"locked":false}}
    ]"#;
    let drawings: Vec<Drawing> = serde_json::from_str(old).unwrap();
    assert_eq!(drawings.len(), 1);
    assert!(drawings[0].visibility().is_all());
    assert!(!drawings[0].locked());
    let Drawing::Brush { style, width, .. } = &drawings[0] else {
        panic!("brush");
    };
    assert_eq!(*width, 2.0);
    assert_eq!(
        *style,
        Tool::Brush.default_style(),
        "the old orange survives"
    );
}

#[test]
fn only_a_stroke_taken_on_bars_is_stored_as_smooth() {
    for tool in [Tool::Brush, Tool::Highlighter] {
        let style = tool.default_style();
        let mut drawing = Drawing::build(tool, 1, &[anchor(0, 1.0)], style).unwrap();
        // A stroke saved before reads and writes as it was, without the word.
        let old = serde_json::to_string(&drawing).unwrap();
        assert!(!old.contains("smooth"), "{old}");
        drawing.smooth_stroke();
        let new = serde_json::to_string(&drawing).unwrap();
        assert!(new.contains("\"smooth\":true"), "{new}");
        assert_eq!(serde_json::from_str::<Drawing>(&new).unwrap(), drawing);
    }
}

#[test]
fn a_shape_round_trips_through_json() {
    let drawing = Drawing::build(
        Tool::Curve,
        9,
        &[anchor(0, 1.0), anchor(100, 2.0), anchor(50, 3.0)],
        Tool::Curve.default_style(),
    )
    .unwrap();
    let json = serde_json::to_string(&drawing).unwrap();
    let back: Drawing = serde_json::from_str(&json).unwrap();
    assert_eq!(back, drawing);
    assert_eq!(back.tool(), Some(Tool::Curve));
}

#[test]
fn a_shape_row_missing_its_optional_fields_still_decodes() {
    let json = r#"{"Shape":{"id":4,"geometry":{"rectangle":{"a":{"time_ms":0,"price":1.0},"b":{"time_ms":5,"price":2.0}}}}}"#;
    let drawing: Drawing = serde_json::from_str(json).unwrap();
    assert_eq!(drawing.tool(), Some(Tool::Rectangle));
    assert!(!drawing.locked() && !drawing.hidden());
    assert_eq!(drawing.text(), "");
}

/// The JSON of a real trend line this build wrote, with `extra` added to its body.
fn stored_trend_line(id: u64, extra: serde_json::Value) -> serde_json::Value {
    let drawing = Drawing::build(
        Tool::TrendLine,
        id,
        &[anchor(0, 1.0), anchor(60_000, 2.0)],
        Tool::TrendLine.default_style(),
    )
    .expect("a trend line");
    let mut value = serde_json::to_value(drawing).unwrap();
    let body = value
        .as_object_mut()
        .and_then(|variants| variants.values_mut().next())
        .and_then(serde_json::Value::as_object_mut)
        .expect("a body");
    for (key, field) in extra.as_object().unwrap() {
        body.insert(key.clone(), field.clone());
    }
    value
}

#[test]
fn a_drawing_written_for_a_newer_format_is_kept_whole_even_when_this_build_could_decode_it() {
    // A trend line this build reads fine, plus a field it does not know and the marker a newer
    // build puts on a drawing that uses it: decoding would silently drop the field.
    let newer = stored_trend_line(
        7,
        serde_json::json!({"since": DRAWING_FORMAT + 1, "shadow": {"blur": 4}}),
    );
    let older = stored_trend_line(8, serde_json::json!({"shadow": {"blur": 4}}));
    let stored = serde_json::json!({"drawings": [newer.clone(), older]});
    let holder: Holder = serde_json::from_value(stored).unwrap();
    assert!(
        matches!(&holder.drawings[0], Drawing::Unreadable(raw) if *raw == newer),
        "kept as it was: {:?}",
        holder.drawings[0]
    );
    // Not drawn, selected or edited, but it keeps its id for merging.
    assert_eq!(holder.drawings[0].stored_id(), 7);
    assert!(holder.drawings[0].tool().is_none());
    // Without the marker the same drawing is an ordinary one: the gate is the marker alone.
    assert!(matches!(holder.drawings[1], Drawing::Shape { id: 8, .. }));
    // And it is written back byte for byte.
    let again = serde_json::to_value(&holder).unwrap();
    assert_eq!(again["drawings"][0], newer);
}

#[test]
fn a_since_this_build_reads_or_does_not_understand_does_not_hide_a_drawing() {
    for since in [
        serde_json::json!(0),
        serde_json::json!(DRAWING_FORMAT),
        serde_json::json!("two"),
        serde_json::json!(-3),
        serde_json::json!(null),
    ] {
        let stored = serde_json::json!({
            "drawings": [stored_trend_line(1, serde_json::json!({ "since": since }))]
        });
        let holder: Holder = serde_json::from_value(stored).unwrap();
        assert!(
            matches!(holder.drawings[0], Drawing::Shape { id: 1, .. }),
            "{since}"
        );
    }
}

#[test]
fn an_unreadable_row_is_kept_and_written_back_verbatim() {
    let stored = r#"{"drawings":[
        {"Shape":{"id":1,"geometry":{"hologram":{"x":1}}}},
        {"Fib":{"id":2,"a":{"time_ms":0,"price":1.0},"b":{"time_ms":1,"price":2.0},"locked":false}},
        "not even an object"
    ]}"#;
    let holder: Holder = serde_json::from_str(stored).unwrap();
    assert_eq!(holder.drawings.len(), 3);
    assert!(matches!(holder.drawings[0], Drawing::Unreadable(_)));
    // The retracement of an earlier build was a variant of its own, which this version lacks.
    assert!(matches!(holder.drawings[1], Drawing::Unreadable(_)));
    assert_eq!(holder.drawings[1].stored_id(), 2);
    assert!(matches!(holder.drawings[2], Drawing::Unreadable(_)));
    let again = serde_json::to_value(&holder).unwrap();
    let original: serde_json::Value = serde_json::from_str(stored).unwrap();
    // The unreadable rows come back exactly.
    for index in 0..3 {
        assert_eq!(again["drawings"][index], original["drawings"][index]);
    }
    let reread: Holder = serde_json::from_value(again).unwrap();
    assert_eq!(reread, holder);
}

#[test]
fn a_trend_line_is_one_shape_with_a_geometry_like_every_other_line() {
    let line = Drawing::build(
        Tool::TrendLine,
        1,
        &[anchor(10, 1.5), anchor(20, 2.5)],
        Tool::TrendLine.default_style(),
    )
    .unwrap();
    assert!(matches!(line.geometry(), Some(Geometry::TrendLine { .. })));
    assert_eq!(line.tool(), Some(Tool::TrendLine));
    assert_eq!(line.style(), Some(&DrawingStyle::trend_line()));
    let written = serde_json::to_value(&line).unwrap();
    assert!(written["Shape"]["geometry"].get("trend_line").is_some());
    // Text sits in the same drawing, set and cleared like any other, and the line is the
    // same line throughout.
    let mut texted = line.clone();
    texted.set_text("support");
    assert_eq!(texted.text(), "support");
    assert_eq!(texted.anchors(), line.anchors());
    assert_eq!(texted.tool(), Some(Tool::TrendLine));
    texted.set_text("");
    assert_eq!(texted, line);
}

#[test]
fn a_styled_trend_line_keeps_its_style_through_json_and_is_sanitized() {
    use crate::model::chart::kind::LineDash;
    let mut style = DrawingStyle::trend_line();
    style.stroke.color = [255, 193, 7, 255];
    style.stroke.dash = LineDash::Dashed;
    style.extend_right = true;
    let line = Drawing::build(
        Tool::TrendLine,
        4,
        &[anchor(0, 1.0), anchor(60_000, 2.0)],
        style,
    )
    .unwrap();
    let json = serde_json::to_string(&line).unwrap();
    assert!(json.contains("\"style\""), "{json}");
    let back: Drawing = serde_json::from_str(&json).unwrap();
    assert_eq!(back, line);
    assert_eq!(back.style().unwrap().stroke.color, [255, 193, 7, 255]);
    assert!(back.style().unwrap().extend_right);
    assert!(!back.style().unwrap().extend_left);

    let mut restyled = line.clone();
    let mut wild = style;
    wild.stroke.width = f32::NAN;
    restyled.set_style(wild);
    assert!(restyled.style().unwrap().stroke.width.is_finite());
    // Moving the anchors and the lock still work on a styled line.
    restyled.set_locked(true);
    assert!(restyled.locked());
}

#[test]
fn a_missing_list_decodes_as_empty_and_a_degenerate_shape_is_unreadable() {
    let holder: Holder = serde_json::from_str("{}").unwrap();
    assert!(holder.drawings.is_empty());
    let empty_path = r#"{"drawings":[{"Shape":{"id":1,"geometry":{"path":{"points":[]}}}}]}"#;
    let holder: Holder = serde_json::from_str(empty_path).unwrap();
    assert!(matches!(holder.drawings[0], Drawing::Unreadable(_)));
}

fn rich_style() -> DrawingStyle {
    let mut style = DrawingStyle::default();
    style.pitchfork_levels[3].line.enabled = true;
    style.pitchfork_levels[3].ratio = 0.7;
    style.channel_levels[1].line.enabled = true;
    style.regression.upper_dev = 1.5;
    style.regression.source = crate::model::chart::kind::PriceSource::Hl2;
    style.use_one_color = true;
    style.time_label = true;
    style.hide_text = true;
    style.text.orientation = crate::model::drawings::style::TextOrientation::Vertical;
    style.border.enabled = true;
    style.border.color = [10, 20, 30, 200];
    style.wrap = true;
    style.box_width = 180.0;
    style.pattern.labels = false;
    style.pattern.ratios = false;
    style.pattern.precision = 5;
    style.pattern.degree = crate::model::pattern::elliott::Degree::Minute;
    style.position.account = 25_000.0;
    style.position.risk_percent = false;
    style.position.risk = 125.5;
    style.position.compact = true;
    style.ghost.average = 1.25;
    style.ghost.draw_wick = false;
    style.vwap.source = crate::model::chart::kind::PriceSource::Ohlc4;
    style.vwap.bands[2].enabled = true;
    style.profile.rows = 48;
    style.profile.volume = crate::model::forecast::style::ProfileVolume::Delta;
    style.profile.right = true;
    style.measure.volume = false;
    style
}

#[test]
fn every_new_geometry_round_trips_with_a_customised_style() {
    let anchors: Vec<Anchor> = (0..7)
        .map(|i| anchor(i * 60_000, 100.0 + i as f64 * 7.5))
        .collect();
    for tool in Tool::GROUPED {
        let count = match tool.spec().placement {
            crate::model::drawings::tool::Placement::Points(count) => count as usize,
            crate::model::drawings::tool::Placement::Single => 1,
            _ => continue,
        };
        let mut drawing = Drawing::sample(tool, 3, &anchors[..count], rich_style()).unwrap();
        drawing.set_text("on the line");
        let json = serde_json::to_string(&drawing).unwrap();
        let back: Drawing = serde_json::from_str(&json).unwrap();
        assert_eq!(back, drawing, "{tool:?}: {json}");
        assert_eq!(back.tool(), Some(tool));
        assert_eq!(back.text(), drawing.text());
    }
}

#[test]
fn a_style_that_uses_none_of_the_new_features_is_written_without_them() {
    let style = serde_json::to_value(DrawingStyle::default()).unwrap();
    let keys: Vec<&str> = style
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    for new in [
        "pitchfork_levels",
        "channel_levels",
        "regression",
        "use_one_color",
        "time_label",
        "hide_text",
        "border",
        "wrap",
        "box_width",
        "pattern",
        "position",
        "ghost",
        "vwap",
        "profile",
        "measure",
    ] {
        assert!(!keys.contains(&new), "{new} would rewrite stored drawings");
    }
    assert!(
        style["text"].get("orientation").is_none(),
        "the default text orientation is not stored"
    );
    // Used, they are written, and a row without them reads back as the default.
    let used = serde_json::to_value(rich_style()).unwrap();
    assert!(used.get("pitchfork_levels").is_some() && used.get("time_label").is_some());
    let partial: DrawingStyle =
        serde_json::from_str(r#"{"stroke":{"width":3.0},"pitchfork_levels":[]}"#)
            .unwrap_or_default();
    assert_eq!(
        partial,
        DrawingStyle::default(),
        "a wrong-sized array is no style"
    );
    let bare: DrawingStyle = serde_json::from_str(r#"{"stroke":{"width":3.0}}"#).unwrap();
    assert_eq!(
        bare.pitchfork_levels,
        DrawingStyle::default().pitchfork_levels
    );
    assert_eq!(bare.regression, DrawingStyle::default().regression);
}

#[test]
fn every_forecast_volume_and_measurement_tool_says_which_it_is_and_round_trips() {
    let anchors: Vec<Anchor> = (0..7)
        .map(|i| anchor(i * 60_000, 100.0 + (i % 3) as f64 * 7.5 + i as f64))
        .collect();
    for tool in Tool::forecast_tools() {
        let count = match tool.spec().placement {
            crate::model::drawings::tool::Placement::Points(count) => count as usize,
            crate::model::drawings::tool::Placement::Single => 1,
            other => panic!("{tool:?} is placed by {other:?}"),
        };
        let drawing = Drawing::sample(tool, 7, &anchors[..count], rich_style())
            .unwrap_or_else(|| panic!("{tool:?}"));
        assert_eq!(drawing.tool(), Some(tool));
        let written = serde_json::to_value(&drawing).unwrap();
        let back: Drawing = serde_json::from_value(written.clone()).unwrap();
        assert_eq!(back, drawing, "{tool:?}: {written}");
        // A default style leaves every new option out of the row.
        let plain = Drawing::sample(tool, 7, &anchors[..count], tool.default_style()).unwrap();
        let plain = serde_json::to_value(&plain).unwrap();
        for key in ["position", "ghost", "vwap", "profile", "measure", "pattern"] {
            assert!(
                plain["Shape"]["style"].get(key).is_none(),
                "{tool:?} writes {key}"
            );
        }
    }
}

#[test]
fn a_bars_pattern_with_no_bars_or_a_broken_number_is_unreadable() {
    let good = r#"{"Shape":{"id":1,"geometry":{"bars":{"at":{"time_ms":1,"price":2.0},"from_ms":0,"to_ms":1,"bars":[[0.0,1.0,-1.0,0.5]]}}}}"#;
    let empty = r#"{"Shape":{"id":2,"geometry":{"bars":{"at":{"time_ms":1,"price":2.0},"from_ms":0,"to_ms":1,"bars":[]}}}}"#;
    let stored = format!(r#"{{"drawings":[{good},{empty}]}}"#);
    let holder: Holder = serde_json::from_str(&stored).unwrap();
    assert_eq!(holder.drawings[0].tool(), Some(Tool::BarsPattern));
    assert!(matches!(holder.drawings[1], Drawing::Unreadable(_)));
}

#[test]
fn every_pattern_wave_and_cycle_is_one_shape_that_says_which_and_round_trips() {
    let anchors: Vec<Anchor> = (0..7)
        .map(|i| anchor(i * 60_000, 100.0 + (i % 3) as f64 * 7.5 + i as f64))
        .collect();
    for tool in Tool::pattern_tools() {
        let count = match tool.spec().placement {
            crate::model::drawings::tool::Placement::Points(count) => count as usize,
            other => panic!("{tool:?} is placed by {other:?}"),
        };
        let drawing = Drawing::build(tool, 7, &anchors[..count], tool.default_style())
            .unwrap_or_else(|| panic!("{tool:?}"));
        assert_eq!(drawing.tool(), Some(tool));
        let mut placed = anchors[..count].to_vec();
        if tool == Tool::TimeCycles {
            // Its end stands on its start's baseline.
            placed[1].price = placed[0].price;
        }
        assert_eq!(drawing.anchors(), placed);
        let written = serde_json::to_value(&drawing).unwrap();
        let geometry = &written["Shape"]["geometry"];
        let key = geometry
            .as_object()
            .unwrap()
            .keys()
            .next()
            .unwrap()
            .as_str();
        assert!(
            matches!(key, "pattern" | "wave" | "cycle"),
            "{tool:?} is stored as {key}"
        );
        // The default options are not written into every drawing.
        assert!(
            written["Shape"]["style"].get("pattern").is_none(),
            "{tool:?}"
        );
        let back: Drawing = serde_json::from_value(written).unwrap();
        assert_eq!(back, drawing);
    }
}

#[test]
fn a_pattern_with_the_wrong_number_of_pivots_is_unreadable_not_drawn() {
    // A stored pattern whose pivots do not match its kind is a damaged row: kept, never drawn.
    let stored = r#"{"drawings":[
        {"Shape":{"id":1,"geometry":{"pattern":{"kind":"xabcd","points":[
            {"time_ms":0,"price":1.0},{"time_ms":1,"price":2.0}]}}}},
        {"Shape":{"id":2,"geometry":{"wave":{"kind":"impulse","points":[
            {"time_ms":0,"price":1.0}]}}}},
        {"Shape":{"id":3,"geometry":{"cycle":{"kind":"sine_line",
            "a":{"time_ms":0,"price":1.0},"b":{"time_ms":9,"price":2.0}}}}}
    ]}"#;
    let holder: Holder = serde_json::from_str(stored).unwrap();
    assert!(matches!(holder.drawings[0], Drawing::Unreadable(_)));
    assert!(matches!(holder.drawings[1], Drawing::Unreadable(_)));
    assert_eq!(holder.drawings[2].tool(), Some(Tool::SineLine));
    // And a pattern kind this version does not know stays as it was.
    let future = r#"{"drawings":[{"Shape":{"id":4,"geometry":{"pattern":{"kind":"wolfe_wave","points":[]}}}}]}"#;
    let holder: Holder = serde_json::from_str(future).unwrap();
    assert!(matches!(holder.drawings[0], Drawing::Unreadable(_)));
}

#[test]
fn a_stored_position_with_its_stop_left_behind_is_lined_up_on_load() {
    let mut stored = Drawing::sample(
        Tool::LongPosition,
        1,
        &[anchor(0, 100.0), anchor(9_000, 110.0), anchor(9_000, 95.0)],
        Tool::LongPosition.default_style(),
    )
    .unwrap();
    stored.anchors_mut()[2].time_ms = 20_000;
    let read = lenient::read(serde_json::to_value(&stored).unwrap());
    assert_eq!(read.anchors()[2], anchor(9_000, 95.0));
}

#[test]
fn an_unreadable_row_still_reports_the_id_it_was_saved_with() {
    let future: Drawing = lenient_one(r#"{"Shape":{"id":41,"geometry":{"hologram":{}}}}"#);
    assert_eq!(future.id(), 0);
    assert_eq!(future.stored_id(), 41);
    assert_eq!(lenient_one(r#""garbage""#).stored_id(), 0);
    let anchors = [anchor(0, 1.0), anchor(10, 2.0)];
    let readable = Drawing::build(Tool::Rectangle, 7, &anchors, DrawingStyle::default()).unwrap();
    assert_eq!(readable.stored_id(), 7);
}

fn lenient_one(json: &str) -> Drawing {
    let holder: Holder = serde_json::from_str(&format!(r#"{{"drawings":[{json}]}}"#)).unwrap();
    holder.drawings.into_iter().next().unwrap()
}
