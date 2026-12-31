//! Comparison overlays on a chart drawn headlessly: where the lines go, what the tags and the
//! crosshair say, and that a replay, a hidden overlay or a price-based chart type shows nothing it
//! should not.

use super::canvas_tests::{HOUR, Harness, SIZE, axis_texts, series};
use super::*;
use crate::model::ChartCanvas;
use crate::model::chart::kind::{ChartType, PriceSource};
use crate::model::overlay::feed::{OverlayFeed, OverlayStatus};
use crate::model::overlay::{OverlayId, OverlayList, OverlayScale, ScaleChoice};
use degenview_market_core::InstrumentId;
use eframe::egui::epaint::{ClippedShape, PathShape};

/// The colour of the first overlay added.
const FIRST: Color32 = Color32::from_rgb(0x29, 0x62, 0xFF);

fn candle(open_time: i64, close: f64) -> Kline {
    Kline {
        open_time,
        close_time: open_time + HOUR - 1,
        open: close,
        high: close,
        low: close,
        close,
        volume: 1.0,
    }
}

/// An overlay market's candles on the same hours as the chart's `series`.
pub(super) fn market(count: usize, value: impl Fn(usize) -> f64) -> Vec<Kline> {
    (0..count)
        .map(|n| candle(n as i64 * HOUR, value(n)))
        .collect()
}

pub(super) fn feed(candles: Vec<Kline>) -> OverlayFeed {
    OverlayFeed {
        candles: Arc::new(candles),
        revision: 1,
        status: OverlayStatus::Ready,
    }
}

/// A chart comparing `markets` (each a symbol and its candles).
pub(super) fn harness(markets: &[(&str, Vec<Kline>)]) -> Harness {
    let mut harness = Harness::new(ChartCanvas::default());
    let main = InstrumentId::new(DataSource::Binance, "BTCUSDT");
    let mut list = OverlayList::new();
    let mut feeds = Vec::new();
    for (symbol, candles) in markets {
        list.add(&main, InstrumentId::new(DataSource::Binance, *symbol), None);
        feeds.push(feed(candles.clone()));
    }
    harness
        .card
        .set_overlays(list, feeds, 1, DataSource::Binance, "BTCUSDT");
    harness
}

fn paths_of(shape: &Shape, colour: Color32, out: &mut Vec<Vec<Pos2>>) {
    match shape {
        Shape::Path(PathShape { points, stroke, .. }) => {
            if stroke.color == egui::epaint::ColorMode::Solid(colour) {
                out.push(points.clone());
            }
        }
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| paths_of(shape, colour, out)),
        _ => {}
    }
}

/// Every polyline of `colour` the frame painted.
fn lines(shapes: &[ClippedShape], colour: Color32) -> Vec<Vec<Pos2>> {
    let mut out = Vec::new();
    for clipped in shapes {
        paths_of(&clipped.shape, colour, &mut out);
    }
    out
}

/// A few frames so layout settles, then the last one's shapes.
fn settle(harness: &mut Harness) -> Vec<ClippedShape> {
    let mut last = harness.frame().0;
    for _ in 0..3 {
        last = harness.frame().0;
    }
    last
}

fn plot_covers(points: &[Pos2]) -> (f32, f32) {
    let top = points.iter().map(|p| p.y).fold(f32::MAX, f32::min);
    let bottom = points.iter().map(|p| p.y).fold(f32::MIN, f32::max);
    (top, bottom)
}

#[test]
fn an_overlay_is_one_line_on_the_charts_bars() {
    let mut chart = harness(&[("ETHUSDT", market(300, |n| 4_000.0 + n as f64))]);
    let shapes = settle(&mut chart);
    let runs = lines(&shapes, FIRST);
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert!(runs[0].len() > 50);
    assert!(runs[0].windows(2).all(|pair| pair[1].x > pair[0].x));
    assert!(
        runs[0]
            .iter()
            .all(|p| p.x <= SIZE.x && p.y >= 0.0 && p.y <= SIZE.y)
    );
}

#[test]
fn a_bar_without_a_candle_breaks_the_line_and_is_not_bridged() {
    let mut candles = market(300, |n| 4_000.0 + n as f64);
    candles.retain(|c| !(285..290).contains(&(c.open_time / HOUR)));
    let mut chart = harness(&[("ETHUSDT", candles)]);
    let runs = lines(&settle(&mut chart), FIRST);
    assert_eq!(runs.len(), 2, "one gap, two runs");
    let gap = runs[1][0].x - runs[0].last().unwrap().x;
    let step = runs[0][1].x - runs[0][0].x;
    assert!(
        gap > step * 5.0,
        "the gap spans the missing bars: {gap} vs {step}"
    );
}

#[test]
fn a_hidden_overlay_draws_nothing_and_a_removed_one_neither() {
    let mut chart = harness(&[("ETHUSDT", market(300, |n| 10.0 + n as f64))]);
    let mut list = chart.card.overlay_list().clone();
    let id = list.as_slice()[0].id;
    list.set_visible(id, false);
    let feeds = vec![feed(market(300, |n| 10.0 + n as f64))];
    chart
        .card
        .set_overlays(list, feeds, 2, DataSource::Binance, "BTCUSDT");
    assert!(lines(&settle(&mut chart), FIRST).is_empty());
    chart.card.set_overlays(
        OverlayList::new(),
        Vec::new(),
        3,
        DataSource::Binance,
        "BTCUSDT",
    );
    assert!(lines(&settle(&mut chart), FIRST).is_empty());
}

