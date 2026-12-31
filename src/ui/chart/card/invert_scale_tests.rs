//! An inverted price scale: prices grow downward. The map, what the margins and the pans do with
//! it, and that every chart type draws as its own mirror image.

use super::canvas_tests::series;
use super::*;
use crate::model::{ChartCanvas, IndicatorConfig};
use crate::ui::render_tests::{Screen, gallery_dir};
use eframe::egui::vec2;

fn plot() -> Rect {
    Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0))
}

fn view(card: &ChartCard, candles: &[Kline], inverted: bool) -> View {
    card.view_with(
        card.framing(),
        candles,
        (plot(), 0.0),
        (PriceScaleMode::Regular, inverted),
        ChartType::Candles,
    )
    .expect("a view")
}

#[test]
fn an_inverted_scale_is_the_upright_one_turned_over_and_hands_back_the_same_prices() {
    let upright = PriceScale::linear(80.0, 120.0, 10.0, 400.0);
    let inverted = PriceScale {
        inverted: true,
        ..upright.clone()
    };
    for price in [80.0, 95.5, 100.0, 120.0] {
        let (up, down) = (upright.y(price), inverted.y(price));
        assert!(
            (up + down - (2.0 * 10.0 + 400.0)).abs() < 1e-3,
            "{price}: {up} and {down} are mirror images in the scale's band"
        );
        assert!((inverted.price(down) - price).abs() < 1e-6, "{price}");
    }
    assert_eq!(inverted.y(80.0), 10.0, "the lowest price is at the top");
    assert_eq!(inverted.y(120.0), 410.0, "the highest is at the bottom");
    // A logarithm turns over the same way.
    let log = PriceScale {
        logarithmic: true,
        inverted: true,
        ..upright
    };
    assert!(log.y(81.0) < log.y(119.0));
    assert!((log.price(log.y(97.0)) - 97.0).abs() < 1e-6);
}

#[test]
fn an_inverted_view_keeps_its_margins_where_they_were_on_the_screen() {
    use crate::model::chart::canvas::ChartMargins;
    let mut card = ChartCard::default();
    card.appearance_mut().canvas.margins = ChartMargins {
        top: 20,
        bottom: 5,
        right: 0,
    };
    let candles = series(60);
    let shown = |bars: &[Kline]| {
        let high = bars.iter().map(|bar| bar.high).fold(f64::MIN, f64::max);
        let low = bars.iter().map(|bar| bar.low).fold(f64::MAX, f64::min);
        (low, high)
    };
    let (low, high) = shown(&candles);
    let upright = view(&card, &candles, false).scale;
    let inverted = view(&card, &candles, true).scale;
    let (top, bottom) = (plot().top(), plot().bottom());
    let height = bottom - top;
    // Upright: the highest price clears the top margin, the lowest the bottom one.
    assert!((upright.y(high) - (top + 0.20 * height)).abs() < 1.0);
    assert!((upright.y(low) - (bottom - 0.05 * height)).abs() < 1.0);
    // Inverted: the same two gaps on the screen, now with the lowest price at the top.
    assert!((inverted.y(low) - (top + 0.20 * height)).abs() < 1.0);
    assert!((inverted.y(high) - (bottom - 0.05 * height)).abs() < 1.0);
}

/// One frame of a card drawing `candles`, scale turned over or not.
fn frame(
    screen: &mut Screen,
    card: &mut ChartCard,
    candles: &[Kline],
    inverted: bool,
    indicators: &IndicatorConfig,
) -> egui::FullOutput {
    card.set_scale_inverted(inverted);
    screen.run(Vec::new(), |ui| {
        let mut drawing = DrawingFrame::new(&[], crate::model::Tool::Cursor, None, 1)
            .with_view(Timeframe::HOUR_1, false);
        let mut replay = ReplayChartFrame {
            selecting: false,
            active: false,
            picked_ms: None,
            picked_range: None,
        };
        card.body(
            ui,
            "BTCUSDT",
            candles,
            None,
            None,
            PriceScaleMode::Regular,
            DataSource::Binance,
            indicators,
            None,
            1,
            &mut drawing,
            &mut replay,
        );
    })
}

/// Pictures of every chart type, upright and inverted, to look at by hand:
/// `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib gallery_of_the_inverted -- --ignored`.
#[test]
#[ignore = "writes pictures; run by hand"]
fn gallery_of_the_inverted_scale() {
    if gallery_dir().is_none() {
        return;
    }
    let candles = series(120);
    for chart_type in ChartType::ALL {
        for inverted in [false, true] {
            let mut screen = Screen::new(vec2(520.0, 340.0));
            let mut card = ChartCard::default();
            card.set_timeframe(Timeframe::HOUR_1);
            card.set_chart_type(chart_type);
            let indicators = IndicatorConfig {
                show_volume: true,
                show_ema: true,
                show_bollinger: true,
                ..IndicatorConfig::default()
            };
            let mut last = frame(&mut screen, &mut card, &candles, inverted, &indicators);
            for _ in 0..4 {
                last = frame(&mut screen, &mut card, &candles, inverted, &indicators);
            }
            let name = format!(
                "invert-{chart_type:?}-{}",
                if inverted { "inverted" } else { "upright" }
            );
            screen.save(&name, last);
        }
    }
}

