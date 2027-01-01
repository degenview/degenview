#![allow(clippy::field_reassign_with_default)]
//! The snapshot against the live chart: the same frame, minus everything a pointer can reach.

use super::canvas_tests::{HOUR, Harness, SIZE, series, wait_for_run, with_panes};
use super::*;
use crate::model::chart::snapshot::{SnapshotDimensions, SnapshotScale};
use crate::model::{ChartCanvas, Drawing, Tool};
use eframe::egui::ColorImage;
use eframe::egui::epaint::ClippedShape;

pub(super) fn input(harness: &Harness, include_trading: bool) -> SnapshotInput<'_> {
    SnapshotInput {
        symbol: "BTCUSDT",
        source: DataSource::Binance,
        candles: &harness.candles,
        scale_mode: PriceScaleMode::Regular,
        scale_inverted: false,
        indicators: &harness.indicators,
        drawings: &harness.drawings,
        open_notes: &[],
        images: None,
        hide_all_drawings: false,
        replay_active: harness.replay_active,
        countdown: harness.card.countdown,
        extended: harness.card.shown_extended_quote(),
        include_trading,
        frame: SnapshotFrame::default(),
    }
}

/// What the snapshot paints into `rect` of a plain context the size of the live one.
pub(super) fn snapshot_shapes(
    harness: &Harness,
    rect: Rect,
    include_trading: bool,
) -> Vec<ClippedShape> {
    let ctx = egui::Context::default();
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SIZE)),
        ..Default::default()
    };
    let mut output = ctx.run_ui(raw, |ui| {
        harness
            .card
            .paint_snapshot(&ui.painter_at(rect), rect, &input(harness, include_trading))
            .expect("a chart to paint");
    });
    output.textures_delta.clear();
    std::mem::take(&mut output.shapes)
}

/// A shape written out. Text is its words, place, size and colour: where each glyph landed in
/// the font atlas depends on what a context drew before, not on what it drew.
fn describe(shape: &Shape) -> String {
    match shape {
        Shape::Text(text) => format!(
            "Text {:?} at {:?} {:?}",
            text.galley.text(),
            text.pos,
            text.galley
                .job
                .sections
                .iter()
                .map(|section| (section.format.font_id.clone(), section.format.color))
                .collect::<Vec<_>>()
        ),
        Shape::Vec(shapes) => shapes.iter().map(describe).collect::<Vec<_>>().join("; "),
        other => format!("{other:?}"),
    }
}

pub(super) fn dumped(shapes: &[ClippedShape]) -> Vec<String> {
    shapes
        .iter()
        .map(|clipped| format!("{:?} {}", clipped.clip_rect, describe(&clipped.shape)))
        .collect()
}

/// A shape in a few words, for a failure to be read.
fn gist(dump: &str) -> String {
    dump.chars().take(160).collect()
}

/// The live chart's last frame with nothing pointing at it, and its plot's rectangle. The
/// scale button of the corner is the live chart's alone and has a test of its own below, so the
/// comparisons of everything else leave it out.
pub(super) fn settled(harness: &mut Harness) -> (Vec<ClippedShape>, Rect) {
    harness.card.set_scale_menu(false);
    let mut last = harness.frame();
    for _ in 0..4 {
        last = harness.frame();
    }
    (last.0, last.1.rect.expect("the chart's rectangle"))
}

/// Filters out bottom-row UI chrome ("Go to" + clock) that the live frame paints but a
/// snapshot picture does not, from the live side of a live-vs-snapshot comparison.
///
/// A shape counts as bottom-row chrome when its painted centre lies inside the bottom row.
/// Using the centre (rather than intersecting the whole bounding rect) avoids clipping shapes
/// that merely span the row's upper edge, such as the full-card background or the price axis'
/// vertical edge line.
fn exclude_bottom_row(shapes: Vec<ClippedShape>, rect: Rect) -> Vec<ClippedShape> {
    let bottom_row_top = rect.bottom() - super::frame::BOTTOM_ROW_HEIGHT;
    shapes
        .into_iter()
        .filter(|s| s.shape.visual_bounding_rect().center().y <= bottom_row_top)
        .collect()
}

/// What the live chart painted that the snapshot did not, and the other way round.
fn differences(live: &[ClippedShape], snapshot: &[ClippedShape]) -> (Vec<String>, Vec<String>) {
    let (mut live, mut snapshot) = (dumped(live), dumped(snapshot));
    live.retain(
        |shape| match snapshot.iter().position(|other| other == shape) {
            Some(index) => {
                snapshot.remove(index);
                false
            }
            None => true,
        },
    );
    (live, snapshot)
}

fn counting(remaining_ms: i64) -> crate::model::chart::countdown::Countdown {
    crate::model::chart::countdown::Countdown {
        close_ms: 1_000_000 + remaining_ms,
        remaining_ms,
    }
}

#[test]
fn a_countdown_snapshots_as_the_live_chart_draws_it() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.card.set_countdown(Some(counting(125_000)));
    let (live, rect) = settled(&mut harness);
    let snapshot = snapshot_shapes(&harness, rect, false);
    assert!(
        snapshot
            .iter()
            .any(|clipped| describe(&clipped.shape).contains("02:05")),
        "the picture carries the countdown"
    );
    let (only_live, only_snapshot) = differences(
        &exclude_bottom_row(live, rect),
        &exclude_bottom_row(snapshot, rect),
    );
    assert_eq!(only_snapshot, Vec::<String>::new());
    assert_eq!(only_live, Vec::<String>::new());
}

#[test]
fn a_snapshot_keeps_the_countdown_it_was_taken_with() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.card.set_countdown(Some(counting(125_000)));
    let (_, rect) = settled(&mut harness);
    let frozen = input(&harness, false).countdown;
    // The bar closes and the chart counts a new one while the picture is being made.
    harness.card.set_countdown(Some(counting(299_000)));
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SIZE)),
            ..Default::default()
        },
        |ui| {
            let mut later = input(&harness, false);
            later.countdown = frozen;
            harness
                .card
                .paint_snapshot(&ui.painter_at(rect), rect, &later)
                .expect("a chart to paint");
        },
    );
    output.textures_delta.clear();
    let painted: String = output.shapes.iter().map(|c| describe(&c.shape)).collect();
    assert!(painted.contains("02:05") && !painted.contains("04:59"));
}

#[test]
fn every_chart_type_snapshots_as_it_draws() {
    for chart_type in ChartType::ALL {
        let mut harness = Harness::new(ChartCanvas::default());
        harness.card.appearance_mut().style.chart_type = chart_type;
        let (live, rect) = settled(&mut harness);
        let (only_live, only_snapshot) = differences(
            &exclude_bottom_row(live, rect),
            &exclude_bottom_row(snapshot_shapes(&harness, rect, false), rect),
        );
        assert!(
            only_snapshot.is_empty(),
            "{chart_type:?}: {}",
            only_snapshot.len()
        );
        assert!(only_live.is_empty(), "{chart_type:?}: {}", only_live.len());
    }
}

/// Candles that rise and fall far enough for the trend to flip both ways, on a price-based
/// type's bars too.
fn swinging(count: usize) -> Vec<Kline> {
    let mut candles = series(count);
    for (index, candle) in candles.iter_mut().enumerate() {
        let close = 200.0 + (index as f64 * 0.03).sin() * 100.0 + (index as f64 * 0.9).sin() * 20.0;
        let open = close - 1.0;
        (candle.open, candle.close) = (open, close);
        (candle.high, candle.low) = (close + 2.0, open - 2.0);
    }
    candles
}

/// A snapshot may be of a chart on a tab that was never shown, or one whose type was changed
/// while hidden: volume, trend flips and the last-price tag take the colours of the type the
/// picture draws, not of whatever a frame on screen last drew.
#[test]
fn a_chart_not_on_screen_snapshots_in_its_types_own_colours() {
    const UP: [u8; 4] = [200, 100, 50, 255];
    const DOWN: [u8; 4] = [40, 150, 220, 255];
    for chart_type in [ChartType::Bars, ChartType::Kagi] {
        for last_shown in [None, Some(ChartType::Candles)] {
            let mut harness = Harness::new(ChartCanvas::default());
            harness.candles = swinging(1200);
            harness.card.set_visible_candles(500);
            harness.indicators.show_volume = true;
            harness.indicators.show_trend_flips = true;
            if let Some(before) = last_shown {
                harness.card.set_chart_type(before);
                settled(&mut harness);
            }
            harness.card.set_chart_type(chart_type);
            let style = harness.card.chart_style_mut();
            (style.bars.up, style.bars.down) = (Some(UP), Some(DOWN));
            (style.kagi.up, style.kagi.down) = (Some(UP), Some(DOWN));
            let rect = Rect::from_min_size(Pos2::ZERO, SIZE);
            let picture = snapshot_shapes(&harness, rect, false);
            let flips: Vec<Color32> = picture
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    Shape::Path(path) if path.closed && path.points.len() == 3 => Some(path.fill),
                    _ => None,
                })
                .collect();
            let [up, down] = [UP, DOWN].map(|[r, g, b, _]| Color32::from_rgb(r, g, b));
            assert!(
                flips.contains(&up)
                    && flips.contains(&down)
                    && flips.iter().all(|fill| *fill == up || *fill == down),
                "{chart_type:?}: flips of both ways in the type's colours, not {flips:?}"
            );
            let hidden = dumped(&picture);
            settled(&mut harness);
            let shown = dumped(&snapshot_shapes(&harness, rect, false));
            let differing: Vec<String> = hidden
                .iter()
                .filter(|shape| !shown.contains(shape))
                .map(|shape| gist(shape))
                .collect();
            assert!(
                hidden == shown,
                "{chart_type:?} after {last_shown:?}: {} shapes differ, e.g. {:#?}",
                differing.len(),
                differing.first()
            );
        }
    }
}