#[test]
fn an_overlay_far_from_the_charts_price_is_still_on_the_plot_on_the_main_scale() {
    // BTC-like chart (~100..250 here), an overlay at 0.2: rebased, it starts where the chart does.
    let mut chart = harness(&[("DOGEUSDT", market(300, |n| 0.2 + n as f64 * 0.0005))]);
    let shapes = settle(&mut chart);
    let line = &lines(&shapes, FIRST)[0];
    let (top, bottom) = plot_covers(line);
    assert!(top >= 0.0 && bottom <= SIZE.y, "{top}..{bottom}");
    assert!(line.len() > 50);
}

#[test]
fn on_an_own_scale_the_line_fills_the_plot_whatever_its_magnitude() {
    let mut chart = harness(&[("DOGEUSDT", market(300, |n| 0.2 + n as f64 * 0.0005))]);
    let mut list = chart.card.overlay_list().clone();
    let id = list.as_slice()[0].id;
    assert!(list.set_scale(id, ScaleChoice::Own));
    chart.card.set_overlays(
        list,
        vec![feed(market(300, |n| 0.2 + n as f64 * 0.0005))],
        2,
        DataSource::Binance,
        "BTCUSDT",
    );
    let shapes = settle(&mut chart);
    let line = &lines(&shapes, FIRST)[0];
    let (top, bottom) = plot_covers(line);
    assert!(bottom - top > SIZE.y * 0.5, "{top}..{bottom}");
    assert!(top >= 0.0 && bottom <= SIZE.y);
}

#[test]
fn a_rebased_overlay_reads_as_its_own_percent_change_on_the_percent_axis() {
    // The overlay doubles over the view: its tag reads +100% whatever the chart's price is.
    let candles = market(300, |n| if n == 299 { 20.0 } else { 10.0 });
    let mut chart = harness(&[("ETHUSDT", candles)]);
    chart.scale_mode = PriceScaleMode::Percent;
    let (drawn, _) = chart.draw();
    let texts = axis_texts(&drawn);
    assert!(texts.iter().any(|t| t.contains("+100")), "{texts:?}");
}

#[test]
fn nothing_after_the_replay_cursor_reaches_the_lines_the_range_or_the_tags() {
    let mut future = market(300, |n| 50.0 + n as f64 * 0.01);
    for candle in future.iter_mut().skip(150) {
        candle.close = 5.0e6;
        candle.open = 5.0e6;
        candle.high = 5.0e6;
        candle.low = 5.0e6;
    }
    let mut chart = harness(&[("ETHUSDT", future)]);
    chart.candles = series(150);
    let shapes = settle(&mut chart);
    let line = &lines(&shapes, FIRST)[0];
    let (top, bottom) = plot_covers(line);
    // Were the 5e6 candles read, the range would explode and the line would be a flat sliver.
    assert!(bottom - top > 5.0, "{top}..{bottom}");
    let (drawn, _) = chart.draw();
    assert!(
        axis_texts(&drawn)
            .iter()
            .all(|t| !t.contains("5000000") && !t.contains("5,000,000")),
        "{:?}",
        axis_texts(&drawn)
    );
}

#[test]
fn price_based_chart_types_have_no_shared_time_axis_and_show_no_overlay() {
    let mut chart = harness(&[("ETHUSDT", market(300, |n| 10.0 + n as f64))]);
    chart.card.appearance_mut().style.chart_type = ChartType::Renko;
    let shapes = settle(&mut chart);
    assert!(lines(&shapes, FIRST).is_empty());
}

#[test]
fn the_overlay_of_the_charts_own_market_is_kept_but_not_drawn() {
    let mut chart = harness(&[("ETHUSDT", market(300, |n| 10.0 + n as f64))]);
    let list = chart.card.overlay_list().clone();
    let mut blocked = feed(market(300, |n| 10.0 + n as f64));
    blocked.status = OverlayStatus::Blocked("Same market as the chart".into());
    chart
        .card
        .set_overlays(list, vec![blocked], 2, DataSource::Binance, "ETHUSDT");
    assert!(lines(&settle(&mut chart), FIRST).is_empty());
    assert_eq!(chart.card.overlay_list().len(), 1);
}

#[test]
fn the_crosshair_names_every_overlay_and_says_so_where_a_market_has_no_candle() {
    let mut sparse = market(300, |n| 7.0 + n as f64);
    sparse.retain(|c| c.open_time / HOUR < 200);
    let mut chart = harness(&[
        ("ETHUSDT", market(300, |n| 4_000.0 + n as f64)),
        ("SOLUSDT", sparse),
    ]);
    // Over the newest bars: ETH has candles there, SOL does not.
    chart.crosshair = Some(crosshair_at(&chart, 0.85));
    let (drawn, _) = chart.draw();
    let texts: Vec<_> = drawn
        .texts
        .iter()
        .map(|(_, text, _)| text.as_str())
        .collect();
    assert!(texts.contains(&"ETHUSDT"), "{texts:?}");
    assert!(texts.contains(&"SOLUSDT"), "{texts:?}");
    assert!(
        texts.contains(&"—"),
        "a bar without a candle says so: {texts:?}"
    );
    assert!(
        texts
            .iter()
            .any(|t| t.starts_with("4,2") || t.starts_with("4,1")),
        "{texts:?}"
    );
}