/// What a chart type draws of itself in the plot: every filled rectangle, vertical segment, dot and
/// corner of a path or mesh, with the grid's horizontal lines and every text left out (those
/// are not the series, and the axis rewrites its labels).
fn ink(shapes: &[egui::epaint::ClippedShape], plot: Rect, band_top: f32) -> Vec<(f32, f32)> {
    let drawn = super::canvas_tests::gather(shapes);
    // The legend's rows and the DegenView mark stand at the left edge, over the series.
    let inside = |at: Pos2| plot.contains(at) && at.y >= band_top && at.x > plot.left() + 30.0;
    // What reaches across most of the plot is the backdrop or a vertical grid line.
    let tall = 0.8 * plot.height();
    let mut points = Vec::new();
    for (rect, _) in &drawn.rects {
        if rect.width() > 0.0 && rect.height() > 0.0 && rect.height() < tall && inside(rect.min) {
            points.push((rect.min.y, rect.max.y));
        }
    }
    for (line, _) in &drawn.segments {
        if line[0].x == line[1].x && (line[0].y - line[1].y).abs() < tall && inside(line[0]) {
            points.push((line[0].y.min(line[1].y), line[0].y.max(line[1].y)));
        }
    }
    for (centre, _) in &drawn.circles {
        if inside(*centre) {
            points.push((centre.y, centre.y));
        }
    }
    for path in drawn.paths.iter().filter(|path| path.len() > 2) {
        for at in path.iter().filter(|at| inside(**at)) {
            points.push((at.y, at.y));
        }
    }
    points
}

#[test]
fn every_chart_type_draws_as_its_own_mirror_image_on_an_inverted_scale() {
    use super::canvas_tests::Harness;
    use crate::model::chart::canvas::ChartMargins;
    for chart_type in ChartType::ALL {
        let mut sides = Vec::new();
        for inverted in [false, true] {
            let mut harness = Harness::new(ChartCanvas::default());
            harness.candles = series(60);
            harness.card.appearance_mut().canvas.margins = ChartMargins {
                top: 10,
                bottom: 10,
                right: 0,
            };
            harness.card.set_chart_type(chart_type);
            harness.card.set_scale_inverted(inverted);
            // What the header covers, as in the workspace: the scale starts below it.
            harness.card.set_top_inset(40.0);
            let mut last = harness.frame();
            for _ in 0..3 {
                last = harness.frame();
            }
            let drawn = harness.card.drawn.clone().expect("a frame was drawn");
            let band_top = drawn.plot.top() + drawn.top_inset;
            let band_height = drawn.plot.height() - drawn.top_inset;
            // Anything that stands on the plot's own edge sits under the header when inverted.
            let anywhere = ink(&last.0, drawn.plot, drawn.plot.top());
            sides.push((
                ink(&last.0, drawn.plot, band_top),
                band_top,
                band_height,
                anywhere.len(),
            ));
        }
        let (upright, inverted) = (&sides[0], &sides[1]);
        let mirror = |y: f32| 2.0 * upright.1 + upright.2 - y;
        assert!(!upright.0.is_empty(), "{chart_type:?} drew nothing upright");
        // Columns and areas stand on an edge of the plot, and a baseline's level is a share of
        // its height, not of the scale's: only that they draw is compared for them.
        if matches!(
            chart_type,
            ChartType::Columns | ChartType::Area | ChartType::Baseline
        ) {
            assert!(inverted.3 > 0, "{chart_type:?} drew nothing inverted");
            continue;
        }
        assert_eq!(
            upright.0.len(),
            inverted.0.len(),
            "{chart_type:?}: a shape was lost or gained when the scale was turned over"
        );
        let extent = |points: &[(f32, f32)]| {
            let low = points.iter().map(|point| point.0).fold(f32::MAX, f32::min);
            let high = points.iter().map(|point| point.1).fold(f32::MIN, f32::max);
            (low, high)
        };
        let (up_low, up_high) = extent(&upright.0);
        let (down_low, down_high) = extent(&inverted.0);
        assert!(
            (mirror(up_high) - down_low).abs() < 2.5 && (mirror(up_low) - down_high).abs() < 2.5,
            "{chart_type:?}: {up_low}..{up_high} upright, {down_low}..{down_high} inverted"
        );
    }
}