fn same_as_live(harness: &mut Harness, include_trading: bool) {
    let (mut live, rect) = settled(harness);
    let mut pictured = snapshot_shapes(harness, rect, include_trading);
    // The legend's folding toggle is a control, which a picture leaves out. What else lies
    // wholly inside its corner is left out of both.
    if let Some(toggle) = harness.card.legend_toggle {
        let toggle = toggle.expand(1.0);
        let outside =
            |shape: &ClippedShape| !toggle.contains_rect(shape.shape.visual_bounding_rect());
        live.retain(outside);
        pictured.retain(outside);
    }
    // The bottom row ("Go to" + clock) is UI chrome painted by the live frame but not part of a
    // snapshot picture: leave it out of both sides of the comparison.
    let live = exclude_bottom_row(live, rect);
    let pictured = exclude_bottom_row(pictured, rect);
    let (only_live, only_snapshot) = differences(&live, &pictured);
    let gists = |dumps: &[String]| dumps.iter().map(|dump| gist(dump)).collect::<Vec<_>>();
    assert!(only_snapshot.is_empty(), "{:#?}", gists(&only_snapshot));
    assert!(only_live.is_empty(), "{:#?}", gists(&only_live));
}

#[test]
fn comparison_overlays_snapshot_as_they_draw() {
    use super::overlay_tests::{harness as overlaid, market};
    // One on the chart's scale, one on its own (its tag sits in the plot), one with a gap.
    let mut gappy = market(300, |n| 40.0 + n as f64 * 0.1);
    gappy.retain(|c| c.open_time / HOUR % 7 != 0);
    let mut harness = overlaid(&[
        ("ETHUSDT", market(300, |n| 4_000.0 + n as f64)),
        ("SOLUSDT", market(300, |n| 150.0 + n as f64 * 0.3)),
        ("XRPUSDT", gappy),
    ]);
    let mut list = harness.card.overlay_list().clone();
    let own = list.as_slice()[1].id;
    list.set_scale(own, crate::model::overlay::ScaleChoice::Own);
    let feeds = vec![
        super::overlay_tests::feed(market(300, |n| 4_000.0 + n as f64)),
        super::overlay_tests::feed(market(300, |n| 150.0 + n as f64 * 0.3)),
        super::overlay_tests::feed({
            let mut gappy = market(300, |n| 40.0 + n as f64 * 0.1);
            gappy.retain(|c| c.open_time / HOUR % 7 != 0);
            gappy
        }),
    ];
    harness
        .card
        .set_overlays(list, feeds, 2, DataSource::Binance, "BTCUSDT");
    same_as_live(&mut harness, false);
}

pub(super) fn everything_on() -> IndicatorConfig {
    IndicatorConfig {
        show_volume: true,
        show_ema: true,
        show_bollinger: true,
        show_trend_flips: true,
        ..IndicatorConfig::default()
    }
}

pub(super) fn trend_line() -> Drawing {
    Drawing::build(
        Tool::TrendLine,
        1,
        &[
            crate::model::Anchor {
                time_ms: 250 * HOUR,
                price: 222.0,
            },
            crate::model::Anchor {
                time_ms: 270 * HOUR,
                price: 245.0,
            },
        ],
        Tool::TrendLine.default_style(),
    )
    .expect("builds")
}

#[test]
fn built_in_indicators_snapshot_as_they_draw() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.indicators = everything_on();
    same_as_live(&mut harness, false);
}

#[test]
fn drawings_snapshot_as_they_draw() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.drawings = vec![trend_line()];
    same_as_live(&mut harness, false);
}

/// A snapshot may be of a chart on a tab that was never shown: a drawing past the last bar stands
/// where that chart's own bars would put it, not on a clock a frame on screen left behind.
#[test]
fn a_chart_never_on_screen_snapshots_on_its_own_clock() {
    let shapes = |drawn: bool| {
        let mut harness = Harness::new(ChartCanvas::default());
        harness.source = DataSource::Alpaca;
        let last = harness.candles.last().expect("candles").open_time;
        let mut line = trend_line();
        line.anchors_mut()[1].time_ms = last + 40 * HOUR;
        harness.drawings = vec![line];
        if drawn {
            harness.draw();
        }
        let rect = Rect::from_min_size(Pos2::ZERO, SIZE);
        let ctx = egui::Context::default();
        let raw = egui::RawInput {
            screen_rect: Some(rect),
            ..Default::default()
        };
        let mut output = ctx.run_ui(raw, |ui| {
            let mut input = input(&harness, false);
            input.source = harness.source;
            harness
                .card
                .paint_snapshot(&ui.painter_at(rect), rect, &input)
                .expect("a chart to paint");
        });
        output.textures_delta.clear();
        dumped(&output.shapes)
    };
    assert_eq!(shapes(false), shapes(true));
}

#[test]
fn every_pattern_wave_and_cycle_snapshots_as_it_draws() {
    for (_, tool, anchors) in pattern_sets() {
        let mut harness = Harness::new(ChartCanvas::default());
        harness.drawings =
            vec![Drawing::build(tool, 1, &anchors, tool.default_style()).expect("builds")];
        // The same shapes, labels included, as the live frame: and not the handles of a
        // selection, which a snapshot never carries.
        same_as_live(&mut harness, false);
    }
}

#[test]
fn every_forecast_volume_and_measurement_tool_snapshots_as_it_draws() {
    for (_, drawing) in forecast_drawings() {
        let mut harness = Harness::new(ChartCanvas::default());
        harness.drawings = vec![drawing];
        same_as_live(&mut harness, false);
    }
}

#[test]
fn hidden_drawings_stay_hidden_and_visible_ones_are_drawn() {
    let mut harness = Harness::new(ChartCanvas::default());
    settled(&mut harness);
    let rect = Rect::from_min_size(Pos2::ZERO, SIZE);
    let sorted = |harness: &Harness, hide_all: bool| {
        let ctx = egui::Context::default();
        let raw = egui::RawInput {
            screen_rect: Some(rect),
            ..Default::default()
        };
        let mut input = input(harness, false);
        input.hide_all_drawings = hide_all;
        let mut out = ctx.run_ui(raw, |ui| {
            harness
                .card
                .paint_snapshot(&ui.painter_at(rect), rect, &input)
                .expect("a chart");
        });
        out.textures_delta.clear();
        let mut shapes = dumped(&std::mem::take(&mut out.shapes));
        shapes.sort();
        shapes
    };
    let none = sorted(&harness, false);
    harness.drawings = vec![trend_line()];
    let drawn = sorted(&harness, false);
    assert_ne!(none, drawn, "a visible drawing is in the picture");
    assert_eq!(none, sorted(&harness, true), "all drawings hidden");
    let mut hidden = trend_line();
    hidden.set_hidden(true);
    harness.drawings = vec![hidden];
    assert_eq!(none, sorted(&harness, false), "one hidden drawing");
}

/// A script hidden after it ran has no output, but the drawings on its pane stay in a picture of
/// the chart, live or frozen as the Studio does, on the scale the pane last had.
#[test]
fn drawings_on_a_hidden_scripts_pane_are_in_the_picture() {
    use crate::model::chart::viewport::{ChartViewport, HorizontalViewport};
    let mut harness = with_panes(ChartCanvas::default());
    for id in harness.card.pane_ids.clone() {
        wait_for_run(&mut harness, id);
    }
    settled(&mut harness);
    let hidden = harness.card.pane_ids[0];
    harness.card.set_pine_visible(hidden, false);
    settled(&mut harness);
    let rect = Rect::from_min_size(Pos2::ZERO, SIZE);
    // Live or frozen as the Studio does, of the view the chart shows or of an earlier part of it.
    let sorted = |harness: &Harness, frozen: bool, earlier: bool| {
        let ctx = egui::Context::default();
        let raw = egui::RawInput {
            screen_rect: Some(rect),
            ..Default::default()
        };
        let kept = harness.card.snapshot_outputs(&input(harness, false));
        let mut input = input(harness, false);
        if frozen {
            input.frame.outputs = Some(&kept);
        }
        if earlier {
            input.frame.viewport = Some(ChartViewport {
                margin_folded: false,
                horizontal: HorizontalViewport {
                    visible: 40,
                    right_offset: 60.0,
                },
                ..ChartViewport::default()
            });
        }
        let mut out = ctx.run_ui(raw, |ui| {
            harness
                .card
                .paint_snapshot(&ui.painter_at(rect), rect, &input)
                .expect("a chart");
        });
        out.textures_delta.clear();
        let mut shapes = dumped(&std::mem::take(&mut out.shapes));
        shapes.sort();
        shapes
    };
    let cases = [(false, false), (true, false), (false, true), (true, true)];
    let none: Vec<_> = cases
        .iter()
        .map(|&(frozen, earlier)| sorted(&harness, frozen, earlier))
        .collect();
    // A level crosses the whole pane, whichever part of the chart the picture shows.
    let mut level = Drawing::build(
        Tool::HorizontalLine,
        1,
        &[crate::model::Anchor {
            time_ms: 250 * HOUR,
            price: 230.0,
        }],
        Tool::HorizontalLine.default_style(),
    )
    .expect("builds");
    level.set_pane(Some(hidden));
    harness.drawings = vec![level];
    for (&(frozen, earlier), none) in cases.iter().zip(&none) {
        assert_ne!(
            *none,
            sorted(&harness, frozen, earlier),
            "frozen: {frozen}, an earlier part: {earlier}"
        );
    }
}