fn crosshair_at(_chart: &Harness, x_fraction: f64) -> CrosshairInfo {
    CrosshairInfo {
        frozen: false,
        x_fraction,
        time: None,
        level: Some(HoverLevel::Price(120.0)),
        owner_id: 1,
    }
}

/// Seconds between two frames while the pointer rests, so a tooltip's delay passes in a few.
const TICK: f64 = 0.2;

/// One frame of a chart in a workspace: what `workspace/grid/mod.rs` does with the chart's answer. A
/// pointer on the card freezes the crosshair where it was; a pointer the plot sees moves it; and
/// with neither the crosshair is gone. Returns the texts the frame drew and what the chart reported.
fn grid_frame(chart: &mut Harness) -> (Vec<String>, ChartPointer) {
    let (shapes, pointer) = chart.frame();
    let texts = super::canvas_tests::gather(&shapes)
        .texts
        .into_iter()
        .map(|(_, text, _)| text)
        .collect();
    let mut next = None;
    if pointer.on_control {
        next = chart.crosshair.map(|crosshair| CrosshairInfo {
            frozen: true,
            ..crosshair
        });
    }
    if let Some(x_fraction) = pointer.hover_x_fraction {
        next = Some(CrosshairInfo {
            frozen: false,
            owner_id: 1,
            x_fraction,
            time: pointer.hover_time,
            level: pointer.hover_level,
        });
    }
    chart.crosshair = next;
    (texts, pointer)
}

/// A chart with the pointer resting on its plot, so the card is up, and the card's rectangle.
fn chart_with_card_at_rest() -> (Harness, Rect) {
    let mut chart = harness(&[("ETHUSDT", market(300, |n| 4_000.0 + n as f64))]);
    chart.pointer = Some(Pos2::new(400.0, 300.0));
    for _ in 0..4 {
        grid_frame(&mut chart);
    }
    let rect = overlay_card::card_rect(&chart.ctx, 1).expect("the card is up");
    (chart, rect)
}

#[test]
fn a_picks_tag_stands_under_the_card_of_compared_markets() {
    let mut chart = harness(&[
        ("ETHUSDT", market(300, |n| 4_000.0 + n as f64)),
        ("SOLUSDT", market(300, |n| 200.0 + n as f64)),
    ]);
    chart.picking = true;
    chart.pointer = Some(Pos2::new(60.0, 400.0));
    for _ in 0..4 {
        grid_frame(&mut chart);
    }
    let card = overlay_card::card_rect(&chart.ctx, 1).expect("the card is up");
    let (shapes, _) = chart.frame();
    let tag = shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            Shape::Text(text) if text.galley.text().starts_with("Start here") => {
                Some(Rect::from_min_size(text.pos, text.galley.size()))
            }
            _ => None,
        })
        .expect("the tag is painted");
    assert!(tag.top() > card.bottom(), "{tag:?} over {card:?}");
}

/// Puts the pointer at `at` and runs frames: the card must be there in every one, and the chart's
/// answer for "the pointer is on the card" must be the same from the third frame on.
fn assert_steady_at(chart: &mut Harness, at: Pos2, what: &str) {
    chart.pointer = Some(at);
    // Long enough for the tooltips to come up, which must not disturb the card either.
    let frames: Vec<(bool, bool)> = (0..12)
        .map(|_| {
            chart.clock += TICK;
            let (texts, pointer) = grid_frame(chart);
            let named = texts.iter().any(|text| text == "ETHUSDT");
            (named, pointer.on_control)
        })
        .collect();
    assert!(
        frames.iter().all(|(named, _)| *named),
        "{what}: the card went away in some frame; (named, on card) per frame: {frames:?}"
    );
    assert!(
        frames[2..].windows(2).all(|pair| pair[0].1 == pair[1].1),
        "{what}: the card flips between on and off; (named, on card) per frame: {frames:?}"
    );
}

#[test]
fn a_pointer_on_the_card_keeps_it_up_and_steady() {
    let (mut chart, rect) = chart_with_card_at_rest();
    assert_steady_at(&mut chart, rect.center(), "inside the card");
    let (_, pointer) = grid_frame(&mut chart);
    assert!(pointer.on_control);
}

#[test]
fn a_pointer_just_outside_the_card_keeps_it_up_and_steady() {
    // egui may give the pointer to a widget up to its interact radius away: the card must stay up,
    // and say the same about the pointer from frame to frame, in that margin too.
    for what in ["left of", "under", "right of", "just under"] {
        let (mut chart, rect) = chart_with_card_at_rest();
        let at = match what {
            "left of" => Pos2::new(rect.left() - 3.0, rect.center().y),
            "under" => Pos2::new(rect.center().x, rect.bottom() + 3.0),
            "right of" => Pos2::new(rect.right() + 3.0, rect.center().y),
            _ => Pos2::new(rect.center().x, rect.bottom() + 1.0),
        };
        assert_steady_at(&mut chart, at, what);
    }
}

#[test]
fn a_pointer_on_a_rows_buttons_keeps_the_card_up_and_steady() {
    let (mut chart, rest) = chart_with_card_at_rest();
    // On the card the buttons make room, so the card widens; the last button is at its right end.
    chart.pointer = Some(rest.center());
    for _ in 0..4 {
        grid_frame(&mut chart);
    }
    let wide = overlay_card::card_rect(&chart.ctx, 1).expect("the card is up");
    assert!(wide.width() > rest.width(), "{wide:?} vs {rest:?}");
    assert_steady_at(
        &mut chart,
        Pos2::new(wide.right() - 14.0, wide.center().y),
        "on the buttons",
    );
}

/// The texts of the tooltips a frame drew: the row's, or a button's.
fn tooltips(chart: &mut Harness) -> Vec<String> {
    chart.clock += TICK;
    let drawn = super::canvas_tests::gather(&chart.frame().0);
    drawn
        .texts
        .into_iter()
        .map(|(_, text, _)| text)
        .filter(|text| {
            text.contains("· Binance") || ["Hide", "Settings", "Remove"].contains(&text.as_str())
        })
        .collect()
}

#[test]
fn a_button_has_its_own_tooltip_even_after_the_rows_has_come_up() {
    let (mut chart, rest) = chart_with_card_at_rest();
    chart.pointer = Some(rest.center());
    let mut seen = Vec::new();
    for _ in 0..8 {
        seen = tooltips(&mut chart);
    }
    assert_eq!(seen, ["ETHUSDT · Binance"], "the row's tooltip is up");
    let wide = overlay_card::card_rect(&chart.ctx, 1).expect("the card is up");
    // The remove button, at the right end of the row.
    chart.pointer = Some(Pos2::new(wide.right() - 14.0, wide.center().y));
    for _ in 0..8 {
        seen = tooltips(&mut chart);
    }
    assert_eq!(
        seen,
        ["Remove"],
        "the button says what it does, not the row"
    );
}

#[test]
fn many_overlays_draw_and_the_readout_counts_the_rows_it_cannot_fit() {
    let markets: Vec<(String, Vec<Kline>)> = (0..60)
        .map(|n| {
            (
                format!("S{n}USDT"),
                market(300, move |i| 10.0 + n as f64 + i as f64 * 0.1),
            )
        })
        .collect();
    let refs: Vec<(&str, Vec<Kline>)> = markets
        .iter()
        .map(|(s, c)| (s.as_str(), c.clone()))
        .collect();
    let mut chart = harness(&refs);
    chart.crosshair = Some(crosshair_at(&chart, 0.5));
    let (drawn, _) = chart.draw();
    let more = drawn
        .texts
        .iter()
        .find(|(_, text, _)| text.ends_with("more") && text.starts_with('+'));
    assert!(more.is_some(), "a +N more row");
    assert_eq!(chart.card.overlay_list().len(), 60, "nothing was dropped");
}

#[test]
fn a_frozen_crosshair_keeps_the_ohlc_box_and_the_card_but_draws_no_lines_or_tags() {
    let mut chart = harness(&[("ETHUSDT", market(300, |n| 4_000.0 + n as f64))]);
    let live = crosshair_at(&chart, 0.5);
    chart.crosshair = Some(live);
    let (moving, _) = chart.draw();
    chart.crosshair = Some(CrosshairInfo {
        frozen: true,
        ..live
    });
    let (frozen, _) = chart.draw();
    let has = |drawn: &super::canvas_tests::Drawn, text: &str| {
        drawn.texts.iter().any(|(_, t, _)| t.starts_with(text))
    };
    for text in ["O ", "C ", "Vol ", "ETHUSDT"] {
        assert!(
            has(&moving, text) && has(&frozen, text),
            "{text} stays: {:?} / {:?}",
            moving.texts.iter().map(|t| t.1.clone()).collect::<Vec<_>>(),
            frozen.texts.iter().map(|t| t.1.clone()).collect::<Vec<_>>()
        );
    }
    assert!(
        frozen.segments.len() < moving.segments.len(),
        "the crosshair's lines are gone: {} vs {}",
        frozen.segments.len(),
        moving.segments.len()
    );
    assert!(
        frozen.texts.len() < moving.texts.len(),
        "so are the price and time tags: {} vs {}",
        frozen.texts.len(),
        moving.texts.len()
    );
}

#[test]
fn the_source_and_scale_are_per_overlay() {
    let mut chart = harness(&[
        ("ETHUSDT", market(300, |n| 4_000.0 + n as f64)),
        ("SOLUSDT", market(300, |n| 150.0 + n as f64)),
    ]);
    let mut list = chart.card.overlay_list().clone();
    let (a, b) = (list.as_slice()[0].id, list.as_slice()[1].id);
    list.set_scale(b, ScaleChoice::Own);
    list.get_mut(a).unwrap().source = PriceSource::High;
    assert_eq!(list.get(b).unwrap().scale, OverlayScale::Own(b));
    let _ = OverlayId(0);
    chart.card.set_overlays(
        list,
        vec![
            feed(market(300, |n| 4_000.0 + n as f64)),
            feed(market(300, |n| 150.0 + n as f64)),
        ],
        2,
        DataSource::Binance,
        "BTCUSDT",
    );
    let shapes = settle(&mut chart);
    assert_eq!(lines(&shapes, FIRST).len(), 1);
}