const OVERLAY_VISUALS: &str = "//@version=6
indicator(\"Visuals\", overlay = true)
plot(ta.sma(close, 5), color = color.orange)
plotshape(close > open, style = shape.triangleup, location = location.belowbar, color = color.green)
bgcolor(close > open ? color.new(color.green, 92) : na)
if bar_index % 20 == 0
    label.new(bar_index, high, \"mark\")
    line.new(bar_index, low, bar_index + 5, high)
    box.new(bar_index, high, bar_index + 3, low)
var t = table.new(position.top_right, 1, 1)
table.cell(t, 0, 0, \"table text\")
";

#[test]
fn script_labels_lines_boxes_shapes_and_tables_snapshot_as_they_draw() {
    let mut harness = Harness::new(ChartCanvas::default());
    let id = harness
        .card
        .add_pine_instance(None, "Visuals", OVERLAY_VISUALS);
    wait_for_run(&mut harness, id);
    let output = harness.card.pine_visual_for_tests(id);
    assert!(
        output.labels > 0 && output.lines > 0 && output.boxes > 0 && output.tables > 0,
        "the script drew what the test needs: {output:?}"
    );
    same_as_live(&mut harness, false);
    // And the table's text really is in the image.
    let (_, rect) = settled(&mut harness);
    assert!(
        dumped(&snapshot_shapes(&harness, rect, false))
            .iter()
            .any(|shape| shape.contains("table text")),
        "the table is drawn"
    );
}

const SCALE_NONE_VISUALS: &str = "//@version=6
indicator(\"Hidden scale\", overlay = true, scale = scale.none)
plot(close * 20)
if bar_index % 25 == 0
    label.new(bar_index, close * 20, \"mark\")
    box.new(bar_index, close * 21, bar_index + 3, close * 19)
";

#[test]
fn a_scale_none_overlay_snapshots_as_it_draws() {
    let mut harness = Harness::new(ChartCanvas::default());
    let id = harness
        .card
        .add_pine_instance(None, "Hidden scale", SCALE_NONE_VISUALS);
    wait_for_run(&mut harness, id);
    let output = harness.card.pine_visual_for_tests(id);
    assert!(output.labels > 0 && output.boxes > 0, "{output:?}");
    same_as_live(&mut harness, false);
}

/// An overlay far from the price, on the price axis and on `scale.none`, written as PNGs for a
/// person to look at: the candles keep their range and the overlay is fitted to the plot.
#[test]
#[ignore = "writes images for a person to look at"]
fn gallery_of_a_scale_none_overlay() {
    let Some(dir) = std::env::var_os("DEGENVIEW_GALLERY_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    for (name, scale) in [("scale-shared", ""), ("scale-none", ", scale = scale.none")] {
        let mut harness = Harness::new(ChartCanvas::default());
        let source = format!(
            "//@version=6
indicator(\"Hidden scale\", overlay = true{scale})
plot(close * 20, \"x20\", color.orange)
"
        );
        let id = harness
            .card
            .add_pine_instance(None, "Hidden scale", &source);
        wait_for_run(&mut harness, id);
        settled(&mut harness);
        let size = harness.card.snapshot_size();
        let dimensions =
            SnapshotDimensions::fit(size.x, size.y, SnapshotScale::X2).expect("a size");
        let scene = harness
            .card
            .snapshot_scene(&input(&harness, false), dimensions, Color32::BLACK)
            .expect("a scene");
        let image = crate::service::snapshot::raster::rasterize(&scene).expect("drawn");
        let png = crate::service::snapshot::export::encode_png(&image).expect("encoded");
        std::fs::write(dir.join(format!("{name}.png")), png).expect("written");
    }
}

const TOOLTIP_VISUALS: &str = "//@version=6
indicator(\"Tips\", overlay = true)
var t = table.new(position.top_right, 1, 1)
table.cell(t, 0, 0, \"table text\", tooltip = \"cell tip\\nsecond line\")
";

#[test]
fn a_cell_tooltip_shows_on_hover_in_the_live_chart_and_never_in_a_snapshot() {
    let mut harness = Harness::new(ChartCanvas::default());
    let id = harness
        .card
        .add_pine_instance(None, "Tips", TOOLTIP_VISUALS);
    wait_for_run(&mut harness, id);
    harness.ctx.all_styles_mut(|style| {
        style.interaction.tooltip_delay = 0.0;
        style.interaction.show_tooltips_only_when_still = false;
    });
    let shows_tip = |harness: &mut Harness, at: Pos2| {
        harness.pointer = Some(at);
        let mut last = harness.frame();
        for _ in 0..3 {
            last = harness.frame();
        }
        dumped(&last.0)
            .iter()
            .any(|shape| shape.contains("cell tip"))
    };
    // Nothing is pointed at: no tooltip.
    assert!(!shows_tip(&mut harness, Pos2::new(5.0, SIZE.y / 2.0)));
    // The table is pinned to the plot's top right: look for the cell, which must be found.
    let mut found = None;
    'scan: for y in (4..80).step_by(4) {
        for x in ((SIZE.x as i32 - 140)..(SIZE.x as i32 - 40)).step_by(4) {
            let at = Pos2::new(x as f32, y as f32);
            if shows_tip(&mut harness, at) {
                found = Some(at);
                break 'scan;
            }
        }
    }
    let at = found.expect("the cell's tooltip shows while the pointer rests on it");
    // The pointer leaves the cell: the tooltip goes.
    assert!(!shows_tip(&mut harness, Pos2::new(5.0, at.y)));
    // A snapshot has no pointer and no tooltip.
    harness.pointer = Some(at);
    let (_, rect) = settled(&mut harness);
    assert!(
        !dumped(&snapshot_shapes(&harness, rect, false))
            .iter()
            .any(|shape| shape.contains("cell tip")),
        "the snapshot shows no tooltip"
    );
}

#[test]
fn script_panes_snapshot_as_they_draw() {
    same_as_live(&mut with_panes(ChartCanvas::default()), false);
}

// MARK: Account and alerts

pub(super) fn with_account(harness: &mut Harness) {
    harness.card.paper.show_markers = true;
    let instrument =
        crate::model::paper::PaperInstrument::chart("BTCUSDT", "BTC/USDT", DataSource::Binance);
    harness.card.paper.positions = vec![(
        crate::model::paper::PaperPosition {
            account_id: 1,
            instrument,
            signed_quantity: 1.0,
            average_entry_price: 240.0,
            realized_gross_pnl: 0.0,
            commissions: 0.0,
            opened_at: 0,
            updated_at: 0,
        },
        12.5,
    )];
    harness
        .card
        .set_alert_lines(vec![crate::model::alert::line::AlertLine {
            id: 7,
            price: 230.0,
            paused: false,
            way: crate::model::alert::Way::Up,
            percent: false,
            editable: true,
        }]);
    // Open, so the pill is in both frames and in the check below.
    harness.card.set_alert_open(7, true);
}

#[test]
fn alerts_and_the_account_snapshot_as_the_chart_shows_them() {
    let mut harness = Harness::new(ChartCanvas::default());
    with_account(&mut harness);
    same_as_live(&mut harness, true);
}

#[test]
fn the_account_stays_out_of_a_snapshot_unless_asked_for() {
    let mut harness = Harness::new(ChartCanvas::default());
    with_account(&mut harness);
    let (live, rect) = settled(&mut harness);
    let (only_live, only_snapshot) = differences(&live, &snapshot_shapes(&harness, rect, false));
    assert!(only_snapshot.is_empty(), "{only_snapshot:?}");
    let missing = only_live.join("\n");
    assert!(
        missing.contains("Long") || missing.contains("LONG") || missing.contains("BUY"),
        "the position's pill is left out: {missing}"
    );
    assert!(
        !missing.contains("230"),
        "an alert is the chart's, not the account's, and stays"
    );
}

// MARK: What a pointer would add

#[test]
fn the_crosshair_a_hover_and_the_replay_badge_never_reach_a_snapshot() {
    let mut plain = Harness::new(ChartCanvas::default());
    let (_, rect) = settled(&mut plain);
    let mut pointed = Harness::new(ChartCanvas::default());
    pointed.crosshair = Some(CrosshairInfo {
        frozen: false,
        owner_id: 1,
        x_fraction: 0.4,
        time: None,
        level: Some(HoverLevel::Price(240.0)),
    });
    pointed.pointer = Some(Pos2::new(300.0, 200.0));
    let (live, _) = settled(&mut pointed);
    let (only_live, _) = differences(
        &exclude_bottom_row(live, rect),
        &exclude_bottom_row(snapshot_shapes(&pointed, rect, false), rect),
    );
    assert!(
        !only_live.is_empty(),
        "the live chart does draw a crosshair"
    );
    let shot = |harness: &Harness| {
        let mut shapes = dumped(&snapshot_shapes(harness, rect, false));
        shapes.sort();
        shapes
    };
    assert_eq!(shot(&plain), shot(&pointed));

    // A replay names itself in the watermark; its badge and pick marker are the live chart's.
    let mut canvas = ChartCanvas::default();
    canvas.watermark.mode = crate::model::chart::canvas::WatermarkMode::Replay;
    let mut replaying = Harness::new(canvas);
    replaying.replay_active = true;
    let (live, rect) = settled(&mut replaying);
    let snapshot = dumped(&snapshot_shapes(&replaying, rect, false));
    assert!(snapshot.iter().any(|shape| shape.contains("Replay")));
    let (only_live, only_snapshot) = differences(
        &exclude_bottom_row(live, rect),
        &exclude_bottom_row(snapshot_shapes(&replaying, rect, false), rect),
    );
    assert!(only_snapshot.is_empty());
    // (The plot's own replay badge only shows on a narrow chart; this one is wide.)
    assert!(only_live.is_empty(), "{only_live:?}");
}

#[test]
fn the_scale_button_is_the_live_chart_alone_and_never_reaches_a_snapshot() {
    let mut with_button = Harness::new(ChartCanvas::default());
    for _ in 0..5 {
        with_button.frame();
    }
    let (live, rect) = {
        let last = with_button.frame();
        (last.0, last.1.rect.expect("the chart's rectangle"))
    };
    let mut without_button = Harness::new(ChartCanvas::default());
    let (quiet, _) = settled(&mut without_button);
    let (drawn_only_with_it, lost) = differences(&live, &quiet);
    assert!(lost.is_empty(), "nothing is taken away: {lost:?}");
    assert!(
        !drawn_only_with_it.is_empty(),
        "the live chart draws the button in the corner"
    );
    // The snapshot is the same image whether the live chart carries the button or not.
    let image = |harness: &Harness| {
        let mut shapes = dumped(&snapshot_shapes(harness, rect, false));
        shapes.sort();
        shapes
    };
    assert_eq!(image(&with_button), image(&without_button));
}

#[test]
fn the_locked_cursor_line_is_not_part_of_the_image() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.card.set_time_lock(Some(250 * HOUR));
    let (live, rect) = settled(&mut harness);
    let (only_live, only_snapshot) = differences(
        &exclude_bottom_row(live, rect),
        &exclude_bottom_row(snapshot_shapes(&harness, rect, false), rect),
    );
    assert!(only_snapshot.is_empty());
    assert!(!only_live.is_empty());
}

// MARK: The image

fn scene_of(harness: &Harness, scale: SnapshotScale) -> crate::service::snapshot::raster::Scene {
    let size = harness.card.snapshot_size();
    let dimensions = SnapshotDimensions::fit(size.x, size.y, scale).expect("a size");
    harness
        .card
        .snapshot_scene(&input(harness, false), dimensions, Color32::BLACK)
        .expect("a chart to draw")
}

#[test]
fn a_snapshot_is_an_image_of_the_chart_at_the_scale_asked_for() {
    let mut harness = Harness::new(ChartCanvas::default());
    settled(&mut harness);
    let size = harness.card.snapshot_size();
    assert_eq!((size.x, size.y), (760.0, 520.0), "the chart's own size");
    let one = crate::service::snapshot::raster::rasterize(&scene_of(&harness, SnapshotScale::X1))
        .expect("drawn");
    let two = crate::service::snapshot::raster::rasterize(&scene_of(&harness, SnapshotScale::X2))
        .expect("drawn");
    assert_eq!(one.size, [760, 520]);
    assert_eq!(two.size, [1520, 1040]);
    // The chart is not blank, and it holds both colours of a candle.
    let count = |image: &ColorImage, color: Color32| {
        image
            .pixels
            .iter()
            .filter(|pixel| {
                pixel.r().abs_diff(color.r()) < 4
                    && pixel.g().abs_diff(color.g()) < 4
                    && pixel.b().abs_diff(color.b()) < 4
            })
            .count()
    };
    let ([ur, ug, ub], _) = crate::ui::theme::candle_colors(&harness.card.appearance());
    let up_color = Color32::from_rgb(ur, ug, ub);
    let up = count(&two, up_color);
    assert!(up > 5_000, "the sample market only rises: {up}");
    // Drawn again at twice the scale, a candle covers four times the pixels, not the same ones.
    let ratio = count(&two, up_color) as f32 / count(&one, up_color) as f32;
    assert!((3.4..5.0).contains(&ratio), "{ratio}");
}

#[test]
fn the_backdrop_is_the_canvas() {
    let mut canvas = ChartCanvas::default();
    canvas.background.mode = crate::model::chart::canvas::BackgroundMode::Gradient;
    canvas.background.top = Some([255, 0, 0, 255]);
    canvas.background.bottom = Some([0, 0, 255, 255]);
    let mut harness = Harness::new(canvas);
    settled(&mut harness);
    let image = crate::service::snapshot::raster::rasterize(&scene_of(&harness, SnapshotScale::X1))
        .expect("drawn");
    let width = image.size[0];
    let top = image.pixels[2 * width + 2];
    let bottom = image.pixels[(image.size[1] - 3) * width + 2];
    assert!(top.r() > 240 && top.b() < 15, "{top:?}");
    assert!(bottom.b() > 240 && bottom.r() < 15, "{bottom:?}");
}

// MARK: Nothing changes

#[test]
fn taking_a_snapshot_changes_nothing_in_the_chart() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.card.appearance_mut().style.chart_type = ChartType::Renko;
    harness.card.set_visible_candles(80);
    settled(&mut harness);
    let cached = harness.card.constructed.clone().expect("renko was built");
    let viewport = harness.card.saved_viewport();
    let panes = harness.card.pane_ids.clone();
    let near_oldest = harness.card.near_oldest;
    let extent = format!("{:?}", harness.card.script_extent);
    let candles = harness.candles.clone();
    for scale in SnapshotScale::ALL {
        drop(scene_of(&harness, scale));
    }
    assert!(Arc::ptr_eq(
        &cached,
        harness.card.constructed.as_ref().expect("still built")
    ));
    assert_eq!(harness.card.saved_viewport(), viewport);
    assert_eq!(harness.card.pane_ids, panes);
    assert_eq!(format!("{:?}", harness.card.script_extent), extent);
    assert_eq!(harness.card.near_oldest, near_oldest);
    assert_eq!(harness.candles, candles);
}

#[test]
fn a_chart_with_nothing_to_draw_has_no_snapshot() {
    let mut harness = Harness::new(ChartCanvas::default());
    settled(&mut harness);
    harness.candles.clear();
    let dimensions = SnapshotDimensions::fit(760.0, 520.0, SnapshotScale::X1).expect("a size");
    assert_eq!(
        harness
            .card
            .snapshot_scene(&input(&harness, false), dimensions, Color32::BLACK)
            .err(),
        Some(SnapshotError::Empty)
    );
}

/// Prints how long each stage of a snapshot takes and how big the image is. Run with
/// `cargo test --release snapshot_cost -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement, not a check"]
fn snapshot_cost() {
    use std::time::Instant;
    let mut harness = with_panes(ChartCanvas::default());
    harness.indicators = everything_on();
    harness.drawings = vec![trend_line()];
    with_account(&mut harness);
    harness.candles = super::canvas_tests::series(500);
    settled(&mut harness);
    for scale in SnapshotScale::ALL {
        let size = harness.card.snapshot_size();
        let dimensions = SnapshotDimensions::fit(size.x, size.y, scale).expect("a size");
        let started = Instant::now();
        let scene = harness
            .card
            .snapshot_scene(&input(&harness, true), dimensions, Color32::BLACK)
            .expect("a scene");
        let frozen = started.elapsed();
        let started = Instant::now();
        let image = crate::service::snapshot::raster::rasterize(&scene).expect("drawn");
        let rasterized = started.elapsed();
        let started = Instant::now();
        let png = crate::service::snapshot::export::encode_png(&image).expect("encoded");
        let encoded = started.elapsed();
        eprintln!(
            "{}×{}: freeze+tessellate {frozen:?} (UI thread), rasterize {rasterized:?}, png {encoded:?}, {} KiB png, {} MiB raw",
            dimensions.width,
            dimensions.height,
            png.len() / 1024,
            image.pixels.len() * 4 / (1024 * 1024),
        );
    }
}

// MARK: A look at the new tools

/// The lines, channels and pitchforks on a chart, written as PNGs for a person to look at.
/// Run by hand: `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib gallery -- --ignored`.
#[test]
#[ignore = "writes images for a person to look at"]
fn gallery_of_the_lines_channels_and_pitchforks() {
    use crate::model::{Anchor, Placement};
    let Some(dir) = std::env::var_os("DEGENVIEW_GALLERY_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let at = |bar: i64, price: f64| Anchor {
        time_ms: bar * HOUR,
        price,
    };
    // Anchors in the last stretch of `series(300)`: bars 215..290, prices around 200..270.
    let anchors = [
        at(236, 230.0),
        at(262, 262.0),
        at(250, 218.0),
        at(285, 240.0),
    ];
    let make = |tool: Tool, id: u64, text: &str| {
        let count = match tool.spec().placement {
            Placement::Points(count) => usize::from(count),
            _ => 1,
        };
        let mut drawing =
            Drawing::build(tool, id, &anchors[..count], tool.default_style()).expect("builds");
        drawing.set_text(text);
        drawing
    };
    let sets: [(&str, Vec<(Tool, &str)>); 5] = [
        (
            "lines-1",
            vec![
                (Tool::TrendLine, "support"),
                (Tool::Ray, ""),
                (Tool::InfoLine, ""),
            ],
        ),
        (
            "lines-2",
            vec![
                (Tool::ExtendedLine, "extended"),
                (Tool::TrendAngle, ""),
                (Tool::HorizontalLine, "level"),
                (Tool::VerticalLine, "event"),
            ],
        ),
        (
            "lines-3",
            vec![(Tool::HorizontalRay, "ray"), (Tool::Crossline, "")],
        ),
        (
            "channels",
            vec![
                (Tool::ParallelChannel, "channel"),
                (Tool::RegressionTrend, ""),
            ],
        ),
        (
            "channels-2",
            vec![(Tool::FlatChannel, "flat"), (Tool::DisjointChannel, "")],
        ),
    ];
    let forks: Vec<(String, Vec<(Tool, &str)>)> = [
        Tool::Pitchfork,
        Tool::SchiffPitchfork,
        Tool::ModifiedSchiffPitchfork,
        Tool::InsidePitchfork,
    ]
    .into_iter()
    .map(|tool| (format!("fork-{tool:?}"), vec![(tool, "")]))
    .collect();
    let all: Vec<(String, Vec<(Tool, &str)>)> = sets
        .into_iter()
        .map(|(name, tools)| (name.to_owned(), tools))
        .chain(forks)
        .collect();
    use crate::ui::theme::{self, AppTheme};
    // Dark first, then a few again in the light theme (the faint invitation and the white-on-colour
    // tags are what a light chart puts at risk).
    for light in [false, true] {
        theme::apply(
            &egui::Context::default(),
            if light {
                AppTheme::Light
            } else {
                AppTheme::Dark
            },
        );
        for (name, tools) in &all {
            if light && !["lines-2", "channels", "fork-Pitchfork"].contains(&name.as_str()) {
                continue;
            }
            let mut harness = Harness::new(ChartCanvas::default());
            harness.drawings = tools
                .iter()
                .enumerate()
                .map(|(index, (tool, text))| make(*tool, index as u64 + 1, text))
                .collect();
            settled(&mut harness);
            let size = harness.card.snapshot_size();
            let dimensions =
                SnapshotDimensions::fit(size.x, size.y, SnapshotScale::X2).expect("a size");
            let scene = harness
                .card
                .snapshot_scene(&input(&harness, false), dimensions, Color32::BLACK)
                .expect("a scene");
            let image = crate::service::snapshot::raster::rasterize(&scene).expect("drawn");
            let png = crate::service::snapshot::export::encode_png(&image).expect("encoded");
            let suffix = if light { "-light" } else { "" };
            std::fs::write(dir.join(format!("{name}{suffix}.png")), png).expect("written");
        }
    }
    theme::apply(&egui::Context::default(), AppTheme::Dark);
}

/// RSI beside the panes a chart already has, as pictures of the chart: Stochastic and RSI (the
/// chart where RSI was drawn over the candles), then MACD under them.
/// Run by hand: `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib gallery_of_rsi -- --ignored`.
#[test]
#[ignore = "writes images for a person to look at"]
fn gallery_of_rsi_in_its_own_pane() {
    use super::canvas_tests::add_bundled;
    let Some(dir) = std::env::var_os("DEGENVIEW_GALLERY_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let picture = |harness: &mut Harness, name: &str| {
        settled(harness);
        let size = harness.card.snapshot_size();
        let dimensions =
            SnapshotDimensions::fit(size.x, size.y, SnapshotScale::X2).expect("a size");
        let scene = harness
            .card
            .snapshot_scene(&input(harness, false), dimensions, Color32::BLACK)
            .expect("a scene");
        let image = crate::service::snapshot::raster::rasterize(&scene).expect("drawn");
        let png = crate::service::snapshot::export::encode_png(&image).expect("encoded");
        std::fs::write(dir.join(format!("{name}.png")), png).expect("written");
    };
    let mut alone = Harness::new(ChartCanvas::default());
    add_bundled(&mut alone, "rsi");
    picture(&mut alone, "rsi-1-alone");

    let mut harness = Harness::new(ChartCanvas::default());
    add_bundled(&mut harness, "stochastic");
    add_bundled(&mut harness, "rsi");
    picture(&mut harness, "rsi-2-after-stochastic");
    add_bundled(&mut harness, "macd");
    picture(&mut harness, "rsi-3-then-macd");
}

/// One drawing's worth of pivots for every pattern, Elliott wave and cycle tool, in the last stretch
/// of `series(300)` (bars 215..290, prices around 200..275).
fn pattern_sets() -> Vec<(&'static str, Tool, Vec<crate::model::Anchor>)> {
    use crate::model::Anchor;
    let at = |bar: i64, price: f64| Anchor {
        time_ms: bar * HOUR,
        price,
    };
    vec![
        (
            "xabcd",
            Tool::XabcdPattern,
            // A bullish Gartley: B at 0.618 of XA, C half of AB back, D at 0.786 of XA.
            vec![
                at(220, 215.0),
                at(236, 262.0),
                at(246, 232.95),
                at(258, 247.5),
                at(272, 225.06),
            ],
        ),
        (
            "cypher",
            Tool::CypherPattern,
            vec![
                at(222, 215.0),
                at(236, 258.0),
                at(245, 236.5),
                at(258, 269.7),
                at(275, 226.7),
            ],
        ),
        (
            "head-and-shoulders",
            Tool::HeadAndShoulders,
            vec![
                at(218, 222.0),
                at(228, 244.0),
                at(238, 232.0),
                at(250, 262.0),
                at(262, 233.0),
                at(272, 246.0),
                at(282, 228.0),
            ],
        ),
        (
            "abcd",
            Tool::AbcdPattern,
            vec![
                at(225, 222.0),
                at(242, 256.0),
                at(256, 238.4),
                at(275, 272.4),
            ],
        ),
        (
            "triangle",
            Tool::TrianglePattern,
            vec![
                at(224, 262.0),
                at(234, 222.0),
                at(252, 252.0),
                at(262, 232.0),
            ],
        ),
        (
            "three-drives",
            Tool::ThreeDrivesPattern,
            vec![
                at(220, 215.0),
                at(234, 240.0),
                at(242, 228.0),
                at(254, 252.0),
                at(262, 240.0),
                at(276, 265.0),
            ],
        ),
        (
            "elliott-impulse",
            Tool::ElliottImpulse,
            vec![
                at(220, 215.0),
                at(232, 240.0),
                at(240, 226.0),
                at(258, 268.0),
                at(268, 252.0),
                at(282, 275.0),
            ],
        ),
        (
            "elliott-correction",
            Tool::ElliottCorrection,
            vec![
                at(222, 265.0),
                at(236, 240.0),
                at(250, 255.0),
                at(266, 225.0),
            ],
        ),
        (
            "elliott-triangle",
            Tool::ElliottTriangle,
            vec![
                at(220, 245.0),
                at(230, 270.0),
                at(238, 235.0),
                at(248, 262.0),
                at(258, 242.0),
                at(270, 255.0),
            ],
        ),
        (
            "elliott-double",
            Tool::ElliottDoubleCombo,
            vec![
                at(222, 262.0),
                at(236, 236.0),
                at(248, 252.0),
                at(266, 226.0),
            ],
        ),
        (
            "elliott-triple",
            Tool::ElliottTripleCombo,
            vec![
                at(220, 262.0),
                at(232, 238.0),
                at(242, 252.0),
                at(254, 230.0),
                at(264, 246.0),
                at(280, 222.0),
            ],
        ),
        (
            "cyclic-lines",
            Tool::CyclicLines,
            vec![at(230, 240.0), at(242, 240.0)],
        ),
        (
            "time-cycles",
            Tool::TimeCycles,
            vec![at(226, 225.0), at(240, 250.0)],
        ),
        (
            "sine-line",
            Tool::SineLine,
            vec![at(232, 265.0), at(250, 215.0)],
        ),
    ]
}

/// The chart patterns, Elliott waves and cycles on a chart, written as PNGs for a person to look at.
/// Run by hand: `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib gallery -- --ignored`.
#[test]
#[ignore = "writes images for a person to look at"]
fn gallery_of_the_patterns_waves_and_cycles() {
    use crate::ui::theme::{self, AppTheme};
    let Some(dir) = std::env::var_os("DEGENVIEW_GALLERY_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let sets = pattern_sets();
    for light in [false, true] {
        theme::apply(
            &egui::Context::default(),
            if light {
                AppTheme::Light
            } else {
                AppTheme::Dark
            },
        );
        for (name, tool, anchors) in &sets {
            if light && !["xabcd", "elliott-impulse", "time-cycles"].contains(name) {
                continue;
            }
            let mut harness = Harness::new(ChartCanvas::default());
            harness.drawings =
                vec![Drawing::build(*tool, 1, anchors, tool.default_style()).expect("builds")];
            settled(&mut harness);
            let size = harness.card.snapshot_size();
            let dimensions =
                SnapshotDimensions::fit(size.x, size.y, SnapshotScale::X2).expect("a size");
            let scene = harness
                .card
                .snapshot_scene(&input(&harness, false), dimensions, Color32::BLACK)
                .expect("a scene");
            let image = crate::service::snapshot::raster::rasterize(&scene).expect("drawn");
            let png = crate::service::snapshot::export::encode_png(&image).expect("encoded");
            let suffix = if light { "-light" } else { "" };
            std::fs::write(dir.join(format!("pattern-{name}{suffix}.png")), png).expect("written");
        }
    }
    theme::apply(&egui::Context::default(), AppTheme::Dark);
}

/// One drawing of every Fibonacci and Gann tool, in the last stretch of `series(300)` (bars
/// 215..290, prices around 200..275; the chart ends at bar 299).
fn fib_drawings() -> Vec<(&'static str, Drawing)> {
    use crate::model::Anchor;
    let at = |bar: i64, price: f64| Anchor {
        time_ms: bar * HOUR,
        price,
    };
    let build = |tool: Tool, anchors: &[Anchor]| {
        Drawing::build(tool, 1, anchors, tool.default_style()).expect("builds")
    };
    vec![
        (
            "fib-retracement",
            build(Tool::FibRetracement, &[at(228, 214.0), at(268, 262.0)]),
        ),
        (
            "fib-extension",
            build(
                Tool::FibExtension,
                &[at(222, 214.0), at(244, 262.0), at(258, 236.0)],
            ),
        ),
        (
            "fib-channel",
            build(
                Tool::FibChannel,
                &[at(226, 212.0), at(280, 248.0), at(250, 246.0)],
            ),
        ),
        (
            "fib-time-zone",
            build(Tool::FibTimeZone, &[at(226, 226.0), at(232, 226.0)]),
        ),
        (
            "fib-speed-fan",
            build(Tool::FibSpeedFan, &[at(224, 212.0), at(262, 252.0)]),
        ),
        (
            "fib-circles",
            build(Tool::FibCircles, &[at(236, 214.0), at(262, 252.0)]),
        ),
        (
            "fib-spiral",
            build(Tool::FibSpiral, &[at(252, 236.0), at(262, 246.0)]),
        ),
        (
            "fib-speed-arcs",
            build(Tool::FibSpeedArcs, &[at(224, 214.0), at(262, 250.0)]),
        ),
        (
            "fib-wedge",
            build(
                Tool::FibWedge,
                &[at(230, 214.0), at(256, 250.0), at(270, 232.0)],
            ),
        ),
        (
            "pitchfan",
            build(
                Tool::Pitchfan,
                &[at(226, 214.0), at(250, 258.0), at(262, 226.0)],
            ),
        ),
        (
            "gann-box",
            build(Tool::GannBox, &[at(226, 214.0), at(262, 250.0)]),
        ),
        (
            "gann-square-fixed",
            build(Tool::GannSquareFixed, &[at(226, 212.0), at(256, 244.0)]),
        ),
        (
            "gann-square",
            build(Tool::GannSquare, &[at(224, 212.0), at(266, 254.0)]),
        ),
        (
            "gann-fan",
            build(Tool::GannFan, &[at(220, 214.0), at(236, 226.0)]),
        ),
        (
            "fib-trend-time",
            build(
                Tool::FibTrendTime,
                &[at(218, 214.0), at(228, 250.0), at(240, 228.0)],
            ),
        ),
    ]
}

#[test]
fn every_fibonacci_and_gann_tool_snapshots_as_it_draws() {
    for (_, drawing) in fib_drawings() {
        let mut harness = Harness::new(ChartCanvas::default());
        harness.drawings = vec![drawing];
        same_as_live(&mut harness, false);
    }
}

/// The Fibonacci and Gann tools on a chart, written as PNGs for a person to look at.
/// Run by hand: `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib gallery_of_the_fib -- --ignored`.
#[test]
#[ignore = "writes images for a person to look at"]
fn gallery_of_the_fibonacci_and_gann_tools() {
    use crate::ui::theme::{self, AppTheme};
    let Some(dir) = std::env::var_os("DEGENVIEW_GALLERY_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    // Every tool in both themes, and a few of them on a logarithmic and a percent axis.
    for (light, mode) in [
        (false, PriceScaleMode::Regular),
        (true, PriceScaleMode::Regular),
        (false, PriceScaleMode::Logarithmic),
        (false, PriceScaleMode::Percent),
    ] {
        theme::apply(
            &egui::Context::default(),
            if light {
                AppTheme::Light
            } else {
                AppTheme::Dark
            },
        );
        for (name, drawing) in fib_drawings() {
            let scaled = ["fib-retracement", "fib-extension", "gann-box", "gann-fan"];
            if mode != PriceScaleMode::Regular && !scaled.contains(&name) {
                continue;
            }
            let mut harness = Harness::new(ChartCanvas::default());
            harness.drawings = vec![drawing];
            settled(&mut harness);
            let size = harness.card.snapshot_size();
            let dimensions =
                SnapshotDimensions::fit(size.x, size.y, SnapshotScale::X2).expect("a size");
            let mut snapshot = input(&harness, false);
            snapshot.scale_mode = mode;
            let scene = harness
                .card
                .snapshot_scene(&snapshot, dimensions, Color32::BLACK)
                .expect("a scene");
            let image = crate::service::snapshot::raster::rasterize(&scene).expect("drawn");
            let png = crate::service::snapshot::export::encode_png(&image).expect("encoded");
            let suffix = match (light, mode) {
                (true, _) => "-light",
                (_, PriceScaleMode::Logarithmic) => "-log",
                (_, PriceScaleMode::Percent) => "-percent",
                _ => "",
            };
            std::fs::write(dir.join(format!("{name}{suffix}.png")), png).expect("written");
        }
    }
    theme::apply(&egui::Context::default(), AppTheme::Dark);
}

/// One drawing of every forecasting, volume and measurement tool, in the last stretch of
/// `series(300)` (bars 215..290, prices around 200..275; the chart ends at bar 299).
fn forecast_drawings() -> Vec<(&'static str, Drawing)> {
    use crate::model::pattern::bars::BarsPattern;
    use crate::model::{Anchor, Geometry};
    let at = |bar: i64, price: f64| Anchor {
        time_ms: bar * HOUR,
        price,
    };
    let build = |tool: Tool, anchors: &[Anchor]| {
        // A position shows its stats while it is selected; the picture shows them always.
        let mut style = tool.default_style();
        style.position.always_stats = true;
        Drawing::build(tool, 1, anchors, style).expect("builds")
    };
    let candles = super::canvas_tests::series(300);
    let pattern = BarsPattern::capture(&candles, 200, 236, at(255, 232.0)).expect("a pattern");
    vec![
        (
            "long-position",
            build(
                Tool::LongPosition,
                &[at(250, 235.0), at(278, 262.0), at(278, 222.0)],
            ),
        ),
        (
            "short-position",
            build(
                Tool::ShortPosition,
                &[at(250, 245.0), at(278, 215.0), at(278, 258.0)],
            ),
        ),
        (
            "position-forecast",
            build(Tool::PositionForecast, &[at(252, 230.0), at(284, 262.0)]),
        ),
        (
            "bars-pattern",
            Drawing::from_geometry(
                1,
                Geometry::Bars(pattern),
                Tool::BarsPattern.default_style(),
            )
            .expect("a drawing"),
        ),
        (
            "ghost-feed",
            build(Tool::GhostFeed, &[at(299, 250.0), at(318, 268.0)]),
        ),
        (
            "sector",
            build(
                Tool::Sector,
                &[at(236, 212.0), at(262, 212.0), at(256, 250.0)],
            ),
        ),
        (
            "anchored-vwap",
            build(Tool::AnchoredVwap, &[at(228, 230.0)]),
        ),
        (
            "fixed-range-volume-profile",
            build(
                Tool::FixedRangeVolumeProfile,
                &[at(225, 230.0), at(272, 230.0)],
            ),
        ),
        ("volume-profile-of-thin-rows", {
            let tool = Tool::FixedRangeVolumeProfile;
            let mut style = tool.default_style();
            style.profile.rows = 500;
            style.profile.down = style.profile.up;
            Drawing::build(tool, 1, &[at(225, 230.0), at(272, 230.0)], style).expect("builds")
        }),
        (
            "anchored-volume-profile",
            build(Tool::AnchoredVolumeProfile, &[at(246, 230.0)]),
        ),
        (
            "price-range",
            build(Tool::PriceRange, &[at(250, 222.0), at(262, 246.0)]),
        ),
        (
            "date-range",
            build(Tool::DateRange, &[at(240, 230.0), at(272, 230.0)]),
        ),
        (
            "date-and-price-range",
            build(Tool::DateAndPriceRange, &[at(240, 226.0), at(268, 252.0)]),
        ),
    ]
}

/// The forecasting, volume and measurement tools on a chart, written as PNGs for a person to look
/// at. Run by hand: `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib gallery_of_the_forecast -- --ignored`.
#[test]
#[ignore = "writes images for a person to look at"]
fn gallery_of_the_forecast_volume_and_measurement_tools() {
    use crate::ui::theme::{self, AppTheme};
    let Some(dir) = std::env::var_os("DEGENVIEW_GALLERY_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    for light in [false, true] {
        theme::apply(
            &egui::Context::default(),
            if light {
                AppTheme::Light
            } else {
                AppTheme::Dark
            },
        );
        for (name, drawing) in forecast_drawings() {
            if light
                && !["long-position", "fixed-range-volume-profile", "price-range"].contains(&name)
            {
                continue;
            }
            let mut harness = Harness::new(ChartCanvas::default());
            harness.drawings = vec![drawing];
            settled(&mut harness);
            let size = harness.card.snapshot_size();
            let dimensions =
                SnapshotDimensions::fit(size.x, size.y, SnapshotScale::X2).expect("a size");
            let scene = harness
                .card
                .snapshot_scene(&input(&harness, false), dimensions, Color32::BLACK)
                .expect("a scene");
            let image = crate::service::snapshot::raster::rasterize(&scene).expect("drawn");
            let png = crate::service::snapshot::export::encode_png(&image).expect("encoded");
            let suffix = if light { "-light" } else { "" };
            std::fs::write(dir.join(format!("forecast-{name}{suffix}.png")), png).expect("written");
        }
    }
    theme::apply(&egui::Context::default(), AppTheme::Dark);
}

/// The text and note tools on a chart, written as PNGs for a person to look at.
/// Run by hand: `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib gallery -- --ignored`.
#[test]
#[ignore = "writes images for a person to look at"]
fn gallery_of_the_text_and_note_tools() {
    use crate::model::{Anchor, DrawingStyle};
    use crate::ui::theme::{self, AppTheme};
    let Some(dir) = std::env::var_os("DEGENVIEW_GALLERY_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let at = |bar: i64, price: f64| Anchor {
        time_ms: bar * HOUR,
        price,
    };
    let make = |tool: Tool, id: u64, anchor: Anchor, text: &str, tweak: fn(&mut DrawingStyle)| {
        let mut style = tool.default_style();
        tweak(&mut style);
        let mut drawing = Drawing::build(tool, id, &[anchor], style).expect("builds");
        drawing.set_text(text);
        drawing
    };
    let plain: fn(&mut DrawingStyle) = |_| {};
    let sets: Vec<(&str, Vec<Drawing>, Vec<u64>)> = vec![
        (
            "notes-1",
            vec![
                make(Tool::Text, 1, at(222, 258.0), "Breakout above 250", plain),
                make(Tool::Comment, 2, at(262, 244.0), "Retest", plain),
                make(Tool::PriceLabel, 3, at(252, 206.0), "", plain),
                make(Tool::FlagMark, 4, at(276, 236.0), "", plain),
                make(
                    Tool::Pin,
                    5,
                    at(236, 214.0),
                    "Earnings gap: watch the close above the prior high",
                    plain,
                ),
            ],
            vec![5],
        ),
        (
            "notes-2",
            vec![
                make(
                    Tool::Text,
                    1,
                    at(224, 262.0),
                    "A boxed note that wraps its long text inside a fixed width",
                    |style| {
                        style.fill.enabled = true;
                        style.border.enabled = true;
                        style.wrap = true;
                        style.box_width = 150.0;
                        style.text.bold = true;
                    },
                ),
                make(Tool::Comment, 2, at(262, 244.0), "Two\nlines", plain),
                make(Tool::Pin, 3, at(240, 218.0), "closed pin", plain),
                make(Tool::Pin, 4, at(268, 222.0), "open pin", plain),
            ],
            vec![4],
        ),
    ];
    for light in [false, true] {
        theme::apply(
            &egui::Context::default(),
            if light {
                AppTheme::Light
            } else {
                AppTheme::Dark
            },
        );
        for (name, drawings, open) in &sets {
            let mut harness = Harness::new(ChartCanvas::default());
            harness.drawings = drawings.clone();
            settled(&mut harness);
            let size = harness.card.snapshot_size();
            let dimensions =
                SnapshotDimensions::fit(size.x, size.y, SnapshotScale::X2).expect("a size");
            let mut snapshot = input(&harness, false);
            snapshot.open_notes = open;
            let scene = harness
                .card
                .snapshot_scene(&snapshot, dimensions, Color32::BLACK)
                .expect("a scene");
            let image = crate::service::snapshot::raster::rasterize(&scene).expect("drawn");
            let png = crate::service::snapshot::export::encode_png(&image).expect("encoded");
            let suffix = if light { "-light" } else { "" };
            std::fs::write(dir.join(format!("{name}{suffix}.png")), png).expect("written");
        }
    }
    theme::apply(&egui::Context::default(), AppTheme::Dark);
}

/// The notes with a leader or a tail, and the signposts, on a chart.
#[test]
#[ignore = "writes images for a person to look at"]
fn gallery_of_the_two_point_notes() {
    use crate::model::drawings::style::Emoji;
    use crate::model::{Anchor, DrawingStyle};
    use crate::ui::theme::{self, AppTheme};
    let Some(dir) = std::env::var_os("DEGENVIEW_GALLERY_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let at = |bar: i64, price: f64| Anchor {
        time_ms: bar * HOUR,
        price,
    };
    let make =
        |tool: Tool, id: u64, anchors: [Anchor; 2], text: &str, tweak: fn(&mut DrawingStyle)| {
            let mut style = tool.default_style();
            tweak(&mut style);
            let mut drawing = Drawing::build(tool, id, &anchors, style).expect("builds");
            drawing.set_text(text);
            drawing
        };
    let plain: fn(&mut DrawingStyle) = |_| {};
    let sets: Vec<(&str, Vec<Drawing>)> = vec![
        (
            "notes-3",
            vec![
                make(
                    Tool::Note,
                    1,
                    [at(236, 226.0), at(250, 258.0)],
                    "Note on a level",
                    plain,
                ),
                make(
                    Tool::PriceNote,
                    2,
                    [at(262, 244.0), at(272, 210.0)],
                    "",
                    plain,
                ),
                make(
                    Tool::PriceNote,
                    3,
                    [at(226, 204.0), at(240, 192.0)],
                    "support",
                    plain,
                ),
                make(
                    Tool::Callout,
                    4,
                    [at(280, 238.0), at(268, 262.0)],
                    "Callout",
                    plain,
                ),
            ],
        ),
        (
            "notes-4",
            vec![
                make(
                    Tool::Signpost,
                    1,
                    [at(240, 222.0), at(240, 252.0)],
                    "Earnings",
                    plain,
                ),
                make(
                    Tool::Signpost,
                    2,
                    [at(262, 250.0), at(262, 214.0)],
                    "FOMC",
                    |style| {
                        style.emoji_shown = true;
                        style.emoji = Emoji::Crown;
                    },
                ),
                make(
                    Tool::Signpost,
                    3,
                    [at(280, 240.0), at(280, 266.0)],
                    "Halving",
                    |style| {
                        style.emoji_shown = true;
                        style.emoji = Emoji::Skull;
                        style.emoji_fill = [242, 54, 69, 255];
                        style.fill.color = [242, 54, 69, 255];
                    },
                ),
            ],
        ),
    ];
    for light in [false, true] {
        theme::apply(
            &egui::Context::default(),
            if light {
                AppTheme::Light
            } else {
                AppTheme::Dark
            },
        );
        for (name, drawings) in &sets {
            let mut harness = Harness::new(ChartCanvas::default());
            harness.drawings = drawings.clone();
            settled(&mut harness);
            let size = harness.card.snapshot_size();
            let dimensions =
                SnapshotDimensions::fit(size.x, size.y, SnapshotScale::X2).expect("a size");
            let scene = harness
                .card
                .snapshot_scene(&input(&harness, false), dimensions, Color32::BLACK)
                .expect("a scene");
            let image = crate::service::snapshot::raster::rasterize(&scene).expect("drawn");
            let png = crate::service::snapshot::export::encode_png(&image).expect("encoded");
            let suffix = if light { "-light" } else { "" };
            std::fs::write(dir.join(format!("{name}{suffix}.png")), png).expect("written");
        }
    }
    theme::apply(&egui::Context::default(), AppTheme::Dark);
}

/// Tables on a chart, written as PNGs for a person to look at.
#[test]
#[ignore = "writes images for a person to look at"]
fn gallery_of_the_table() {
    use crate::model::annotation::table::ScreenAnchor;
    use crate::model::{Anchor, DrawingStyle, Geometry};
    use crate::ui::theme::{self, AppTheme};
    let Some(dir) = std::env::var_os("DEGENVIEW_GALLERY_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let at = |bar: i64, price: f64| Anchor {
        time_ms: bar * HOUR,
        price,
    };
    let table = |id: u64, anchor: Anchor, cells: &[&str], tweak: fn(&mut DrawingStyle)| {
        let mut style = Tool::Table.default_style();
        tweak(&mut style);
        let mut drawing = Drawing::build(Tool::Table, id, &[anchor], style).expect("builds");
        for (index, text) in cells.iter().enumerate() {
            drawing.set_table_cell(index / 3, index % 3, text);
        }
        drawing
    };
    let plain: fn(&mut DrawingStyle) = |_| {};
    let mut pinned = table(
        2,
        at(250, 200.0),
        &["Pinned", "to the", "screen"],
        |style| {
            style.text.bold = true;
            style.text.align = crate::model::drawings::style::HorizontalAlign::Center;
        },
    );
    if let Some(Geometry::Table(data)) = pinned.geometry_mut() {
        data.screen = Some(ScreenAnchor { x: 0.62, y: 0.08 });
    }
    let sets: Vec<(&str, Vec<Drawing>)> = vec![
        (
            "table-1",
            vec![
                table(
                    1,
                    at(224, 262.0),
                    &[
                        "Level",
                        "Price",
                        "Note",
                        "Entry",
                        "238.50",
                        "Break of range",
                        "Stop",
                        "226.00",
                        "A longer note that has to wrap inside its narrow column and make the row taller",
                    ],
                    plain,
                ),
                pinned,
            ],
        ),
        (
            "table-2",
            vec![table(
                1,
                at(236, 250.0),
                &["", "", "", "", "no border", "", "", "", ""],
                |style| {
                    style.border.enabled = false;
                    style.fill.enabled = false;
                },
            )],
        ),
    ];
    for light in [false, true] {
        theme::apply(
            &egui::Context::default(),
            if light {
                AppTheme::Light
            } else {
                AppTheme::Dark
            },
        );
        for (name, drawings) in &sets {
            let mut harness = Harness::new(ChartCanvas::default());
            harness.drawings = drawings.clone();
            settled(&mut harness);
            let size = harness.card.snapshot_size();
            let dimensions =
                SnapshotDimensions::fit(size.x, size.y, SnapshotScale::X2).expect("a size");
            let scene = harness
                .card
                .snapshot_scene(&input(&harness, false), dimensions, Color32::BLACK)
                .expect("a scene");
            let image = crate::service::snapshot::raster::rasterize(&scene).expect("drawn");
            let png = crate::service::snapshot::export::encode_png(&image).expect("encoded");
            let suffix = if light { "-light" } else { "" };
            std::fs::write(dir.join(format!("{name}{suffix}.png")), png).expect("written");
        }
    }
    theme::apply(&egui::Context::default(), AppTheme::Dark);
}

/// Pictures on a chart, written as PNGs for a person to look at: one loaded, one faded, one that
/// is not in the store (a placeholder).
#[test]
#[ignore = "writes images for a person to look at"]
fn gallery_of_the_image() {
    use crate::model::annotation::image_content::{Content, ImageContent};
    use crate::model::{Anchor, Geometry};
    use crate::ui::theme::{self, AppTheme};
    use std::collections::HashMap;
    use std::sync::Arc;
    let Some(dir) = std::env::var_os("DEGENVIEW_GALLERY_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let at = |bar: i64, price: f64| Anchor {
        time_ms: bar * HOUR,
        price,
    };
    let picture = |asset: &str, name: &str| {
        Content::Image(ImageContent::new(asset.repeat(64), name, [160, 100]))
    };
    let image = |id: u64, at: Anchor, content: &Content| {
        Drawing::build_with(Tool::Image, id, &[at], Tool::Image.default_style(), content)
            .expect("builds")
    };
    let loaded = image(1, at(205, 275.0), &picture("a", "gradient.png"));
    let mut faded = image(2, at(232, 262.0), &picture("a", "gradient.png"));
    if let Some(Geometry::Image(data)) = faded.geometry_mut() {
        data.opacity = 0.35;
    }
    let missing = image(3, at(215, 235.0), &picture("b", "still-syncing.png"));
    let gradient = egui::ColorImage::from_rgba_unmultiplied(
        [160, 100],
        &(0..160 * 100)
            .flat_map(|index| {
                let (x, y) = (index % 160, index / 160);
                [(x * 255 / 159) as u8, (y * 255 / 99) as u8, 180, 255]
            })
            .collect::<Vec<u8>>(),
    );
    let images: HashMap<String, Arc<egui::ColorImage>> =
        HashMap::from([("a".repeat(64), Arc::new(gradient))]);
    for light in [false, true] {
        theme::apply(
            &egui::Context::default(),
            if light {
                AppTheme::Light
            } else {
                AppTheme::Dark
            },
        );
        let mut harness = Harness::new(ChartCanvas::default());
        harness.drawings = vec![loaded.clone(), faded.clone(), missing.clone()];
        settled(&mut harness);
        let size = harness.card.snapshot_size();
        let dimensions =
            SnapshotDimensions::fit(size.x, size.y, SnapshotScale::X2).expect("a size");
        let mut snapshot = input(&harness, false);
        snapshot.images = Some(&images);
        let scene = harness
            .card
            .snapshot_scene(&snapshot, dimensions, Color32::BLACK)
            .expect("a scene");
        let image = crate::service::snapshot::raster::rasterize(&scene).expect("drawn");
        let png = crate::service::snapshot::export::encode_png(&image).expect("encoded");
        let suffix = if light { "-light" } else { "" };
        std::fs::write(dir.join(format!("image-1{suffix}.png")), png).expect("written");
    }
    theme::apply(&egui::Context::default(), AppTheme::Dark);
}

/// Post cards on a chart, written as PNGs for a person to look at: a bare link, a card with a
/// fetched preview, one with a long preview, and a small one that has to cut its words.
#[test]
#[ignore = "writes images for a person to look at"]
fn gallery_of_the_cards() {
    use crate::model::Anchor;
    use crate::model::annotation::image_content::Content;
    use crate::model::annotation::link_card::{Link, LinkCard, LinkMeta};
    use crate::ui::theme::{self, AppTheme};
    let Some(dir) = std::env::var_os("DEGENVIEW_GALLERY_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let at = |bar: i64, price: f64| Anchor {
        time_ms: bar * HOUR,
        price,
    };
    let card = |tool: Tool, id: u64, anchor: Anchor, link: &str, meta: Option<LinkMeta>, size| {
        let mut card = LinkCard::new(Link::parse(link).expect("a link"));
        card.meta = meta;
        if let Some(size) = size {
            card.size = size;
        }
        Drawing::build_with(
            tool,
            id,
            &[anchor],
            tool.default_style(),
            &Content::Link(card),
        )
        .expect("builds")
    };
    let picture = "c".repeat(64);
    let post_meta = LinkMeta {
        title: "Developers".into(),
        avatar: Some(picture.clone()),
        author: "@XDevelopers".into(),
        excerpt: "Fish & chips for everyone: the range held three times, and the third retest was the one to buy. Stops under the low.".into(),
        fetched_at_ms: 1,
    };
    let long_meta = LinkMeta {
        title: "BTC range break: what to watch next".into(),
        author: "@degenview".into(),
        excerpt: "Price reclaimed the range high on rising volume. A retest of that level would confirm the move.".into(),
        fetched_at_ms: 1,
        avatar: Some(picture.clone()),
    };
    let bare = card(
        Tool::Post,
        1,
        at(186, 276.0),
        "https://x.com/degenview/status/1750000000000000000",
        None,
        Some([260.0, 110.0]),
    );
    let fetched = card(
        Tool::Post,
        2,
        at(240, 276.0),
        "https://x.com/XDevelopers/status/1750000000000000001",
        Some(post_meta),
        Some([320.0, 150.0]),
    );
    let long = card(
        Tool::Post,
        3,
        at(196, 226.0),
        "https://x.com/degenview/status/1750000000000000002",
        Some(long_meta),
        Some([300.0, 130.0]),
    );
    let small = card(
        Tool::Post,
        4,
        at(262, 226.0),
        "https://x.com/i/status/1750000000000000003",
        None,
        Some([180.0, 96.0]),
    );
    for light in [false, true] {
        theme::apply(
            &egui::Context::default(),
            if light {
                AppTheme::Light
            } else {
                AppTheme::Dark
            },
        );
        let mut harness = Harness::new(ChartCanvas::default());
        harness.drawings = vec![bare.clone(), fetched.clone(), long.clone(), small.clone()];
        settled(&mut harness);
        let size = harness.card.snapshot_size();
        let dimensions =
            SnapshotDimensions::fit(size.x, size.y, SnapshotScale::X2).expect("a size");
        let mut snapshot = input(&harness, false);
        let pictures = std::collections::HashMap::from([(
            picture.clone(),
            std::sync::Arc::new(egui::ColorImage::from_rgba_unmultiplied(
                [48, 48],
                &(0..48 * 48)
                    .flat_map(|index| {
                        let (x, y) = (index % 48, index / 48);
                        [(x * 5) as u8, 90, (y * 5) as u8, 255]
                    })
                    .collect::<Vec<u8>>(),
            )),
        )]);
        snapshot.images = Some(&pictures);
        let scene = harness
            .card
            .snapshot_scene(&snapshot, dimensions, Color32::BLACK)
            .expect("a scene");
        let image = crate::service::snapshot::raster::rasterize(&scene).expect("drawn");
        let png = crate::service::snapshot::export::encode_png(&image).expect("encoded");
        let suffix = if light { "-light" } else { "" };
        std::fs::write(dir.join(format!("cards-1{suffix}.png")), png).expect("written");
    }
    theme::apply(&egui::Context::default(), AppTheme::Dark);
}

#[test]
fn a_snapshot_never_holds_what_the_demonstration_cursor_marked() {
    use crate::model::CursorMode;
    use crate::model::cursor::demo::MarkShape;
    let mut harness = Harness::new(ChartCanvas::default());
    let rect = Rect::from_min_size(Pos2::ZERO, SIZE);
    let words = |harness: &Harness| {
        snapshot_shapes(harness, rect, false)
            .iter()
            .map(|clipped| describe(&clipped.shape))
            .collect::<Vec<_>>()
    };
    let before = words(&harness);
    harness.card.set_cursor_mode(CursorMode::Demonstration);
    let at = crate::model::Anchor {
        time_ms: harness.candles[150].open_time,
        price: 120.0,
    };
    harness.card.demo.begin(at, 0.0);
    harness
        .card
        .demo
        .extend(crate::model::Anchor { price: 130.0, ..at });
    harness.card.demo.dot(at, 0.0);
    assert!(
        harness
            .card
            .demo
            .marks()
            .iter()
            .any(|mark| matches!(mark.shape, MarkShape::Stroke(_))),
        "the marks are there"
    );
    assert_eq!(
        words(&harness),
        before,
        "and the snapshot does not know them"
    );
}

// MARK: A script on a real market

/// A script run over candles read from a file, written as a PNG: what the chart draws for it, to
/// put beside the same script on another charting platform.
///
/// `DEGENVIEW_GALLERY_DIR=<dir> DEGENVIEW_SCRIPT=<file.pine> DEGENVIEW_CANDLES=<file.csv> cargo test
/// --lib gallery_of_a_script -- --ignored`, with `DEGENVIEW_VISIBLE=<bars>` to set how many bars
/// are on screen. The candles are `open_time_ms,open,high,low,close,volume` lines, oldest first.
#[test]
#[ignore = "writes an image for a person to look at"]
fn gallery_of_a_script() {
    let (Some(dir), Some(script), Some(candles)) = (
        std::env::var_os("DEGENVIEW_GALLERY_DIR"),
        std::env::var_os("DEGENVIEW_SCRIPT"),
        std::env::var_os("DEGENVIEW_CANDLES"),
    ) else {
        return;
    };
    let source = std::fs::read_to_string(script).expect("the script");
    let rows = std::fs::read_to_string(candles).expect("the candles");
    let times: Vec<i64> = rows
        .lines()
        .filter_map(|line| line.split(',').next()?.trim().parse().ok())
        .take(2)
        .collect();
    assert!(times.len() == 2, "the candles need at least two rows");
    let step = times[1] - times[0];
    assert!(
        step > 0 && step % 60_000 == 0,
        "the candles must be a whole number of minutes apart, oldest first"
    );
    let bars: Vec<Kline> = rows
        .lines()
        .filter_map(|line| {
            let v: Vec<f64> = line
                .split(',')
                .filter_map(|v| v.trim().parse().ok())
                .collect();
            let [time, open, high, low, close, volume] = v[..] else {
                return None;
            };
            Some(Kline {
                open_time: time as i64,
                close_time: time as i64 + step - 1,
                open,
                high,
                low,
                close,
                volume,
            })
        })
        .collect();
    assert!(!bars.is_empty(), "candles were read");
    let mut harness = Harness::new(ChartCanvas::default());
    harness.candles = bars;
    harness
        .card
        .set_timeframe(Timeframe::parse(&format!("{}m", step / 60_000)).expect("a timeframe"));
    if let Some(count) = std::env::var("DEGENVIEW_VISIBLE")
        .ok()
        .and_then(|count| count.parse().ok())
    {
        harness.card.set_visible_candles(count);
    }
    let id = harness.card.add_pine_instance(None, "Script", &source);
    // A real script over thousands of bars takes far longer than the card tests' few seconds.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(600);
    while harness.card.pine_status(id).is_none() {
        assert!(
            std::time::Instant::now() < deadline,
            "the script never finished"
        );
        harness.frame();
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    if let Some(error) = harness.card.pine_status(id).and_then(|status| status.error) {
        panic!("the script failed: {error:?}");
    }
    settled(&mut harness);
    let image = crate::service::snapshot::raster::rasterize(&scene_of(&harness, SnapshotScale::X2))
        .expect("drawn");
    let png = crate::service::snapshot::export::encode_png(&image).expect("a PNG");
    std::fs::write(std::path::PathBuf::from(dir).join("script.png"), png).expect("written");
}

#[test]
fn a_forced_overlay_plot_is_listed_once_in_the_table() {
    for declaration in [
        "indicator(\"P\")",
        "indicator(\"H\", overlay = true, scale = scale.none)",
    ] {
        let mut harness = Harness::new(ChartCanvas::default());
        let id = harness.card.add_pine_instance(
            None,
            "S",
            &format!(
                "//@version=6
{declaration}
plot(1.0, \"own\")
plot(close, \"forced\", force_overlay = true)
"
            ),
        );
        wait_for_run(&mut harness, id);
        harness.card.table_wanted = true;
        settled(&mut harness);
        let feed = harness.card.table_feed.as_ref().expect("a table");
        let titles: Vec<&str> = feed
            .extras
            .iter()
            .map(|extra| extra.title.as_str())
            .collect();
        assert_eq!(titles, ["S: own", "S: forced"], "{declaration}");
    }
}

#[test]
fn label_tooltips_of_a_scale_none_overlay_are_where_the_labels_are_drawn() {
    // One label at a value of the script's own scale, one hanging off its candle.
    for (what, label) in [
        (
            "on its own scale",
            "label.new(bar_index - 20, 50.0, \"mark\", tooltip = \"the tip\")",
        ),
        (
            "over its bar",
            "label.new(bar_index - 20, na, \"mark\", yloc = yloc.abovebar, tooltip = \"the tip\")",
        ),
    ] {
        let mut harness = Harness::new(ChartCanvas::default());
        let source = format!(
            "//@version=6
indicator(\"Tips\", overlay = true, scale = scale.none)
plot(50 + 40 * math.sin(bar_index / 5.0))
if barstate.islast
    {label}
"
        );
        let id = harness.card.add_pine_instance(None, "Tips", &source);
        wait_for_run(&mut harness, id);
        harness.ctx.all_styles_mut(|style| {
            style.interaction.tooltip_delay = 0.0;
            style.interaction.show_tooltips_only_when_still = false;
        });
        settled(&mut harness);
        let (shapes, rect) = settled(&mut harness);
        let at = super::canvas_tests::gather(&shapes)
            .texts
            .iter()
            .find(|(_, text, _)| text == "mark")
            .map(|(pos, ..)| *pos)
            .unwrap_or_else(|| panic!("{what}: the label is drawn"));
        assert!(rect.contains(at), "{what}: {at:?} in {rect:?}");
        let shows_tip = |harness: &mut Harness, at: Pos2| {
            harness.pointer = Some(at);
            let mut last = harness.frame();
            for _ in 0..3 {
                last = harness.frame();
            }
            dumped(&last.0)
                .iter()
                .any(|shape| shape.contains("the tip"))
        };
        assert!(
            shows_tip(&mut harness, at),
            "{what}: over the label at {at:?}"
        );
        assert!(
            !shows_tip(&mut harness, at + eframe::egui::vec2(0.0, 90.0)),
            "{what}: away from it"
        );
    }
}