#[test]
fn the_crosshair_names_a_market_with_nothing_in_view_and_gives_it_a_dash() {
    // OLDUSDT stopped trading long before the bars in view: it has candles but none here.
    let mut chart = harness(&[
        ("ETHUSDT", market(300, |n| 4_000.0 + n as f64)),
        ("OLDUSDT", market(30, |n| 5.0 + n as f64)),
    ]);
    chart.crosshair = Some(crosshair_at(&chart, 0.5));
    let shapes = settle(&mut chart);
    let orange = Color32::from_rgb(0xFF, 0x98, 0x00);
    assert!(lines(&shapes, orange).is_empty(), "nothing of it is drawn");
    let (drawn, _) = chart.draw();
    let texts: Vec<_> = drawn
        .texts
        .iter()
        .map(|(_, text, _)| text.as_str())
        .collect();
    assert!(texts.contains(&"OLDUSDT"), "it still has a row: {texts:?}");
    assert!(texts.contains(&"—"), "with a dash: {texts:?}");
    // A hidden market stays on the card, so it can be shown again; it says it is hidden.
    let mut list = chart.card.overlay_list().clone();
    let old = list.as_slice()[1].id;
    list.set_visible(old, false);
    let feeds = vec![
        feed(market(300, |n| 4_000.0 + n as f64)),
        feed(market(30, |n| 5.0 + n as f64)),
    ];
    chart
        .card
        .set_overlays(list, feeds, 2, DataSource::Binance, "BTCUSDT");
    let (drawn, _) = chart.draw();
    assert!(drawn.texts.iter().any(|(_, text, _)| text == "OLDUSDT"));
    assert!(drawn.texts.iter().any(|(_, text, _)| text == "hidden"));
}

#[test]
fn the_card_is_only_there_while_the_crosshair_is_and_has_no_controls_until_a_row_is_hovered() {
    let mut chart = harness(&[("ETHUSDT", market(300, |n| 4_000.0 + n as f64))]);
    let (drawn, _) = chart.draw();
    assert!(
        drawn.texts.iter().all(|(_, text, _)| text != "ETHUSDT"),
        "no crosshair, no card"
    );
    chart.crosshair = Some(crosshair_at(&chart, 0.5));
    let (drawn, _) = chart.draw();
    assert!(drawn.texts.iter().any(|(_, text, _)| text == "ETHUSDT"));
}

/// The right edge of the plot: where the grid lines stop (the lines that run on to the card's
/// edge, such as the time axis, are longer).
pub(super) fn plot_right(drawn: &super::canvas_tests::Drawn) -> f32 {
    drawn
        .segments
        .iter()
        .filter(|(points, _)| {
            points[0].y == points[1].y && (points[1].x - points[0].x).abs() > 100.0
        })
        .map(|(points, _)| points[0].x.max(points[1].x))
        .fold(f32::MAX, f32::min)
}

/// What a frame costs as the number of compared markets grows. A measurement, not a check: run it
/// in release mode, `cargo test --release overlay_cost -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement, not a check"]
fn overlay_cost() {
    use std::time::Instant;
    const BARS: usize = 2_000;
    let main = series(BARS);
    println!(
        "\n{BARS} bars on the chart, {BARS} candles per market, 760x520 headless frame (no GPU)"
    );
    println!(
        "{:>8} {:>14} {:>16} {:>14} {:>12}",
        "markets", "idle frame ms", "every-tick ms", "candles MB", "line runs"
    );
    for count in [0_usize, 1, 5, 10, 25, 50, 100, 300] {
        let candles: Vec<Kline> = (0..BARS)
            .map(|n| candle(n as i64 * HOUR, 100.0 + (n as f64 * 0.01).sin() * 10.0))
            .collect();
        let markets: Vec<(String, Vec<Kline>)> = (0..count)
            .map(|n| (format!("S{n}USDT"), candles.clone()))
            .collect();
        let refs: Vec<(&str, Vec<Kline>)> = markets
            .iter()
            .map(|(s, c)| (s.as_str(), c.clone()))
            .collect();
        let mut chart = harness(&refs);
        chart.candles = main.clone();
        for _ in 0..4 {
            chart.frame();
        }
        let frames = 30;
        let start = Instant::now();
        for _ in 0..frames {
            chart.frame();
        }
        let idle = start.elapsed().as_secs_f64() * 1000.0 / frames as f64;

        // Worst case: every market's candles change before every frame (a live tick on each).
        let list = chart.card.overlay_list().clone();
        let mut revision = 10;
        let start = Instant::now();
        for _ in 0..frames {
            revision += 1;
            let feeds = (0..list.len())
                .map(|n| OverlayFeed {
                    candles: Arc::new(markets[n].1.clone()),
                    revision,
                    status: OverlayStatus::Ready,
                })
                .collect();
            chart.card.set_overlays(
                list.clone(),
                feeds,
                revision,
                DataSource::Binance,
                "BTCUSDT",
            );
            chart.frame();
        }
        let ticking = start.elapsed().as_secs_f64() * 1000.0 / frames as f64;
        let shapes = chart.frame().0;
        let runs: usize = shapes
            .iter()
            .map(|clipped| {
                let mut found = Vec::new();
                for colour in crate::model::overlay::PALETTE {
                    let rgb =
                        Color32::from_rgb((colour >> 16) as u8, (colour >> 8) as u8, colour as u8);
                    paths_of(&clipped.shape, rgb, &mut found);
                }
                found.len()
            })
            .sum();
        let megabytes = (count * BARS * std::mem::size_of::<Kline>()) as f64 / 1e6;
        println!("{count:>8} {idle:>14.2} {ticking:>16.2} {megabytes:>14.1} {runs:>12}");
    }
}

/// A chart comparing two markets under a crosshair, in the pseudo-locale: the header's hints, the
/// readout's labels, the compared-markets card and the chart's refresh
/// warning. `DEGENVIEW_GALLERY_DIR=<dir>` writes the pictures.
#[test]
fn a_compared_chart_draws_in_the_pseudo_locale() {
    use crate::i18n::{Locale, with_locale};
    use crate::ui::chart::painted_text;
    use crate::ui::render_tests::{Screen, gallery_dir};

    let _theme = crate::ui::theme::RestoreDefaultTheme;
    for (theme_name, app_theme) in [
        ("dark", crate::ui::theme::AppTheme::Dark),
        ("light", crate::ui::theme::AppTheme::Light),
    ] {
        let mut chart = harness(&[
            ("ETHUSDT", market(300, |n| 4_000.0 + n as f64)),
            ("SOLUSDT", market(300, |n| 90.0 + n as f64 / 4.0)),
        ]);
        chart.replay_active = true;
        chart.error = Some(ProviderError::refused(
            degenview_market_core::DataSource::Binance,
            "down",
        ));
        chart.crosshair = Some(crosshair_at(&chart, 0.85));
        let mut screen = Screen::new(SIZE);
        crate::ui::theme::apply(&screen.ctx, app_theme);
        let mut last = None;
        with_locale(Locale::PSEUDO, || {
            for _ in 0..4 {
                let candles = chart.candles.clone();
                let (card, indicators, crosshair, replay_active) = (
                    &mut chart.card,
                    &chart.indicators,
                    chart.crosshair,
                    chart.replay_active,
                );
                let error = chart.error.as_ref();
                last = Some(screen.run(Vec::new(), |ui| {
                    let mut said = ChartCardAction::default();
                    card.header(
                        ui,
                        "BTCUSDT",
                        DataSource::Binance,
                        &candles,
                        replay_active,
                        false,
                        &[],
                        &mut said,
                        1,
                    );
                    let mut drawing = DrawingFrame::new(&[], crate::model::Tool::Cursor, None, 1)
                        .with_view(Timeframe::HOUR_1, false);
                    let mut replay = ReplayChartFrame {
                        selecting: false,
                        active: replay_active,
                        picked_ms: None,
                        picked_range: None,
                    };
                    card.body(
                        ui,
                        "BTCUSDT",
                        &candles,
                        None,
                        error,
                        PriceScaleMode::Regular,
                        DataSource::Binance,
                        indicators,
                        crosshair.as_ref(),
                        1,
                        &mut drawing,
                        &mut replay,
                    );
                }));
            }
        });
        let last = last.take().expect("a frame");
        let texts = painted_text::of(&last);
        painted_text::assert_painted(&texts, "Replay");
        // The wide card has room for the detailed wording, which ends with the error.
        assert!(
            texts
                .iter()
                .any(|text| text.starts_with("[Çöûļðñ'ţ ŕéfŕéšĥ")
                    && text.contains("Binance éŕŕöŕ: down")),
            "the refresh warning: {texts:#?}"
        );
        assert!(
            texts.iter().any(|text| text.starts_with("[Ö ~] ")),
            "the readout's open label: {texts:#?}"
        );
        if gallery_dir().is_some() {
            eprintln!("{:?}", painted_text::unbracketed(&texts));
            screen.save(&format!("pseudo-compared-chart-{theme_name}"), last);
        }
    }
}

/// The chart's bars are cut by a replay already; another market's candle on the last of them may
/// still be forming, and neither the line nor the legend may know how it ends.
#[test]
fn a_replay_hides_a_compared_candle_that_was_not_over() {
    let mut chart = harness(&[("ETHUSDT", market(300, |n| 4_000.0 + n as f64))]);
    chart.card.set_timeframe(Timeframe::HOUR_1);
    let id = chart.card.overlay_list().as_slice()[0].id;
    assert_eq!(chart.card.overlay_last_price(id), Some(4_299.0));
    // Half way through the hour that opens at 200.
    chart.card.set_replay_end(Some(200 * HOUR + HOUR / 2));
    assert_eq!(chart.card.overlay_last_price(id), Some(4_199.0));
    chart.card.set_replay_end(Some(201 * HOUR));
    assert_eq!(chart.card.overlay_last_price(id), Some(4_200.0));
}

#[test]
fn a_rows_menu_stays_open_while_the_pointer_is_on_it() {
    // The menu opens under the pointer and covers the row: the plot sees no crosshair and the card
    // no pointer, and the menu is the card's to keep drawing.
    let (mut chart, rest) = chart_with_card_at_rest();
    chart.pointer = Some(Pos2::new(rest.left() + 30.0, rest.center().y));
    for _ in 0..4 {
        grid_frame(&mut chart);
    }
    chart.held_button = egui::PointerButton::Secondary;
    for pressed in [true, false] {
        chart.button = Some(pressed);
        grid_frame(&mut chart);
    }
    for frame in 0..8 {
        chart.clock += TICK;
        let (texts, _) = grid_frame(&mut chart);
        assert!(
            texts.iter().any(|text| text == "Move to its own pane"),
            "frame {frame}: {texts:?}"
        );
    }
    // A click away from it closes the menu.
    chart.held_button = egui::PointerButton::Primary;
    chart.pointer = Some(Pos2::new(600.0, 400.0));
    grid_frame(&mut chart);
    chart.tap = true;
    let mut texts = Vec::new();
    for _ in 0..4 {
        chart.clock += TICK;
        texts = grid_frame(&mut chart).0;
    }
    assert!(
        !texts.iter().any(|text| text == "Move to its own pane"),
        "the menu is still up: {texts:?}"
    );
}

#[test]
fn a_point_placed_on_the_card_of_compared_markets_is_the_drawings() {
    let (mut chart, rect) = chart_with_card_at_rest();
    chart.tool = crate::model::Tool::TrendLine;
    for point in [
        Pos2::new(400.0, 300.0),
        rect.left_center() + eframe::egui::vec2(20.0, 0.0),
    ] {
        chart.pointer = Some(point);
        grid_frame(&mut chart);
        chart.tap = true;
        chart.clock += 1.0;
        grid_frame(&mut chart);
    }
    grid_frame(&mut chart);
    assert!(!chart.card.layer.is_placing());
    assert_eq!(chart.commands.len(), 1);
}

/// `TOTAL2` and `TOTAL3` on twelve days, as the market cap source had them (2026-12-19 to 30).
const TOTAL2: [f64; 12] = [
    786_249_807_184.0,
    786_731_571_119.0,
    765_720_628_420.0,
    760_080_758_728.0,
    776_485_166_050.0,
    797_239_960_105.0,
    796_048_313_157.0,
    796_261_357_876.0,
    803_034_452_970.0,
    782_088_840_466.0,
    782_172_724_805.0,
    785_553_070_139.0,
];
const TOTAL3: [f64; 12] = [
    597_441_266_733.0,
    597_524_159_086.0,
    584_885_085_725.0,
    581_501_678_783.0,
    591_627_561_416.0,
    604_989_363_739.0,
    603_979_874_561.0,
    603_377_093_714.0,
    605_842_628_629.0,
    593_396_026_763.0,
    594_640_759_609.0,
    595_158_127_824.0,
];

/// A chart of `main` with `compared` drawn over it, the crosshair on one of its bars. The closes
/// repeat until bars fill the plot: the markets' card is up only over a bar.
fn compared(
    main: (DataSource, &'static str, &[f64]),
    compared: &[(DataSource, &str, &[f64])],
    scale: Option<ScaleChoice>,
) -> Harness {
    let candles = |closes: &[f64]| market(300, |n| closes[n % closes.len()]);
    let mut chart = Harness::new(ChartCanvas::default());
    (chart.source, chart.symbol) = (main.0, main.1);
    chart.candles = candles(main.2);
    let instrument = InstrumentId::new(main.0, main.1);
    let mut list = OverlayList::new();
    for (source, symbol, _) in compared {
        list.add(&instrument, InstrumentId::new(*source, *symbol), None);
    }
    if let Some(scale) = scale {
        let ids: Vec<_> = list.iter().map(|overlay| overlay.id).collect();
        for id in ids {
            list.set_scale(id, scale);
        }
    }
    let feeds = compared.iter().map(|(.., v)| feed(candles(v))).collect();
    chart.card.set_overlays(list, feeds, 1, main.0, main.1);
    chart.crosshair = Some(crosshair_at(&chart, 0.7));
    chart
}

/// What the compared markets' card says of the market called `name`: the text in its row.
fn row_value(drawn: &super::canvas_tests::Drawn, name: &str) -> String {
    let (at, ..) = drawn
        .texts
        .iter()
        .find(|(_, text, _)| text == name)
        .unwrap_or_else(|| panic!("no row of {name}: {:?}", drawn.texts));
    drawn
        .texts
        .iter()
        .filter(|(pos, ..)| (pos.y - at.y).abs() < 3.0 && pos.x > at.x)
        .min_by(|a, b| a.0.x.total_cmp(&b.0.x))
        .map(|(_, text, _)| text.clone())
        .expect("a value beside the name")
}

/// Whether a last-value tag reads `wanted`: on the axis, or at the plot's right edge for a market on
/// a scale of its own. The legend, at the left, does not count.
fn tagged(drawn: &super::canvas_tests::Drawn, wanted: &str) -> bool {
    drawn
        .texts
        .iter()
        .any(|(pos, text, _)| pos.x > SIZE.x - 160.0 && text == wanted)
}

/// A compared market's prices are written by that market's rule, whatever the chart is of: a
/// market cap in units, a currency pair to its five places, a coin by its size.
#[test]
fn a_compared_market_writes_its_prices_as_its_own_chart_would() {
    let cap = DataSource::CryptoCap;
    let total2 = (cap, "TOTAL2", TOTAL2.as_slice());
    let total3 = (cap, "TOTAL3", TOTAL3.as_slice());
    let coin = (DataSource::Binance, "DOGEUSDT", [0.1234f64; 12]);
    let coin = (coin.0, coin.1, coin.2.as_slice());
    let pair = (DataSource::Oanda, "EUR_USD", [1.08295f64; 12]);
    let pair = (pair.0, pair.1, pair.2.as_slice());
    let in_units = |text: &str| text.ends_with('B') && text.len() == "595.2B".len();
    for scale in [None, Some(ScaleChoice::Own)] {
        for main in [total2, coin] {
            let mut chart = compared(main, &[total3, pair], scale);
            let (drawn, _) = chart.draw();
            let name = |n: usize| chart.card.overlay_list().as_slice()[n].name();
            let legend = row_value(&drawn, &name(0));
            assert!(in_units(&legend), "{} over {}: {legend}", name(0), main.1);
            assert_eq!(row_value(&drawn, &name(1)), "1.08295");
            assert!(tagged(&drawn, "595.2B"), "the tag: {:?}", drawn.texts);
            assert!(tagged(&drawn, "1.08295"), "the tag: {:?}", drawn.texts);
        }
        // The units are not lent to a market that has none.
        let mut chart = compared(total2, &[coin], scale);
        let (drawn, _) = chart.draw();
        let name = chart.card.overlay_list().as_slice()[0].name();
        assert_eq!(row_value(&drawn, &name), "0.1234");
        assert!(tagged(&drawn, "0.1234"), "the tag: {:?}", drawn.texts);
    }
}

/// The places pinned on a chart are its own market's: a compared market keeps to its own rule.
#[test]
fn places_pinned_on_a_chart_do_not_reach_a_compared_market() {
    let main = (DataSource::Oanda, "EUR_USD", [1.08295f64; 12]);
    let main = (main.0, main.1, main.2.as_slice());
    let total3 = (DataSource::CryptoCap, "TOTAL3", TOTAL3.as_slice());
    let mut chart = compared(main, &[total3], None);
    chart.card.appearance_mut().axis_decimals = Some(3);
    let (drawn, _) = chart.draw();
    assert!(tagged(&drawn, "1.083"), "its own: {:?}", drawn.texts);
    assert!(tagged(&drawn, "595.2B"), "{:?}", drawn.texts);
    let name = chart.card.overlay_list().as_slice()[0].name();
    let legend = row_value(&drawn, &name);
    assert!(legend.ends_with('B') && legend.len() == 6, "{legend}");
}

#[test]
fn a_compared_market_cap_follows_the_languages_units() {
    use crate::i18n::{Locale, with_locale};
    let cap = DataSource::CryptoCap;
    with_locale(Locale::from_tag("zh").unwrap(), || {
        let mut chart = compared((cap, "TOTAL2", &TOTAL2), &[(cap, "TOTAL3", &TOTAL3)], None);
        let (drawn, _) = chart.draw();
        assert!(tagged(&drawn, "5,952亿"), "{:?}", drawn.texts);
        let name = chart.card.overlay_list().as_slice()[0].name();
        assert!(row_value(&drawn, &name).ends_with('亿'));
    });
}

/// On the relative axes a compared market cap reads as its own change, not as a sum.
#[test]
fn a_compared_market_cap_is_a_change_on_the_relative_axes() {
    let cap = DataSource::CryptoCap;
    for (mode, sign) in [
        (PriceScaleMode::Percent, true),
        (PriceScaleMode::IndexedTo100, false),
    ] {
        let mut chart = compared((cap, "TOTAL2", &TOTAL2), &[(cap, "TOTAL3", &TOTAL3)], None);
        chart.scale_mode = mode;
        let (drawn, _) = chart.draw();
        let name = chart.card.overlay_list().as_slice()[0].name();
        let value = row_value(&drawn, &name);
        assert_eq!(value.ends_with('%'), sign, "{value}");
        assert!(!value.ends_with('B') && value.len() <= 7, "{value}");
        let tag = if sign { "-0.38%" } else { "99.62" };
        assert!(tagged(&drawn, tag), "{:?}", drawn.texts);
    }
}

/// Pictures of compared market caps, to look at by hand:
/// `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib gallery_of_compared_caps -- --ignored`.
#[test]
#[ignore = "writes pictures; run by hand"]
fn gallery_of_compared_caps() {
    use crate::i18n::{Locale, with_locale};
    use crate::ui::render_tests::{Screen, gallery_dir};
    if gallery_dir().is_none() {
        return;
    }
    let _theme = crate::ui::theme::RestoreDefaultTheme;
    let cap = DataSource::CryptoCap;
    let doge = [
        0.1291, 0.1304, 0.1268, 0.1243, 0.1277, 0.1312, 0.1306, 0.1299, 0.1321, 0.1262, 0.1258,
        0.1234,
    ];
    let coin = (DataSource::Binance, "DOGEUSDT", doge.as_slice());
    let total2 = (cap, "TOTAL2", TOTAL2.as_slice());
    let total3 = (cap, "TOTAL3", TOTAL3.as_slice());
    let (dark, light) = (
        crate::ui::theme::AppTheme::Dark,
        crate::ui::theme::AppTheme::Light,
    );
    let regular = PriceScaleMode::Regular;
    let own = Some(ScaleChoice::Own);
    for (file, theme, language, mode, main, over, scale) in [
        ("caps-dark", dark, "en", regular, total2, total3, None),
        ("caps-light", light, "en", regular, total2, total3, None),
        ("caps-own", dark, "en", regular, total2, total3, own),
        ("caps-zh", light, "zh", regular, total2, total3, None),
        ("cap-on-coin", dark, "en", regular, coin, total3, None),
        ("coin-on-cap", light, "en", regular, total2, coin, own),
        (
            "caps-percent",
            dark,
            "en",
            PriceScaleMode::Percent,
            total2,
            total3,
            None,
        ),
    ] {
        let mut chart = compared(main, &[over], scale);
        let mut screen = Screen::new(egui::vec2(720.0, 420.0));
        crate::ui::theme::apply(&screen.ctx, theme);
        with_locale(Locale::from_tag(language).unwrap(), || {
            let mut last = None;
            for _ in 0..5 {
                last = Some(screen.run(Vec::new(), |ui| {
                    let mut drawing = DrawingFrame::new(&[], crate::model::Tool::Cursor, None, 1)
                        .with_view(Timeframe::HOUR_1, false);
                    let mut replay = ReplayChartFrame {
                        selecting: false,
                        active: false,
                        picked_ms: None,
                        picked_range: None,
                    };
                    chart.card.body(
                        ui,
                        chart.symbol,
                        &chart.candles,
                        None,
                        None,
                        mode,
                        chart.source,
                        &chart.indicators,
                        chart.crosshair.as_ref(),
                        1,
                        &mut drawing,
                        &mut replay,
                    );
                }));
            }
            screen.save(file, last.expect("a frame"));
        });
    }
}
