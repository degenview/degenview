#![allow(clippy::field_reassign_with_default)]
//! The chart drawn headlessly with different canvases: what reaches the painter, where, and that
//! the canvas never touches the data, the bars or a script's run.

use super::*;
use crate::model::chart::canvas::{
    BackgroundMode, ButtonVisibility, COLLAPSED_PANE_HEIGHT, ChartMargins, ScaleTextSize,
    WatermarkMode,
};
use crate::model::chart::context::Target;
use crate::model::chart::kind::LineDash;
use crate::model::chart::sync::BarPeriod;
use crate::model::chart::viewport::MIN_VISIBLE as MIN_VISIBLE_CANDLES;
use crate::model::{ChartCanvas, IndicatorConfig, MagnetMode, MomentFormat, SmallPrices};
use crate::service::work_queue::wait_until;
use crate::ui::chart::buttons::NavAction;
use crate::ui::replay::overlay::ReplayChartFrame;
use degenview_bars::synthetic::UNCONFIRMED_CLOSE_TIME;
use eframe::egui::epaint::ClippedShape;
use eframe::egui::vec2;

pub(super) const HOUR: i64 = 3_600_000;
pub(super) const SIZE: Vec2 = Vec2::new(760.0, 520.0);

pub(super) fn series(count: usize) -> Vec<Kline> {
    (0..count)
        .map(|index| {
            let close = 100.0 + (index as f64 * 0.7).sin() * 20.0 + index as f64 * 0.5;
            Kline {
                open_time: index as i64 * HOUR,
                close_time: (index as i64 + 1) * HOUR - 1,
                open: close - 1.0,
                high: close + 2.0,
                low: close - 3.0,
                close,
                volume: 10.0 + index as f64,
            }
        })
        .collect()
}

#[derive(Default)]
pub(super) struct Drawn {
    pub(super) segments: Vec<([Pos2; 2], Stroke)>,
    pub(super) texts: Vec<(Pos2, String, f32)>,
    pub(super) meshes: Vec<Arc<egui::epaint::Mesh>>,
    pub(super) rects: Vec<(Rect, Color32)>,
    /// The points of every stroked path (a script's plot is one).
    pub(super) paths: Vec<Vec<Pos2>>,
    /// The centre and fill of every filled circle.
    pub(super) circles: Vec<(Pos2, Color32)>,
    /// The centre of every picture.
    pub(super) pictures: Vec<Pos2>,
}

fn collect(shape: &Shape, out: &mut Drawn) {
    match shape {
        Shape::LineSegment { points, stroke } => out.segments.push((*points, *stroke)),
        // A dash of a broken line is a two-point path: see `canvas::dashed`.
        Shape::Path(path) if !path.closed && path.points.len() == 2 => {
            if let egui::epaint::ColorMode::Solid(color) = path.stroke.color {
                let stroke = Stroke::new(path.stroke.width, color);
                out.segments
                    .push(([path.points[0], path.points[1]], stroke));
            }
        }
        Shape::Text(text) => {
            let size = text
                .galley
                .job
                .sections
                .first()
                .map_or(0.0, |section| section.format.font_id.size);
            // The centre of the text, which is where a label anchored on its middle sits.
            let centre = text.pos + text.galley.size() / 2.0;
            out.texts
                .push((centre, text.galley.text().to_owned(), size));
        }
        Shape::Mesh(mesh) => out.meshes.push(Arc::clone(mesh)),
        Shape::Rect(rect) if rect.brush.is_some() => out.pictures.push(rect.rect.center()),
        Shape::Rect(rect) => out.rects.push((rect.rect, rect.fill)),
        Shape::Path(path) => out.paths.push(path.points.clone()),
        Shape::Circle(circle) => out.circles.push((circle.center, circle.fill)),
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, out)),
        _ => {}
    }
}

pub(super) fn gather(shapes: &[ClippedShape]) -> Drawn {
    let mut out = Drawn::default();
    for clipped in shapes {
        // Shapes clipped away entirely are never painted.
        if clipped.clip_rect.width() > 0.0 && clipped.clip_rect.height() > 0.0 {
            collect(&clipped.shape, &mut out);
        }
    }
    out
}

/// A chart on a window: the card's own draw, run for a few frames so animations settle.
pub(super) struct Harness {
    pub(super) selected: Vec<u64>,
    pub(super) ctx: egui::Context,
    pub(super) card: ChartCard,
    pub(super) candles: Vec<Kline>,
    /// How long the first answer for the market has been on its way.
    pub(super) waited: Option<std::time::Duration>,
    pub(super) replay_active: bool,
    /// A pick of bars is under way (replay start, Pine Logs range).
    pub(super) picking: bool,
    pub(super) pointer: Option<Pos2>,
    pub(super) crosshair: Option<CrosshairInfo>,
    pub(super) indicators: IndicatorConfig,
    pub(super) drawings: Vec<crate::model::Drawing>,
    pub(super) error: Option<ProviderError>,
    pub(super) scale_mode: PriceScaleMode,
    pub(super) source: DataSource,
    /// The market the chart is of; `BTCUSDT` unless a test needs one with traits of its own.
    pub(super) symbol: &'static str,
    /// The time of the next frame in seconds, for what waits on it (a tooltip's delay).
    pub(super) clock: f64,
    /// Draws the header over the chart, as the grid does.
    pub(super) header: bool,
    /// What the header was asked for, over all frames.
    pub(super) asked: ChartCardAction,
    /// The pointer as last told to egui: a still pointer sends no event, as in a real window.
    sent: Option<Pos2>,
    /// A press or a release of `held_button` to send with the next frame.
    pub(super) button: Option<bool>,
    /// The next frame presses and lets go of `held_button` at once, as a trackpad's tap does.
    pub(super) tap: bool,
    /// The tap is a finger's: nothing is left hovering once it lifts.
    pub(super) finger: bool,
    /// The button `button` presses: the primary one unless a test says otherwise.
    pub(super) held_button: egui::PointerButton,
    /// The window's size; `SIZE` unless a test wants a narrower chart.
    pub(super) size: Vec2,
    /// The pointer's shape the last frame asked for.
    pub(super) cursor: egui::CursorIcon,
    /// The drawing tool the workspace has armed.
    pub(super) tool: crate::model::Tool,
    /// The magnet mode active on the drawing toolbar.
    pub(super) magnet: MagnetMode,
    /// Keyboard modifiers held during this frame.
    pub(super) modifiers: egui::Modifiers,
    /// What the drawing layer asked of the store, over all frames.
    pub(super) commands: Vec<crate::model::drawings::DrawingCommand>,
}

impl Harness {
    pub(super) fn new(canvas: ChartCanvas) -> Self {
        let mut card = ChartCard::default();
        card.appearance_mut().canvas = canvas;
        card.set_timeframe(Timeframe::HOUR_1);
        Self {
            ctx: egui::Context::default(),
            card,
            candles: series(300),
            waited: None,
            replay_active: false,
            picking: false,
            pointer: None,
            crosshair: None,
            indicators: IndicatorConfig::default(),
            drawings: Vec::new(),
            error: None,
            scale_mode: PriceScaleMode::Regular,
            source: DataSource::Binance,
            symbol: "BTCUSDT",
            clock: 0.0,
            header: false,
            asked: ChartCardAction::default(),
            sent: None,
            button: None,
            tap: false,
            finger: false,
            held_button: egui::PointerButton::Primary,
            size: SIZE,
            cursor: egui::CursorIcon::Default,
            tool: crate::model::Tool::Cursor,
            magnet: MagnetMode::Off,
            modifiers: egui::Modifiers::NONE,
            commands: Vec::new(),
            selected: Vec::new(),
        }
    }

    /// Presses a pane button, doing what the workspace does with the change it asks for.
    pub(super) fn pane_button(&mut self, id: u64, action: PaneAction) {
        self.card.apply_pane_action(id, action);
        for command in self.card.take_script_commands() {
            self.card.apply_script_command(&command);
        }
    }

    pub(super) fn frame(&mut self) -> (Vec<ClippedShape>, ChartPointer) {
        let input = egui::RawInput {
            time: Some(self.clock),
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            events: std::iter::once(egui::Event::ModifiersChanged(self.modifiers))
                .chain(
                    self.pointer
                        .filter(|at| self.sent != Some(*at))
                        .map(egui::Event::PointerMoved),
                )
                .chain(self.button.take().zip(self.pointer).map(|(pressed, pos)| {
                    egui::Event::PointerButton {
                        pos,
                        button: self.held_button,
                        pressed,
                        modifiers: self.modifiers,
                    }
                }))
                .chain(
                    std::mem::take(&mut self.tap)
                        .then_some(self.pointer)
                        .flatten()
                        .into_iter()
                        .flat_map(|pos| {
                            [true, false].map(|pressed| egui::Event::PointerButton {
                                pos,
                                button: self.held_button,
                                pressed,
                                modifiers: self.modifiers,
                            })
                        }),
                )
                .collect(),
            ..Default::default()
        };
        let mut input = input;
        if self.sent.is_some() && self.pointer.is_none() {
            input.events.push(egui::Event::PointerGone);
        }
        self.sent = self.pointer;
        let lifted = |event: &egui::Event| {
            matches!(event, egui::Event::PointerButton { pressed: false, .. })
        };
        if self.finger
            && let Some(pos) = self.pointer
            && input.events.iter().any(lifted)
        {
            // As egui-winit reports a touch: itself, then as a pointer that is gone once it ends.
            let touch = |phase| egui::Event::Touch {
                device_id: egui::TouchDeviceId(1),
                id: egui::TouchId(1),
                phase,
                pos,
                force: None,
            };
            let ends = [egui::TouchPhase::Start, egui::TouchPhase::End].map(touch);
            input.events.splice(0..0, ends);
            input.events.push(egui::Event::PointerGone);
            self.sent = None;
        }
        let mut pointer = ChartPointer::default();
        let source = self.source;
        let symbol = self.symbol;
        let picking = self.picking;
        let waited = self.waited;
        let (card, candles, replay_active, crosshair, error, scale_mode) = (
            &mut self.card,
            &self.candles,
            self.replay_active,
            self.crosshair,
            self.error.as_ref(),
            self.scale_mode,
        );
        let (indicators, drawings) = (&self.indicators, &self.drawings);
        let tool = self.tool;
        let magnet = self.magnet;
        let selected = self.selected.clone();
        let commands = &mut self.commands;
        let asked = &mut self.asked;
        let header = self.header.then(|| {
            let padding = f32::from(crate::ui::workspace::grid::card::PADDING);
            let size = Vec2::new(self.size.x - 2.0 * padding, card.header_height());
            card.set_top_inset(padding + size.y);
            Rect::from_min_size(Pos2::ZERO + Vec2::splat(padding), size)
        });
        let mut output = self.ctx.run_ui(input, |ui| {
            let mut drawing = DrawingFrame::new(drawings, tool, None, 1)
                .with_selection(selected.clone())
                .with_behavior(magnet, false)
                .with_view(Timeframe::HOUR_1, false);
            let mut replay = ReplayChartFrame {
                selecting: picking,
                active: replay_active,
                picked_ms: None,
                picked_range: None,
            };
            pointer = card.body(
                ui,
                symbol,
                candles,
                waited,
                error,
                scale_mode,
                source,
                indicators,
                crosshair.as_ref(),
                1,
                &mut drawing,
                &mut replay,
            );
            commands.append(&mut drawing.commands);
            if let Some(header) = header {
                card.header(
                    &mut ui.new_child(egui::UiBuilder::new().max_rect(header)),
                    symbol,
                    source,
                    candles,
                    replay_active,
                    false,
                    &[],
                    asked,
                    1,
                );
            }
        });
        output.textures_delta.clear();
        self.cursor = output.platform_output.cursor_icon;
        (std::mem::take(&mut output.shapes), pointer)
    }

    /// Frames until the fades and the first layout have settled; the last frame's drawing.
    pub(super) fn draw(&mut self) -> (Drawn, ChartPointer) {
        let mut last = self.frame();
        for _ in 0..3 {
            last = self.frame();
        }
        (gather(&last.0), last.1)
    }
}

pub(super) fn horizontal_lines(drawn: &Drawn) -> Vec<f32> {
    drawn
        .segments
        .iter()
        .filter(|(points, _)| points[0].y == points[1].y && (points[1].x - points[0].x) > 100.0)
        .map(|(points, _)| points[0].y)
        .collect()
}

/// The price axis' tick labels: not the last-price tag, which is one more number on the axis.
fn price_labels(drawn: &Drawn) -> Vec<(f32, String)> {
    let last_close = series(300).last().expect("candles").close;
    drawn
        .texts
        .iter()
        .filter(|(pos, ..)| pos.x > SIZE.x - 90.0)
        .filter_map(|(pos, text, _)| Some((pos.y, text.clone(), text.parse::<f64>().ok()?)))
        // The last price's tag is rounded to the chart's places (two for this price).
        .filter(|(_, _, value)| (value - last_close).abs() > 0.01)
        .map(|(y, text, _)| (y, text))
        .collect()
}

/// Every number on the price axis, tags included: what a chart prints at its right edge. A zero
/// count is drawn as its own smaller piece of text, lowered under the line; it reads here as the
/// subscript digits it stands for.
pub(super) fn axis_texts(drawn: &Drawn) -> Vec<String> {
    let mut pieces: Vec<&(Pos2, String, f32)> = drawn
        .texts
        .iter()
        .filter(|(pos, ..)| pos.x > SIZE.x - 90.0)
        .collect();
    pieces.sort_by(|a, b| a.0.y.total_cmp(&b.0.y));
    // Labels are many points apart; the pieces of one are within a few.
    let mut lines: Vec<Vec<&(Pos2, String, f32)>> = Vec::new();
    for piece in pieces {
        match lines.last_mut() {
            Some(line) if (piece.0.y - line[0].0.y).abs() < 6.0 => line.push(piece),
            _ => lines.push(vec![piece]),
        }
    }
    lines
        .into_iter()
        .map(|mut line| {
            line.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
            let largest = line.iter().map(|piece| piece.2).fold(0.0, f32::max);
            line.iter()
                .map(|(_, text, size)| {
                    if line_has_count(&line) && *size < largest - 0.5 {
                        text.chars()
                            .filter_map(|digit| digit.to_digit(10))
                            .filter_map(|digit| char::from_u32(0x2080 + digit))
                            .collect()
                    } else {
                        text.clone()
                    }
                })
                .collect()
        })
        .collect()
}

fn line_has_count(line: &[&(Pos2, String, f32)]) -> bool {
    line.len() == 3
}

/// The sample market scaled to a price of the given size (`1e-7` puts the closes near 0.00001).
fn scaled_series(factor: f64) -> Vec<Kline> {
    series(300)
        .into_iter()
        .map(|bar| Kline {
            open: bar.open * factor,
            high: bar.high * factor,
            low: bar.low * factor,
            close: bar.close * factor,
            ..bar
        })
        .collect()
}

const SUBSCRIPTS: [char; 10] = ['₀', '₁', '₂', '₃', '₄', '₅', '₆', '₇', '₈', '₉'];

#[test]
fn a_tiny_price_counts_its_zeros_on_the_axis_by_default() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.candles = scaled_series(1e-7);
    let (drawn, _) = harness.draw();
    let labels = axis_texts(&drawn);
    assert!(labels.len() >= 3, "{labels:?}");
    for label in &labels {
        assert!(
            label.starts_with("0.0") && label.contains(SUBSCRIPTS),
            "{label} counts its zeros"
        );
        assert!(!label.contains("0.00"), "{label} writes no run of zeros");
    }
}

#[test]
fn a_chart_drawn_across_a_decade_boundary_labels_its_axis_without_failing() {
    // Prices that straddle 1, 0.1 and 0.01 from every side: the painter, not just the formatter.
    for decade in [0.01, 1e-3, 1e-4] {
        for step in 0..60 {
            let scale = decade * (0.7 + f64::from(step) * 0.01);
            let mut harness = Harness::new(ChartCanvas::default());
            harness.candles = scaled_series(scale);
            let (drawn, _) = harness.draw();
            let labels = axis_texts(&drawn);
            assert!(labels.len() >= 3, "{scale}: {labels:?}");
            let mut distinct = labels.clone();
            distinct.dedup();
            assert_eq!(distinct.len(), labels.len(), "{scale}: {labels:?}");
        }
    }
}

#[test]
fn writing_the_zeros_out_gives_plain_decimals() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.candles = scaled_series(1e-7);
    harness.card.appearance_mut().axis_small_prices = SmallPrices::Decimals;
    let (drawn, _) = harness.draw();
    let labels = axis_texts(&drawn);
    assert!(labels.len() >= 3, "{labels:?}");
    for label in &labels {
        assert!(
            label.starts_with("0.0000") && !label.contains(SUBSCRIPTS),
            "{label} spells the zeros"
        );
    }
}

/// A market cap is a sum of trillions: its axis, price tag and legend write it in units, as
/// TradingView does, and the clipboard keeps every digit.
#[test]
fn a_market_cap_chart_writes_its_prices_in_units() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.source = DataSource::CryptoCap;
    harness.symbol = "TOTAL";
    harness.candles = scaled_series(1.7e10);
    let (drawn, _) = harness.draw();
    let labels = axis_texts(&drawn);
    assert!(labels.len() >= 3, "{labels:?}");
    for label in &labels {
        assert!(
            (label.ends_with('T') || label.ends_with('B')) && !label.contains(','),
            "{label} is not in units"
        );
    }
    // Nothing on the chart (axis, price tag, legend, hover) writes a sum digit by digit.
    for (_, text, _) in &drawn.texts {
        assert!(
            text.chars().filter(char::is_ascii_digit).count() < 9,
            "{text} is every digit"
        );
    }
    // Neighbouring labels tell each other apart.
    let mut told = labels.clone();
    told.dedup();
    assert_eq!(told, labels);
    let last = harness.candles.last().expect("candles").close;
    let format = harness.card.price_format();
    assert!(format.in_units);
    assert!(
        format.format(last).ends_with('T') && format.format(last).len() <= 6,
        "{}",
        format.format(last)
    );
    assert!(format.plain(last).len() > 12 && !format.plain(last).contains(','));
    // Pinned places write the whole number again.
    harness.card.appearance_mut().axis_decimals = Some(0);
    let pinned = harness.card.price_format();
    assert!(pinned.format(last).contains(','), "{}", pinned.format(last));
}

#[test]
fn a_dominance_chart_keeps_its_two_places() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.source = DataSource::CryptoCap;
    harness.symbol = "BTC.D";
    harness.candles = scaled_series(0.55);
    harness.draw();
    let format = harness.card.price_format();
    assert!(!format.in_units);
    assert_eq!(format.format(55.481_2), "55.48");
}

#[test]
fn pinned_places_reach_every_price_the_chart_writes() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.card.appearance_mut().axis_decimals = Some(1);
    let (drawn, _) = harness.draw();
    for label in axis_texts(&drawn).iter().filter(|text| text.contains('.')) {
        let places = label.split_once('.').map_or(0, |(_, rest)| rest.len());
        assert_eq!(places, 1, "{label}");
    }
}

#[test]
fn automatic_places_never_repeat_a_label_when_the_ticks_are_close() {
    let card = ChartCard::default();
    let ticks = [67_432.0, 67_432.5, 67_433.0, 67_433.5];
    let step = tick_step(&ticks);
    assert_eq!(step, 0.5);
    let (scale, format) = (
        PriceScale::linear(67_432.0, 67_433.5, 0.0, 100.0),
        card.appearance.price_format(),
    );
    let labels: Vec<String> = ticks
        .iter()
        .map(|tick| scale.tick_label(format, *tick, step))
        .collect();
    assert_eq!(labels, ["67,432.0", "67,432.5", "67,433.0", "67,433.5"]);
    // Ticks a unit apart need none; fewer than two ticks have no step to follow.
    assert_eq!(
        scale.tick_label(format, 67_432.0, tick_step(&[67_432.0, 67_433.0])),
        "67,432"
    );
    assert_eq!(tick_step(&[67_432.0]), 0.0);
    assert_eq!(tick_step(&[]), 0.0);
}

#[test]
fn a_step_taken_from_ticks_does_not_carry_their_rounding_error() {
    // 0.9 - 0.8 is 0.09999999999999998: the axis still counts in tenths.
    assert_eq!(tick_step(&[0.8, 0.9]), 0.1);
    assert_eq!(tick_step(&[0.8, 0.9, 1.0, 1.1]), 0.1);
    let card = ChartCard::default();
    let (scale, format) = (
        PriceScale::linear(0.8, 1.1, 0.0, 100.0),
        card.appearance.price_format(),
    );
    let labels: Vec<String> = [0.8, 0.9, 1.0, 1.1]
        .iter()
        .map(|tick| scale.tick_label(format, *tick, tick_step(&[0.8, 0.9, 1.0, 1.1])))
        .collect();
    assert_eq!(labels, ["0.80", "0.90", "1.00", "1.10"]);
}

#[test]
fn every_axis_the_grid_can_draw_has_distinct_labels_with_the_same_places_below_one() {
    let format = crate::model::PriceFormat::AUTO;
    let mut axes = 0;
    for exponent in -3..=3 {
        for low in [1.0, 1.1, 1.5, 2.0, 2.5, 3.3, 5.0, 7.0, 8.0, 9.0, 9.5, 9.9] {
            for span in [
                0.01, 0.02, 0.03, 0.05, 0.1, 0.2, 0.25, 0.3, 0.5, 1.0, 2.0, 5.0,
            ] {
                for budget in [2, 3, 5, 8, 12] {
                    let minimum = low * 10f64.powi(exponent);
                    let maximum = minimum * (1.0 + span);
                    let ticks = ticks_for(minimum, maximum, budget);
                    if ticks.len() < 2 {
                        continue;
                    }
                    axes += 1;
                    let step = tick_step(&ticks);
                    let labels: Vec<String> = ticks
                        .iter()
                        .map(|tick| format.format_tick(*tick, step))
                        .collect();
                    let context =
                        format!("{minimum}..{maximum} x{budget}: {ticks:?} -> {labels:?}");
                    let mut distinct = labels.clone();
                    distinct.dedup();
                    assert_eq!(distinct.len(), labels.len(), "{context}");
                    // Labels of one decade under 1 write the same places. An axis that crosses a decade with a
                    // step finer than its tenth still mixes them (0.0950 over 0.1000): `format_tick` sees
                    // one tick at a time, so that needs the axis's places passed in, not a tighter test.
                    let places: Vec<usize> = ticks
                        .iter()
                        .zip(&labels)
                        .filter(|(tick, _)| (0.001..1.0).contains(&tick.abs()))
                        .map(|(_, label)| label.split_once('.').map_or(0, |(_, rest)| rest.len()))
                        .collect();
                    let one_decade = ticks
                        .iter()
                        .filter(|tick| (0.001..1.0).contains(&tick.abs()))
                        .map(|tick| tick.abs().log10().floor() as i32)
                        .collect::<std::collections::BTreeSet<_>>()
                        .len()
                        <= 1;
                    if one_decade {
                        assert!(
                            places.windows(2).all(|pair| pair[0] == pair[1]),
                            "{context}"
                        );
                    }
                    // A label reads the tick it labels, to the step's own precision.
                    for (tick, label) in ticks.iter().zip(&labels) {
                        let read: f64 = label.replace(',', "").parse().unwrap_or(f64::NAN);
                        assert!((read - tick).abs() <= step * 0.5 + 1e-12, "{context}");
                    }
                }
            }
        }
    }
    assert!(axes > 1_000, "{axes}");
}

#[test]
fn a_step_that_is_already_round_is_not_moved_by_the_nine_digit_snap() {
    for exponent in -8..=8 {
        for nice in ["1", "2", "2.5", "5"] {
            let expected: f64 = format!("{nice}e{exponent}").parse().unwrap();
            // Ticks as the grid makes them: whole multiples of the step, far from and near zero.
            for first in [0, 1, 3, 7, 40, 999] {
                let ticks: Vec<f64> = (0..4)
                    .map(|index| f64::from(first + index) * expected)
                    .collect();
                let step = tick_step(&ticks);
                assert_eq!(step, expected, "{nice}e{exponent} from {first}: {ticks:?}");
                // Snapping a snapped step is a no-op.
                assert_eq!(tick_step(&[0.0, step]), step, "{nice}e{exponent}");
            }
        }
    }
    // Nothing to measure stays nothing; a step is never snapped to zero or out of range.
    assert_eq!(tick_step(&[1.0, 1.0]), 0.0);
    assert!(tick_step(&[0.0, 1e-300]) > 0.0);
    assert!(tick_step(&[0.0, 1e300]).is_finite());
}

#[test]
fn an_axis_through_zero_or_below_it_has_distinct_labels() {
    // A script pane's axis crosses zero: its labels never repeat and none fails.
    let format = crate::model::PriceFormat::AUTO;
    let mut axes = 0;
    for exponent in -4..=3 {
        for low in [-9.5, -5.0, -2.5, -1.2, -0.7, -0.15, -0.05, 0.0] {
            for span in [0.02, 0.1, 0.3, 0.5, 1.0, 2.0, 7.0, 30.0] {
                for budget in [2, 4, 6, 10] {
                    let minimum = low * 10f64.powi(exponent);
                    let maximum = minimum + span * 10f64.powi(exponent);
                    let ticks = ticks_for(minimum, maximum, budget);
                    if ticks.len() < 2 {
                        continue;
                    }
                    // A price under 0.001 counts its zeros and takes no places from its step, so
                    // neighbours that close may read alike (the formatter's tiny-price rule).
                    if ticks.iter().any(|tick| {
                        tick.abs() > 1e-9
                            && tick.abs() < crate::model::chart::price_format::SMALL_BELOW
                    }) {
                        continue;
                    }
                    axes += 1;
                    let step = tick_step(&ticks);
                    let labels: Vec<String> = ticks
                        .iter()
                        .map(|tick| {
                            // As `pane_labels` writes it: zero up to rounding reads "0".
                            if tick.abs() < (maximum - minimum) * 1e-9 {
                                "0".to_owned()
                            } else {
                                format.format_tick(*tick, step)
                            }
                        })
                        .collect();
                    let mut distinct = labels.clone();
                    distinct.dedup();
                    assert_eq!(
                        distinct.len(),
                        labels.len(),
                        "{minimum}..{maximum} x{budget}: {ticks:?} -> {labels:?}"
                    );
                }
            }
        }
    }
    assert!(axes > 500, "{axes}");
}

#[test]
fn every_price_scale_mode_labels_an_axis_across_decade_boundaries_and_zero() {
    for mode in PriceScaleMode::ALL {
        // Prices from a decade above to below zero: the sample market, scaled then shifted.
        for factor in [1e-4, 1e-3, 0.0095, 0.01, 0.0105, 0.05, 1.0] {
            for shift in [0.0, 0.9, 1.0, 1.1, 1.3] {
                let mut harness = Harness::new(ChartCanvas::default());
                harness.scale_mode = mode;
                harness.candles = scaled_series(factor)
                    .into_iter()
                    .map(|bar| Kline {
                        open: bar.open - shift * 100.0 * factor,
                        high: bar.high - shift * 100.0 * factor,
                        low: bar.low - shift * 100.0 * factor,
                        close: bar.close - shift * 100.0 * factor,
                        ..bar
                    })
                    .collect();
                let (drawn, _) = harness.draw();
                let labels = axis_texts(&drawn);
                let context = format!("{mode:?} x{factor} -{shift}: {labels:?}");
                assert!(labels.len() >= 2, "{context}");
                let mut distinct = labels.clone();
                distinct.dedup();
                assert_eq!(distinct.len(), labels.len(), "{context}");
            }
        }
    }
}

// MARK: Background

// MARK: Grid

#[test]
fn the_horizontal_grid_stands_on_the_price_labels() {
    let mut harness = Harness::new(ChartCanvas::default());
    let (drawn, _) = harness.draw();
    let labels = price_labels(&drawn);
    let lines = horizontal_lines(&drawn);
    assert!(labels.len() >= 3, "{labels:?}");
    for (y, text) in &labels {
        assert!(
            lines.iter().any(|line| (line - y).abs() <= 0.6),
            "no grid line at the label {text} (y {y}); lines {lines:?}"
        );
    }
}

#[test]
fn the_price_labels_are_round_numbers_in_order() {
    // No tag on the axis, which a label would give way to.
    let mut canvas = ChartCanvas::default();
    canvas.last_price_label = false;
    let mut harness = Harness::new(canvas);
    let (drawn, _) = harness.draw();
    let mut labels = price_labels(&drawn);
    labels.sort_by(|a, b| a.0.total_cmp(&b.0));
    let values: Vec<f64> = labels
        .iter()
        .map(|(_, text)| text.parse().expect("number"))
        .collect();
    assert!(
        values.windows(2).all(|pair| pair[0] > pair[1]),
        "high at the top: {values:?}"
    );
    let steps: Vec<f64> = values.windows(2).map(|pair| pair[0] - pair[1]).collect();
    assert!(
        steps.iter().all(|step| (step - steps[0]).abs() < 1e-6),
        "evenly spaced prices: {values:?}"
    );
}

#[test]
fn a_price_label_is_drawn_whole_or_not_at_all_wherever_the_chart_is_panned() {
    let mut canvas = ChartCanvas::default();
    canvas.last_price_label = false;
    let mut harness = Harness::new(canvas);
    harness.draw();
    let at_rest = harness.card.probe.expect("drawn");
    let mut labels = 0;
    // A 200th of the plot at a time, over more than the distance between two labels.
    for step in 0..40 {
        let by = (at_rest.maximum - at_rest.minimum) * f64::from(step) / 200.0;
        harness.card.viewport.vertical.manual =
            Some(PriceRange::new(at_rest.minimum + by, at_rest.maximum + by));
        let (drawn, _) = harness.draw();
        let plot = harness.card.probe.expect("drawn").plot;
        for (at, text, size) in &drawn.texts {
            if at.x <= plot.right() || text.parse::<f64>().is_err() {
                continue;
            }
            assert!(
                at.y - size / 2.0 >= plot.top() && at.y + size / 2.0 <= plot.bottom(),
                "{text} at {at:?} in {plot:?}"
            );
            labels += 1;
        }
    }
    assert!(labels > 100, "{labels}");
}

/// A chart whose scale stands still while the live price falls, and how far one point of it is.
fn chart_with_a_still_scale() -> (Harness, f64) {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.draw();
    let at_rest = harness.card.probe.expect("drawn");
    harness.card.viewport.vertical.manual = Some(PriceRange::new(at_rest.minimum, at_rest.maximum));
    let point = (at_rest.maximum - at_rest.minimum) / f64::from(at_rest.plot.height());
    (harness, point)
}

/// The chart with its live price `by` under the first one, and its tick labels without the tag's.
fn with_the_price_down(harness: &mut Harness, by: f64) -> (Drawn, Vec<(f32, String)>) {
    let close = series(300).last().expect("candles").close - by;
    harness.candles.last_mut().expect("candles").close = close;
    let (drawn, _) = harness.draw();
    let own = format!("{close:.2}");
    let mut labels = price_labels(&drawn);
    labels.retain(|(_, text)| *text != own);
    (drawn, labels)
}

#[test]
fn a_price_label_never_shows_from_behind_a_tag_on_the_axis() {
    let (mut harness, point) = chart_with_a_still_scale();
    let plot = harness.card.probe.expect("drawn").plot;
    // Half of a label's text, a rounded pixel aside.
    let half = CanvasStyle::resolve(&ChartCanvas::default()).price_size / 2.0 - 1.0;
    let (mut labels, mut behind) = (0, 0);
    for step in 0..40 {
        let (drawn, shown) = with_the_price_down(&mut harness, point * 2.0 * f64::from(step));
        let tag = drawn
            .rects
            .iter()
            .map(|(rect, _)| *rect)
            .find(|rect| rect.left() > plot.right())
            .expect("the last price's tag");
        let covered = |y: f32| y + half > tag.top() && y - half < tag.bottom();
        assert!(
            !shown.iter().any(|(y, _)| covered(*y)),
            "{shown:?} with a tag at {tag:?}"
        );
        labels += shown.len();
        let lines = horizontal_lines(&drawn);
        behind += lines.into_iter().filter(|y| covered(*y)).count();
    }
    assert!(
        labels > 100 && behind > 0,
        "{labels} labels, {behind} behind"
    );
}

#[test]
fn a_price_that_ticks_back_and_forth_makes_no_label_blink() {
    let (mut harness, point) = chart_with_a_still_scale();
    // Past every spot from one label to the next, where one gives way to the tag and comes back.
    let tick = point * 0.8;
    let mut seen: Vec<Vec<(f32, String)>> = Vec::new();
    for step in 0..80 {
        let mut at = |ticks: i32| with_the_price_down(&mut harness, tick * f64::from(ticks)).1;
        at(step);
        let there = at(step + 1);
        assert_eq!(at(step), there, "{step}");
        if seen.last() != Some(&there) {
            seen.push(there);
        }
    }
    assert!(seen.len() > 2, "no label gave way: {seen:?}");
}

#[test]
fn the_vertical_grid_stands_on_the_time_labels() {
    let mut harness = Harness::new(ChartCanvas::default());
    let (drawn, pointer) = harness.draw();
    let rect = pointer.rect.expect("chart");
    let labels: Vec<f32> = drawn
        .texts
        .iter()
        .filter(|(pos, text, _)| pos.y > rect.bottom() - 30.0 && is_time_label(text))
        .map(|(pos, ..)| pos.x)
        .collect();
    assert!(labels.len() >= 3, "{labels:?}");
    let verticals: Vec<f32> = drawn
        .segments
        .iter()
        .filter(|(points, _)| {
            points[0].x == points[1].x && (points[1].y - points[0].y).abs() > 100.0
        })
        .map(|(points, _)| points[0].x)
        .collect();
    // The label is centred on the bar; its text box is centred, so compare centres.
    let centres = labels.clone();
    for centre in centres {
        assert!(
            verticals.iter().any(|x| (x - centre).abs() < 6.0),
            "no grid line near the label at {centre}; lines {verticals:?}"
        );
    }
}

#[test]
fn a_script_reads_the_background_the_chart_is_drawn_with() {
    let _theme = theme::RestoreDefaultTheme;
    let ctx = egui::Context::default();
    for app_theme in [theme::AppTheme::Dark, theme::AppTheme::Light] {
        theme::apply(&ctx, app_theme);
        let mut harness = Harness::new(ChartCanvas::default());
        // The theme's own surface while the chart sets none of its own.
        let [r, g, b, _] = theme::chart_surface().to_array();
        let read = harness.card.script_theme();
        assert_eq!(read.background, u32::from_be_bytes([r, g, b, 255]));
        // Then the chart's, whatever the theme.
        harness.card.appearance_mut().canvas.background.solid = Some([0xfd, 0xf6, 0xe3, 255]);
        let read = harness.card.script_theme();
        assert_eq!(read.background, 0xfdf6_e3ff);
        assert_eq!(read.foreground, 0x1317_22ff);
        // A see-through one shows what lies under the chart: the window, not the theme's
        // chart background.
        harness.card.appearance_mut().canvas.background.solid = Some([0, 0, 0, 0]);
        let [r, g, b, _] = theme::background().to_array();
        let read = harness.card.script_theme();
        assert_eq!(read.background, u32::from_be_bytes([r, g, b, 255]));
    }
}

/// The x of the newest bar's slot on the last frame.
fn newest_bar_x(harness: &Harness) -> f32 {
    let probe = harness.card.probe.expect("a frame was drawn");
    let index = harness.candles.len() - 1 - probe.start;
    probe.plot.left() + probe.slot_width * (index as f32 + 0.5 + probe.lead)
}

/// The x of every time label and of every vertical grid line on `harness`'s next frames.
fn time_axis_xs(harness: &mut Harness) -> (Vec<f32>, Vec<f32>) {
    let (drawn, pointer) = harness.draw();
    let rect = pointer.rect.expect("chart");
    let labels = drawn
        .texts
        .iter()
        .filter(|(pos, text, _)| pos.y > rect.bottom() - 30.0 && is_time_label(text))
        .map(|(pos, ..)| pos.x)
        .collect();
    let verticals = drawn
        .segments
        .iter()
        .filter(|(points, _)| {
            points[0].x == points[1].x && (points[1].y - points[0].y).abs() > 100.0
        })
        .map(|(points, _)| points[0].x)
        .collect();
    (labels, verticals)
}

#[test]
fn the_time_axis_and_its_grid_run_on_past_the_newest_bar() {
    // Panned until about half the plot is empty.
    let mut harness = zoomed(100, -50.0);
    let (labels, verticals) = time_axis_xs(&mut harness);
    let newest = newest_bar_x(&harness);
    let plot = harness.card.probe.expect("a frame was drawn").plot;
    let ahead: Vec<f32> = labels.iter().copied().filter(|x| *x > newest).collect();
    assert!(ahead.len() >= 2, "newest at {newest}, labels {labels:?}");
    assert!(
        labels
            .iter()
            .any(|x| *x > plot.right() - plot.width() / 4.0),
        "up to the right edge: {labels:?}"
    );
    for x in ahead {
        assert!(
            verticals.iter().any(|line| (line - x).abs() < 6.0),
            "no grid line at {x}: {verticals:?}"
        );
    }
}

/// Zoomed far out, a plot is wider than a step of slots: only the empty ones on screen are worked
/// out, not as many as the plot holds, which at a hundred thousand bars stalled a frame.
#[test]
fn the_times_projected_follow_the_empty_slots_on_screen() {
    let projected = |right_offset| {
        let mut harness = zoomed(300, right_offset);
        harness.draw();
        harness
            .card
            .time_axis
            .lock()
            .expect("the cache")
            .projected()
    };
    assert_eq!(projected(100.0), 256, "scrolled back into history");
    assert_eq!(projected(0.0), 256, "the right margin alone");
    assert_eq!(projected(-298.0), 512, "all but two bars scrolled away");
}

/// What the other charts of a workspace are told, and what a drawing anchored there stores: past
/// the newest bar both are the times the axis names, on a stock across Christmas.
#[test]
fn a_place_past_the_newest_bar_is_the_same_time_to_the_axis_the_sync_and_a_drawing() {
    use degenview_market_core::market::bucket::{Calendar, Grid};
    let calendar = Calendar {
        grid: Grid::UsEquities,
        timeframe: Timeframe::DAY_1,
    };
    // Midnight UTC of Wednesday 2026-12-23: the 24th trades, then Christmas and a weekend.
    let newest = 20_810 * 24 * HOUR;
    let mut harness = Harness::new(ChartCanvas::default());
    harness.source = DataSource::Yahoo;
    harness.card.set_timeframe(Timeframe::DAY_1);
    harness.candles = series(60)
        .into_iter()
        .enumerate()
        .map(|(index, candle)| {
            let open = calendar.after(newest, index as f64 - 59.0);
            Kline {
                open_time: open,
                close_time: open + 24 * HOUR - 1,
                ..candle
            }
        })
        .collect();
    harness.card.viewport.horizontal.right_offset = -30.0;
    harness.draw();
    let probe = harness.card.probe.expect("a frame was drawn");
    // The middle of the second empty slot.
    let index = harness.candles.len() + 1 - probe.start;
    let x = probe.plot.left() + probe.slot_width * (index as f32 + 0.5 + probe.lead);
    harness.pointer = Some(Pos2::new(x, probe.plot.center().y));
    let (_, pointer) = harness.draw();

    let monday = calendar.after(newest, 2.0);
    assert_eq!(
        monday,
        newest + 5 * 24 * HOUR,
        "past the holiday and weekend"
    );
    let shared = pointer.hover_time.expect("a time to share").from;
    assert!(
        (monday..calendar.after(newest, 3.0)).contains(&shared),
        "{shared} is not in Monday's slot"
    );
    let anchor = pointer.hover_anchor.expect("a place for a drawing");
    assert_eq!(anchor.time_ms, monday);
}

#[test]
fn hover_crosshair_snaps_to_candles_when_drawing_with_magnet_or_command() {
    let mut harness = zoomed(100, 0.0);
    harness.draw();
    let view = harness.card.drawn.clone().expect("drawn view");
    let scale = view.scale();
    let plot_top = view.plot.top() + view.top_inset;
    let slot = (view.start..view.end)
        .find(|&i| scale.y(harness.candles[i].high) - 8.0 > plot_top + 4.0)
        .expect("visible bar with room above its high");
    let bar_high = harness.candles[slot].high;
    let x = view.slots().centre(slot as f64);
    // 8 px above the bar's high (within WEAK_RADIUS = 20 px, strictly above all OHLC prices).
    let y_above_high = scale.y(bar_high) - 8.0;
    let raw_price = scale.price(y_above_high);
    assert!(raw_price > bar_high);
    harness.pointer = Some(Pos2::new(x, y_above_high));

    // Resting Cursor + Ctrl held: crosshair stays at the raw pointer price.
    harness.tool = crate::model::Tool::Cursor;
    harness.modifiers = egui::Modifiers::COMMAND;
    let (_, pointer) = harness.draw();
    assert_eq!(pointer.hover_level, Some(HoverLevel::Price(raw_price)));

    // Armed Rectangle + Ctrl held (Magnet Off -> Weak): crosshair snaps to the bar's high before clicking.
    harness.tool = crate::model::Tool::Rectangle;
    let (_, pointer) = harness.draw();
    assert_eq!(pointer.hover_level, Some(HoverLevel::Price(bar_high)));
    assert_eq!(pointer.hover_anchor.map(|a| a.price), Some(bar_high));

    // Armed Rectangle + Strong Magnet + Ctrl held: Ctrl turns it off back to raw pointer price.
    harness.magnet = MagnetMode::Strong;
    let (_, pointer) = harness.draw();
    assert_eq!(pointer.hover_level, Some(HoverLevel::Price(raw_price)));

    // Armed Rectangle + Strong Magnet + Shift: the click would hold the magnet off, so the crosshair does too.
    harness.modifiers = egui::Modifiers::SHIFT;
    let (_, pointer) = harness.draw();
    assert_eq!(pointer.hover_level, Some(HoverLevel::Price(raw_price)));

    // Armed Freehand Brush + Strong Magnet: never snaps.
    harness.modifiers = egui::Modifiers::NONE;
    harness.tool = crate::model::Tool::Brush;
    let (_, pointer) = harness.draw();
    assert_eq!(pointer.hover_level, Some(HoverLevel::Price(raw_price)));
}

#[test]
fn a_price_based_charts_time_axis_ends_at_its_newest_bar() {
    let mut harness = zoomed(100, -50.0);
    harness.card.appearance_mut().style.chart_type = ChartType::Renko;
    let (labels, _) = time_axis_xs(&mut harness);
    let newest = newest_bar_x(&harness);
    assert!(
        labels.iter().all(|x| *x <= newest + 1.0),
        "newest at {newest}, labels {labels:?}"
    );
}

/// A chart panned into the empty space, with its own crosshair there: whether the time under it
/// is named.
fn names_the_time_ahead(mut harness: Harness) -> bool {
    // Of a hundred slots, in the middle of one and not on the edge between two.
    const FRACTION: f64 = 0.905;
    harness.crosshair = Some(CrosshairInfo {
        frozen: false,
        owner_id: 1,
        x_fraction: FRACTION,
        time: None,
        level: None,
    });
    let (drawn, _) = harness.draw();
    let probe = harness.card.probe.expect("a frame was drawn");
    let x = probe.plot.left() + probe.plot.width() * FRACTION as f32;
    let slot = probe.start as i64
        + ((x - probe.plot.left()) / probe.slot_width - probe.lead).floor() as i64;
    assert!(slot >= harness.candles.len() as i64, "slot {slot} is empty");
    let wanted = crate::ui::chart::time_tag::text(
        slot * HOUR,
        harness.card.timeframe,
        DataSource::Binance.market_grid("X"),
        MomentFormat::default(),
    );
    drawn.texts.iter().any(|(_, text, _)| *text == wanted)
}

#[test]
fn the_crosshair_names_the_time_past_the_newest_bar() {
    assert!(names_the_time_ahead(zoomed(100, -50.0)));
}

/// Oanda's markets shut for the weekend, which no calendar here counts: naming times ahead at the
/// bars' average spacing would put candles into the closure.
#[test]
fn a_chart_without_a_bar_calendar_names_no_time_past_its_newest_bar() {
    let oanda = || {
        let mut harness = zoomed(100, -50.0);
        harness.source = DataSource::Oanda;
        harness
    };
    let mut harness = oanda();
    let (labels, _) = time_axis_xs(&mut harness);
    let newest = newest_bar_x(&harness);
    assert!(!labels.is_empty());
    assert!(
        labels.iter().all(|x| *x <= newest + 1.0),
        "newest at {newest}, labels {labels:?}"
    );
    assert!(!names_the_time_ahead(oanda()));
}

#[test]
fn a_dashed_grid_breaks_into_pieces() {
    let mut solid = Harness::new(ChartCanvas::default());
    let mut dashed_canvas = ChartCanvas::default();
    dashed_canvas.horizontal_grid.dash = LineDash::Dashed;
    let mut dashed = Harness::new(dashed_canvas);
    let (solid_drawn, _) = solid.draw();
    let (dashed_drawn, _) = dashed.draw();
    assert!(dashed_drawn.segments.len() > solid_drawn.segments.len() + 20);
}

// MARK: Scales

// MARK: Margins

fn plot_of(card: &ChartCard, candles: &[Kline]) -> (Rect, View) {
    let plot = Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0));
    let view = card
        .view(
            card.framing(),
            candles,
            (plot, 0.0),
            PriceScaleMode::Regular,
            ChartType::Candles,
        )
        .expect("a view");
    (plot, view)
}

#[test]
fn the_top_and_bottom_margins_place_the_data_by_their_share_of_the_plot() {
    let mut canvas = ChartCanvas::default();
    canvas.margins = ChartMargins {
        top: 20,
        bottom: 10,
        right: 0,
    };
    let mut card = ChartCard::default();
    card.appearance_mut().canvas = canvas;
    let candles = series(100);
    let (plot, view) = plot_of(&card, &candles);
    let shown = &candles[view.start..view.end];
    let high = shown.iter().map(|bar| bar.high).fold(f64::MIN, f64::max);
    let low = shown.iter().map(|bar| bar.low).fold(f64::MAX, f64::min);
    let top_gap = view.scale.y(high) - plot.top();
    let bottom_gap = plot.bottom() - view.scale.y(low);
    assert!((top_gap - 80.0).abs() < 0.5, "20% of 400: {top_gap}");
    assert!((bottom_gap - 40.0).abs() < 0.5, "10% of 400: {bottom_gap}");
}

#[test]
fn the_margins_follow_the_chart_whatever_its_type_or_scale() {
    for chart_type in [ChartType::Candles, ChartType::Line, ChartType::Area] {
        for log in [false, true] {
            let mut card = ChartCard::default();
            card.appearance_mut().canvas.margins = ChartMargins {
                top: 25,
                bottom: 15,
                right: 0,
            };
            card.set_chart_type(chart_type);
            let candles = series(100);
            let plot = Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0));
            let view = card
                .view(
                    card.framing(),
                    &candles,
                    (plot, 0.0),
                    PriceScaleMode::from_log_flag(log),
                    chart_type,
                )
                .expect("a view");
            let (low, high) = card.value_range(&candles[view.start..view.end], chart_type);
            let (top, bottom) = (view.scale.y(high), view.scale.y(low));
            assert!(
                (top - 100.0).abs() < 0.6 && (bottom - 340.0).abs() < 0.6,
                "{chart_type:?} log {log}: {top} {bottom}"
            );
        }
    }
}

#[test]
fn the_scale_reaches_the_wicks_that_are_drawn_when_a_bar_stops_short_of_its_open() {
    let card = ChartCard::default();
    let bar = |open, high, low, close| Kline {
        open,
        high,
        low,
        close,
        ..series(1)[0]
    };
    // Open above the high, close below the low: the wick is drawn out to both.
    let shown = [
        bar(110.0, 105.0, 95.0, 90.0),
        bar(100.0, 101.0, 99.0, 100.0),
    ];
    assert_eq!(card.value_range(&shown, ChartType::Candles), (90.0, 110.0));
    assert_eq!(card.value_range(&shown, ChartType::Bars), (90.0, 110.0));
}

#[test]
fn the_scale_of_a_line_chart_takes_in_the_wicks_that_high_and_low_marks() {
    let mut card = ChartCard::default();
    card.set_chart_type(ChartType::Line);
    let mut candles = series(100);
    candles[98].high = 10_000.0;
    let plot = Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0));
    let maximum = |card: &ChartCard| {
        card.view(
            card.framing(),
            &candles,
            (plot, 0.0),
            PriceScaleMode::Regular,
            ChartType::Line,
        )
        .expect("a view")
        .scale
        .maximum
    };
    assert!(maximum(&card) < 10_000.0, "a line follows the closes");
    for (label, line) in [(true, false), (false, true)] {
        let canvas = &mut card.appearance_mut().canvas;
        (canvas.high_low_label, canvas.high_low_line) = (label, line);
        assert!(maximum(&card) > 10_000.0, "label {label}, line {line}");
    }
}

#[test]
fn the_last_price_follows_the_charts_reference_for_up_and_down() {
    // The last bar closes above its open but below the bar before it.
    let mut candles = series(40);
    let before = candles[38].close;
    let last = candles.last_mut().expect("a bar");
    last.close = before - 1.0;
    last.open = before - 3.0;
    for (by_previous_close, rising) in [(true, false), (false, true)] {
        let mut harness = Harness::new(ChartCanvas::default());
        harness.candles = candles.clone();
        harness
            .card
            .chart_style_mut()
            .candles
            .color_by_previous_close = by_previous_close;
        let colors = harness
            .card
            .bar_colors(ChartType::Candles, Color32::BLACK, Color32::WHITE);
        let (up, down) = (colors.up, colors.down);
        let (drawn, _) = harness.draw();
        let tag = |color| {
            drawn
                .rects
                .iter()
                .any(|(rect, fill)| rect.min.x > SIZE.x - 90.0 && *fill == color)
        };
        assert_eq!(tag(up), rising, "by previous close: {by_previous_close}");
        assert_eq!(tag(down), !rising, "by previous close: {by_previous_close}");
    }
}

/// White candles with a black outline on a white chart, and black ones on a black chart: the last
/// price's line and tag were drawn in the body's colour.
#[test]
fn the_last_price_is_seen_whatever_the_candles_are_filled_with() {
    let white = [255, 255, 255, 255];
    let black = [0, 0, 0, 255];
    let (blue, orange) = ([30, 90, 220, 255], [230, 120, 20, 255]);
    let opaque = |[r, g, b, _]: [u8; 4]| Color32::from_rgb(r, g, b);
    for (background, ink) in [(white, black), (black, white)] {
        for rising in [true, false] {
            let tag = |change: &dyn Fn(&mut crate::model::chart::kind::CandleSettings)| {
                let mut canvas = ChartCanvas::default();
                canvas.background.solid = Some(background);
                canvas.scales.text_color = Some(ink);
                let mut harness = Harness::new(canvas);
                let last = harness.candles.last_mut().expect("a bar");
                last.close = last.open + if rising { 1.0 } else { -1.0 };
                let candles = &mut harness.card.chart_style_mut().candles;
                candles.up_body = Some(background);
                candles.down_body = Some(background);
                change(candles);
                let (drawn, _) = harness.draw();
                drawn
                    .rects
                    .iter()
                    .filter(|(rect, _)| rect.min.x > SIZE.x - 90.0 && rect.height() < 60.0)
                    .map(|(_, fill)| *fill)
                    .collect::<Vec<_>>()
            };
            let side = if rising { blue } else { orange };
            let outlined = tag(&|candles| {
                candles.up_border = Some(blue);
                candles.down_border = Some(orange);
            });
            assert!(outlined.contains(&opaque(side)), "border: {outlined:?}");
            assert!(!outlined.contains(&opaque(background)), "{outlined:?}");
            let wicks = tag(&|candles| {
                candles.border = false;
                candles.up_border = Some(ink);
                candles.down_border = Some(ink);
                candles.up_wick = Some(blue);
                candles.down_wick = Some(orange);
            });
            assert!(wicks.contains(&opaque(side)), "wick: {wicks:?}");
            let unseen = tag(&|candles| {
                candles.up_border = Some(background);
                candles.down_border = Some(background);
                candles.up_wick = Some(background);
                candles.down_wick = Some(background);
            });
            assert!(unseen.contains(&opaque(ink)), "text: {unseen:?}");
            let chosen = tag(&|candles| {
                candles.up_body = Some(blue);
                candles.down_body = Some(orange);
                candles.up_border = Some(ink);
                candles.down_border = Some(ink);
            });
            assert!(chosen.contains(&opaque(side)), "body: {chosen:?}");
        }
    }
}

/// A clear backdrop shows the theme's chart surface, so that is what a bar's colour has to stand
/// out from.
#[test]
fn a_clear_backdrop_is_judged_by_the_surface_under_it() {
    let [r, g, b, _] = theme::chart_surface().to_array();
    let surface = [r, g, b, 255];
    let border = [230, 120, 20, 255];
    let mut canvas = ChartCanvas::default();
    canvas.background.solid = Some([255, 255, 255, 0]);
    let mut harness = Harness::new(canvas);
    let candles = &mut harness.card.chart_style_mut().candles;
    (candles.up_body, candles.down_body) = (Some(surface), Some(surface));
    (candles.up_border, candles.down_border) = (Some(border), Some(border));
    let (drawn, _) = harness.draw();
    let [r, g, b, _] = border;
    assert!(
        drawn.rects.iter().any(|(rect, fill)| {
            rect.min.x > SIZE.x - 90.0 && *fill == Color32::from_rgb(r, g, b)
        }),
        "the tag takes the border's colour"
    );
}

#[test]
fn margins_never_change_what_is_drawn_or_scanned() {
    // The prices the scale spans differ; the candles do not.
    let candles = series(100);
    let mut tight = ChartCard::default();
    tight.appearance_mut().canvas.margins = ChartMargins {
        top: 0,
        bottom: 0,
        right: 0,
    };
    let mut roomy = ChartCard::default();
    roomy.appearance_mut().canvas.margins = ChartMargins {
        top: 40,
        bottom: 40,
        right: 0,
    };
    let (_, a) = plot_of(&tight, &candles);
    let (_, b) = plot_of(&roomy, &candles);
    assert!(b.scale.maximum > a.scale.maximum && b.scale.minimum < a.scale.minimum);
    assert_eq!((a.start, a.end), (b.start, b.end));
}

#[test]
fn the_right_margin_keeps_free_slots_after_the_newest_bar_at_the_current_spacing() {
    let candles = series(300);
    let mut card = ChartCard::default();
    card.appearance_mut().canvas.margins.right = 10;
    let (plot, view) = plot_of(&card, &candles);
    assert!(
        (view.slot_width - 600.0 / 130.0).abs() < 1e-4,
        "{}",
        view.slot_width
    );
    let newest_x = plot.left() + view.slot_width * (299.0 - view.start as f32 + 0.5 + view.lead);
    assert!((plot.right() - newest_x - 10.5 * view.slot_width).abs() < 0.01);
    // No margin: the newest bar sits at the edge, and the spacing is wider.
    card.appearance_mut().canvas.margins.right = 0;
    let (_, flush) = plot_of(&card, &candles);
    assert!(flush.slot_width > view.slot_width);
}

#[test]
fn the_right_margin_holds_while_scrolling_and_zooming() {
    let candles = series(300);
    let mut card = ChartCard::default();
    card.appearance_mut().canvas.margins.right = 10;
    let (_, rest) = plot_of(&card, &candles);
    card.viewport.horizontal.right_offset = 4.0;
    let (_, scrolled) = plot_of(&card, &candles);
    assert_eq!(
        rest.slot_width, scrolled.slot_width,
        "spacing is steady while scrolling"
    );
    assert_eq!(scrolled.end, 300, "the margin still shows empty slots");
    card.viewport.horizontal.right_offset = 50.0;
    let (_, back) = plot_of(&card, &candles);
    assert_eq!(back.end, 260);
    assert_eq!(rest.slot_width, back.slot_width);
    card.viewport.horizontal.visible = 60;
    card.viewport.horizontal.right_offset = 0.0;
    let (_, zoomed) = plot_of(&card, &candles);
    assert!((zoomed.slot_width - 600.0 / 70.0).abs() < 1e-4);
}

#[test]
fn a_margin_with_few_candles_and_a_flat_series_still_draws() {
    for count in [0usize, 1, 2, 5] {
        let mut harness = Harness::new(ChartCanvas::default());
        harness.candles = series(count);
        let (drawn, _) = harness.draw();
        assert!(
            drawn
                .segments
                .iter()
                .all(|(points, _)| points.iter().all(|p| p.is_finite()))
        );
    }
    let mut harness = Harness::new(ChartCanvas::default());
    harness.candles = (0..50)
        .map(|index| Kline {
            open_time: index * HOUR,
            close_time: (index + 1) * HOUR - 1,
            open: 5.0,
            high: 5.0,
            low: 5.0,
            close: 5.0,
            volume: 1.0,
        })
        .collect();
    let (drawn, _) = harness.draw();
    assert!(
        drawn
            .segments
            .iter()
            .all(|(points, _)| points.iter().all(|p| p.is_finite()))
    );
    assert!(drawn.texts.iter().all(|(pos, ..)| pos.is_finite()));
}

// MARK: Watermark

fn watermarks(drawn: &Drawn) -> Vec<&(Pos2, String, f32)> {
    drawn
        .texts
        .iter()
        .filter(|(_, text, size)| *size >= 16.0 && text.contains("BTC"))
        .collect()
}

#[test]
fn the_watermark_follows_its_mode_and_the_replay() {
    for (mode, replaying, shown) in [
        (WatermarkMode::Hidden, false, false),
        (WatermarkMode::Hidden, true, false),
        (WatermarkMode::Symbol, false, true),
        (WatermarkMode::Symbol, true, true),
        (WatermarkMode::Replay, false, false),
        (WatermarkMode::Replay, true, true),
    ] {
        let mut canvas = ChartCanvas::default();
        canvas.watermark.mode = mode;
        canvas.watermark.color = Some([255, 255, 255, 40]);
        let mut harness = Harness::new(canvas);
        harness.replay_active = replaying;
        let (drawn, _) = harness.draw();
        assert_eq!(
            !watermarks(&drawn).is_empty(),
            shown,
            "{mode:?} replay {replaying}"
        );
    }
}

#[test]
fn the_watermark_names_the_market_timeframe_and_source_and_sits_behind_the_candles() {
    let mut canvas = ChartCanvas::default();
    canvas.watermark.mode = WatermarkMode::Symbol;
    let mut harness = Harness::new(canvas);
    let (shapes, _) = harness.frame();
    let (shapes, _) = {
        let _ = shapes;
        harness.frame()
    };
    let order: Vec<(usize, String)> = shapes
        .iter()
        .enumerate()
        .flat_map(|(index, clipped)| {
            let mut one = Drawn::default();
            collect(&clipped.shape, &mut one);
            one.texts.into_iter().map(move |(_, text, _)| (index, text))
        })
        .collect();
    let drawn = gather(&shapes);
    let title = watermarks(&drawn);
    assert_eq!(title.len(), 1);
    assert!(
        drawn
            .texts
            .iter()
            .any(|(_, text, _)| text.contains("1h") && text.contains("Binance")),
        "{:?}",
        drawn
            .texts
            .iter()
            .map(|(_, text, _)| text)
            .collect::<Vec<_>>()
    );
    // It is painted before the first candle, i.e. behind the series.
    let watermark_at = order
        .iter()
        .position(|(_, text)| text.contains("BTC"))
        .expect("drawn");
    let candle_at = shapes
        .iter()
        .position(|clipped| {
            matches!(&clipped.shape, Shape::Rect(rect) if rect.fill == Color32::from_rgb(8, 153, 129)
                || rect.fill == Color32::from_rgb(242, 54, 69))
        })
        .expect("candles are drawn");
    let watermark_shape = order[watermark_at].0;
    assert!(
        watermark_shape < candle_at,
        "{watermark_shape} vs {candle_at}"
    );
}

// MARK: DegenView mark

/// The marks in the panes' corners: the only pictures a chart without its header has.
fn brand_marks(drawn: &Drawn) -> &[Pos2] {
    &drawn.pictures
}

#[test]
fn the_degenview_mark_stands_in_the_price_charts_bottom_left_corner_over_the_bars() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.frame();
    let (shapes, _) = harness.frame();
    let marks: Vec<usize> = shapes
        .iter()
        .enumerate()
        .filter(|(_, clipped)| {
            let mut one = Drawn::default();
            collect(&clipped.shape, &mut one);
            !brand_marks(&one).is_empty()
        })
        .map(|(index, _)| index)
        .collect();
    assert_eq!(marks.len(), 1, "one mark");
    let drawn = gather(&shapes);
    let at = brand_marks(&drawn)[0];
    let body = harness.card.body_rect;
    assert!(
        at.x < body.left() + 120.0 && at.y > body.center().y && at.y < body.bottom(),
        "{at:?} in {body:?}"
    );
    // After the first candle, so over the bars.
    let first_candle = shapes
        .iter()
        .position(|clipped| {
            matches!(&clipped.shape, Shape::Rect(rect) if rect.fill == Color32::from_rgb(8, 153, 129)
                || rect.fill == Color32::from_rgb(242, 54, 69))
        })
        .expect("candles are drawn");
    assert!(marks[0] > first_candle, "{} vs {first_candle}", marks[0]);
}

#[test]
fn the_navigation_group_stands_in_the_middle_of_the_foot_on_the_degenview_marks_row() {
    let mut canvas = ChartCanvas::default();
    canvas.buttons.navigation = ButtonVisibility::Always;
    let mut harness = Harness::new(canvas);
    let (drawn, _) = harness.draw();
    let [mark] = brand_marks(&drawn)[..] else {
        panic!("one mark");
    };
    let pill = drawn
        .rects
        .iter()
        .map(|(rect, _)| *rect)
        .find(|rect| {
            rect.width() > 100.0
                && rect.width() < 140.0
                && rect.height() > 20.0
                && rect.height() < 30.0
        })
        .expect("the navigation group");
    // All of the mark, centred at `mark`, is left of the group in the middle of the plot.
    assert!(
        pill.left() > mark.x + 30.0 && (pill.center().y - mark.y).abs() < 6.0,
        "{pill:?} against the mark at {mark:?}"
    );
}

#[test]
fn the_navigation_group_follows_the_degenview_mark_into_the_lowest_pane() {
    let mut canvas = ChartCanvas::default();
    canvas.buttons.navigation = ButtonVisibility::Always;
    let mut harness = with_panes(canvas);
    let (drawn, _) = harness.draw();
    let [mark] = brand_marks(&drawn)[..] else {
        panic!("one mark");
    };
    let (heights, _) = pane_heights(&harness);
    let last_top = harness.card.body_rect.bottom() - heights.panes.last().copied().expect("panes");
    let pill = drawn
        .rects
        .iter()
        .map(|(rect, _)| *rect)
        .find(|rect| {
            rect.width() > 100.0
                && rect.width() < 140.0
                && rect.height() > 20.0
                && rect.height() < 30.0
                && rect.top() > last_top
        })
        .expect("the navigation group, in the lowest pane");
    assert!(
        (pill.center().y - mark.y).abs() < 6.0,
        "{pill:?} vs {mark:?}"
    );
}

#[test]
fn the_degenview_mark_moves_to_the_lowest_pane_when_scripts_have_panes() {
    let mut harness = with_panes(ChartCanvas::default());
    let (drawn, _) = harness.draw();
    let marks = brand_marks(&drawn);
    assert_eq!(marks.len(), 1, "one mark, not one per pane");
    let (heights, _) = pane_heights(&harness);
    let last = heights.panes.last().copied().expect("two panes");
    let last_top = harness.card.body_rect.bottom() - last;
    assert!(
        marks[0].y > last_top && marks[0].y < harness.card.body_rect.bottom(),
        "{:?} not in the last pane from {last_top}",
        marks[0]
    );
}

// MARK: Crosshair

/// A chart drawn with another chart's crosshair at `time`: the time its vertical line lies at,
/// `None` when it draws none.
fn crosshair_time_on(mut harness: Harness, time: Option<f64>) -> Option<f64> {
    let colour = Color32::from_rgba_unmultiplied(255, 128, 0, 200);
    let canvas = &mut harness.card.appearance_mut().canvas;
    canvas.crosshair.color = Some([255, 128, 0, 200]);
    canvas.crosshair.dash = LineDash::Solid;
    harness.crosshair = Some(CrosshairInfo {
        frozen: false,
        owner_id: 99,
        x_fraction: 0.5,
        // An hour's bar of the chart sharing it.
        time: time.map(|time| BarPeriod {
            from: time as i64,
            until: time as i64 + HOUR,
            dated: false,
            opens: time as i64,
        }),
        level: Some(HoverLevel::Price(230.0)),
    });
    let (drawn, _) = harness.draw();
    let probe = harness.card.probe.expect("a frame was drawn");
    let columns: Vec<f32> = drawn
        .segments
        .iter()
        .filter(|(points, stroke)| stroke.color == colour && points[0].x == points[1].x)
        .map(|(points, _)| points[0].x)
        .collect();
    assert!(columns.len() <= 1, "one column at most: {columns:?}");
    let x = *columns.first()?;
    let slot = probe.start as f64 - f64::from(probe.lead)
        + f64::from(x - probe.plot.left()) / f64::from(probe.slot_width);
    crate::model::chart::sync::TimeAxis::new(&harness.candles).time_at(slot)
}

fn zoomed(visible: usize, right_offset: f64) -> Harness {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.card.viewport.horizontal = crate::model::chart::viewport::HorizontalViewport {
        visible,
        right_offset,
    };
    harness
}

#[test]
fn the_crosshair_column_jumps_from_the_middle_of_a_bar_to_the_next() {
    let colour = Color32::from_rgba_unmultiplied(255, 128, 0, 200);
    let mut harness = zoomed(40, 0.0);
    let canvas = &mut harness.card.appearance_mut().canvas;
    canvas.crosshair.color = Some([255, 128, 0, 200]);
    canvas.crosshair.dash = LineDash::Solid;
    harness.draw();
    let probe = harness.card.probe.expect("a frame was drawn");
    let middle = |slot: f32| probe.plot.left() + probe.slot_width * (slot + 0.5 + probe.lead);
    // The column drawn for a pointer `slot` bar slots past the first bar drawn.
    let mut column = |slot: f32| {
        let pointer = probe.plot.left() + probe.slot_width * (slot + probe.lead);
        harness.crosshair = Some(CrosshairInfo {
            frozen: false,
            owner_id: 1,
            x_fraction: f64::from((pointer - probe.plot.left()) / probe.plot.width()),
            time: None,
            level: None,
        });
        let (drawn, _) = harness.draw();
        drawn
            .segments
            .iter()
            .find(|(points, stroke)| stroke.color == colour && points[0].x == points[1].x)
            .map(|(points, _)| points[0].x)
            .expect("a column")
    };
    // Anywhere over a bar's slot, on a bar or in the empty space past the newest.
    for bar in [10.0, 41.0] {
        let drawn = [column(bar + 0.05), column(bar + 0.5), column(bar + 0.95)];
        assert_eq!(drawn, [drawn[0]; 3]);
        assert!((drawn[0] - middle(bar)).abs() <= 1.0, "{drawn:?}");
        assert!((column(bar + 1.05) - middle(bar + 1.0)).abs() <= 1.0);
    }
}

#[test]
fn charts_of_any_zoom_draw_the_shared_crosshair_at_the_same_time() {
    let shared = 260.0 * HOUR as f64 + HOUR as f64 / 4.0;
    // The column stands on the bar holding that instant: its middle.
    let wanted = 260.5 * HOUR as f64;
    for harness in [zoomed(60, 0.0), zoomed(200, 30.0), zoomed(120, 45.5)] {
        let drawn = crosshair_time_on(harness, Some(shared)).expect("a column");
        // The line is snapped to a pixel, up to a fifth of a bar at the widest zoom.
        assert!(
            (drawn - wanted).abs() < HOUR as f64 / 5.0,
            "{drawn} is not {wanted}"
        );
    }
}

#[test]
fn a_crosshair_time_off_the_screen_or_unknown_draws_no_column() {
    assert_eq!(
        crosshair_time_on(zoomed(60, 0.0), Some(100.0 * HOUR as f64)),
        None
    );
    assert_eq!(crosshair_time_on(zoomed(60, 0.0), None), None);
}

/// An hour's candle shared by a time-based chart, as `crosshair_column` takes it.
fn shared_hour(hour: i64) -> BarPeriod {
    BarPeriod {
        from: hour * HOUR,
        until: (hour + 1) * HOUR,
        dated: false,
        opens: hour * HOUR,
    }
}

/// Price-based bars dated on hours 3, 7 (two of one candle, a millisecond apart) and 11. The
/// first covers one candle, as a brick does; the last runs on, as a Kagi segment can.
fn bricks() -> Vec<Kline> {
    [
        (3 * HOUR, 4 * HOUR),
        (7 * HOUR, 8 * HOUR),
        (7 * HOUR + 1, 8 * HOUR),
        (11 * HOUR, 16 * HOUR),
    ]
    .into_iter()
    .map(|(open_time, end)| Kline {
        open_time,
        close_time: end - 1,
        open: 1.0,
        high: 1.0,
        low: 1.0,
        close: 1.0,
        volume: 0.0,
    })
    .collect()
}

#[test]
fn a_price_based_chart_marks_the_first_bar_dated_at_or_after_the_shared_time() {
    let mut harness = zoomed(60, 0.0);
    harness.card.appearance_mut().style.chart_type = ChartType::Renko;
    let bars = bricks();
    let market = ("BTCUSDT", DataSource::Binance);
    let slot = |hour| {
        harness
            .card
            .shared_slot(market, &bars, shared_hour(hour))
            .expect("a slot")
    };
    // On a bar's own date, and between two dates, where the next one is marked.
    assert_eq!([slot(3), slot(4), slot(8), slot(11)], [0.0, 1.0, 3.0, 3.0]);
    // Of one candle's two bars, the first.
    assert_eq!(slot(7), 1.0);
    // Past the newest date, one empty slot per candle, even while that bar still covers them.
    assert_eq!([slot(12), slot(14)], [4.0, 6.0]);
    // Older than every bar is off the left of them.
    assert!(slot(1) < 0.0);
}

#[test]
fn a_price_based_chart_shares_the_time_of_the_bar_under_the_pointer() {
    let mut harness = zoomed(60, 0.0);
    harness.card.appearance_mut().style.chart_type = ChartType::Renko;
    let mut bars = bricks();
    let market = ("BTCUSDT", DataSource::Binance);
    let shared = |bars: &[Kline], at: f64| harness.card.shared_period(market, bars, at);
    let from = |bars: &[Kline], at: f64| shared(bars, at).map(|period| period.from);
    assert_eq!(from(&bars, 0.5), Some(3 * HOUR));
    // Past the newest bar, the market's candles after the one that dates it.
    assert_eq!(
        [from(&bars, 4.5), from(&bars, 5.5)],
        [Some(12 * HOUR), Some(13 * HOUR)]
    );
    assert_eq!(from(&bars, -0.5), None);
    // A bar's time finds that bar again on a chart of the same bars; the second bar of one
    // candle shares that candle's time, so it finds the first.
    let found: Vec<_> = (0..bars.len())
        .map(|index| {
            let period = shared(&bars, index as f64 + 0.5).expect("a time");
            harness.card.shared_slot(market, &bars, period)
        })
        .collect();
    assert_eq!(found, [Some(0.0), Some(1.0), Some(1.0), Some(3.0)]);
    // A bar still forming is dated all the same, and counted on from.
    bars.last_mut().expect("bars").close_time = UNCONFIRMED_CLOSE_TIME;
    assert_eq!(from(&bars, 4.5), Some(12 * HOUR));
    assert_eq!(
        harness.card.shared_slot(market, &bars, shared_hour(14)),
        Some(6.0)
    );
}

#[test]
fn a_price_based_chart_draws_the_shared_column() {
    let mut renko = zoomed(120, 0.0);
    renko.card.appearance_mut().style.chart_type = ChartType::Renko;
    assert!(crosshair_time_on(renko, Some(290.0 * HOUR as f64)).is_some());
}

#[test]
fn a_price_based_chart_still_draws_its_own_column_under_the_pointer() {
    let mut renko = Harness::new(ChartCanvas::default());
    renko.card.appearance_mut().style.chart_type = ChartType::Renko;
    renko.crosshair = Some(CrosshairInfo {
        frozen: false,
        owner_id: 1,
        x_fraction: 0.5,
        time: None,
        level: Some(HoverLevel::Price(230.0)),
    });
    let (drawn, _) = renko.draw();
    let own = Color32::from_gray(135).gamma_multiply(0.6);
    assert!(
        drawn
            .segments
            .iter()
            .any(|(points, stroke)| stroke.color == own && points[0].y == points[1].y),
        "the price line of the pointer's own chart"
    );
}

#[test]
fn a_chart_reports_the_time_of_the_bar_under_its_pointer() {
    let mut harness = zoomed(100, 20.0);
    harness.draw();
    let probe = harness.card.probe.expect("a frame was drawn");
    let at = Pos2::new(
        probe.plot.left() + probe.plot.width() * 0.5,
        probe.plot.top() + 200.0,
    );
    harness.pointer = Some(at);
    let (_, pointer) = harness.draw();
    let slot = probe.start as f64 - f64::from(probe.lead)
        + f64::from(at.x - probe.plot.left()) / f64::from(probe.slot_width);
    let time = pointer.hover_time.expect("a time");
    // The bar under the pointer, as it opens: not a place between two bars.
    let from = slot.floor() as i64 * HOUR;
    assert_eq!(
        time,
        BarPeriod {
            from,
            until: from + HOUR,
            dated: false,
            opens: from
        }
    );

    // A price-based chart's bar is dated by the candle it opens on.
    harness.card.appearance_mut().style.chart_type = ChartType::Kagi;
    harness.draw();
    let (_, pointer) = harness.draw();
    let bars = harness
        .card
        .constructed_bars(&harness.candles, ("BTCUSDT", harness.source))
        .expect("built bars");
    let from = pointer.hover_time.expect("a time").from;
    assert!(bars.iter().any(|bar| bar.open_time == from), "{from}");
}

#[test]
fn the_ohlc_readout_hides_without_touching_the_crosshair() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.crosshair = Some(CrosshairInfo {
        frozen: false,
        owner_id: 1,
        x_fraction: 0.5,
        time: None,
        level: Some(HoverLevel::Price(230.0)),
    });
    let crosshair_lines = |drawn: &Drawn| {
        let colour = Color32::from_gray(135).gamma_multiply(0.6);
        drawn
            .segments
            .iter()
            .filter(|(_, stroke)| stroke.color == colour)
            .count()
    };
    let readout = |drawn: &Drawn| {
        ["O ", "H ", "L ", "C "]
            .into_iter()
            .filter(|label| {
                drawn
                    .texts
                    .iter()
                    .any(|(_, text, _)| text.starts_with(label))
            })
            .count()
    };
    let (shown, _) = harness.draw();
    assert_eq!(readout(&shown), 4, "open, high, low and close are drawn");

    harness.card.appearance_mut().canvas.ohlc_readout = false;
    let (hidden, _) = harness.draw();
    assert_eq!(readout(&hidden), 0, "the values box is gone");
    assert_eq!(
        crosshair_lines(&hidden),
        crosshair_lines(&shown),
        "the crosshair is unchanged"
    );
    assert!(
        hidden.texts.iter().any(|(_, text, _)| !text.is_empty()),
        "the axis tags still draw"
    );
}

#[test]
fn each_cursor_keeps_only_its_own_parts_of_the_crosshair() {
    use crate::model::CursorMode;
    let line = Color32::from_gray(135).gamma_multiply(0.6);
    let tag = Color32::from_gray(79);
    let readout = |drawn: &Drawn| {
        ["O ", "H ", "L ", "C "].into_iter().all(|label| {
            drawn
                .texts
                .iter()
                .any(|(_, text, _)| text.starts_with(label))
        })
    };
    for (mode, lines, tags) in [
        (CursorMode::Cross, true, true),
        (CursorMode::Dot, false, true),
        (CursorMode::Arrow, false, false),
    ] {
        let mut harness = Harness::new(ChartCanvas::default());
        harness.card.set_cursor_mode(mode);
        harness.crosshair = Some(CrosshairInfo {
            frozen: false,
            owner_id: 1,
            x_fraction: 0.5,
            time: None,
            level: Some(HoverLevel::Price(230.0)),
        });
        let (drawn, _) = harness.draw();
        let drawn_lines = drawn
            .segments
            .iter()
            .filter(|(_, stroke)| stroke.color == line)
            .count();
        // The plus button wears the tags' colour and comes and goes with them.
        let button = harness.card.plus.as_ref().map(|plus| plus.rect);
        assert_eq!(button.is_some(), tags, "{mode:?} plus button");
        let drawn_tags = drawn
            .rects
            .iter()
            .filter(|(rect, fill)| *fill == tag && Some(*rect) != button)
            .count();
        assert_eq!(drawn_lines > 0, lines, "{mode:?} lines: {drawn_lines}");
        assert_eq!(drawn_tags, if tags { 2 } else { 0 }, "{mode:?} tags");
        assert!(readout(&drawn), "{mode:?} still names the bar");
    }
}

#[test]
fn the_demonstration_marks_are_painted_over_the_chart_and_its_background() {
    use crate::model::CursorMode;
    // Every shape of the frame, in painting order.
    fn flat(shape: &Shape, out: &mut Vec<Shape>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| flat(shape, out)),
            other => out.push(other.clone()),
        }
    }
    let marked = |harness: &mut Harness| -> Vec<Shape> {
        let mut all = Vec::new();
        for clipped in harness.frame().0 {
            flat(&clipped.shape, &mut all);
        }
        all
    };
    let mut harness = Harness::new(ChartCanvas::default());
    let id = harness.card.add_pine_instance(
        None,
        "Ground",
        "//@version=6\nindicator(\"Ground\", overlay = true)\nbgcolor(color.new(color.red, 0))\n",
    );
    wait_for_run(&mut harness, id);
    harness.card.set_cursor_mode(CursorMode::Demonstration);
    harness.draw();
    let at = crate::model::Anchor {
        time_ms: harness.candles[250].open_time,
        price: harness.candles[250].close,
    };
    harness.card.demo.dot(at, 0.0);
    let shapes = marked(&mut harness);
    let mark = shapes
        .iter()
        .position(
            |shape| matches!(shape, Shape::Circle(circle) if circle.fill == crate::ui::kit::ORANGE),
        )
        .expect("the dot is painted");
    let candle = shapes
        .iter()
        .rposition(|shape| {
            matches!(shape, Shape::Rect(rect) if rect.fill == Color32::from_rgb(8, 153, 129)
                || rect.fill == Color32::from_rgb(242, 54, 69))
        })
        .expect("candles are painted");
    assert!(
        mark > candle,
        "the mark ({mark}) is under a candle ({candle})"
    );
    assert_eq!(
        mark,
        shapes.len() - 1,
        "nothing of the chart is painted over the mark"
    );
}

// MARK: Presentation only

#[test]
fn changing_the_canvas_never_rebuilds_the_bars_or_reruns_scripts() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.card.set_chart_type(ChartType::Renko);
    harness.draw();
    let built = harness.card.constructed.clone().expect("constructed bars");
    let revision = RunRevision::of(&harness.candles, None, 0);
    let changes: [fn(&mut ChartCanvas); 6] = [
        |canvas| canvas.background.mode = BackgroundMode::Gradient,
        |canvas| canvas.vertical_grid.visible = false,
        |canvas| canvas.scales.text_size = ScaleTextSize::Pt18,
        |canvas| canvas.margins.right = 50,
        |canvas| canvas.margins.top = 30,
        |canvas| canvas.watermark.mode = WatermarkMode::Symbol,
    ];
    for change in changes {
        change(&mut harness.card.appearance_mut().canvas);
        harness.draw();
        let now = harness.card.constructed.clone().expect("still constructed");
        assert!(Arc::ptr_eq(&built, &now), "the Renko bars were rebuilt");
    }
    assert_eq!(revision, RunRevision::of(&harness.candles, None, 0));
}

#[test]
fn every_canvas_draws_finite_geometry_on_every_chart_type_and_size() {
    let mut canvas = ChartCanvas::default();
    canvas.background.mode = BackgroundMode::Gradient;
    canvas.watermark.mode = WatermarkMode::Symbol;
    canvas.scales.text_size = ScaleTextSize::Pt18;
    canvas.margins = ChartMargins {
        top: 45,
        bottom: 35,
        right: 200,
    };
    for chart_type in ChartType::ALL {
        let mut harness = Harness::new(canvas);
        harness.card.set_chart_type(chart_type);
        let (drawn, _) = harness.draw();
        for (points, stroke) in &drawn.segments {
            assert!(
                points.iter().all(|p| p.is_finite()) && stroke.width.is_finite(),
                "{chart_type:?}"
            );
        }
        assert!(
            drawn.texts.iter().all(|(pos, ..)| pos.is_finite()),
            "{chart_type:?}"
        );
    }
}

// MARK: Buttons

#[test]
fn the_navigation_buttons_follow_their_visibility() {
    let button_texts = |visibility: ButtonVisibility, pointer: Option<Pos2>| -> bool {
        let mut canvas = ChartCanvas::default();
        canvas.buttons.navigation = visibility;
        let mut harness = Harness::new(canvas);
        harness.pointer = pointer;
        let (shapes, _) = harness.frame();
        let _ = shapes;
        for _ in 0..4 {
            harness.frame();
        }
        let (shapes, _) = harness.frame();
        // The group is a rounded pill with a border, in the middle of the plot's foot.
        let body = harness.card.body_rect;
        shapes.iter().any(|clipped| {
            matches!(&clipped.shape, Shape::Rect(rect)
                if rect.rect.width() > 100.0 && rect.rect.width() < 140.0
                    && rect.rect.height() > 20.0 && rect.rect.height() < 30.0
                    && (rect.rect.center().x - body.center().x).abs() < 100.0
                    && rect.rect.bottom() > body.center().y)
        })
    };
    let over = Some(Pos2::new(300.0, 200.0));
    assert!(button_texts(ButtonVisibility::Always, None));
    assert!(button_texts(ButtonVisibility::OnHover, over));
    assert!(!button_texts(ButtonVisibility::OnHover, None));
    assert!(!button_texts(ButtonVisibility::Never, over));
}

#[test]
fn navigation_buttons_drive_the_one_viewport() {
    let mut card = ChartCard::default();
    let total = 500;
    card.apply_navigation(NavAction::ZoomIn, total);
    assert!(card.viewport.horizontal.visible < 120);
    let zoomed_in = card.viewport.horizontal.visible;
    card.apply_navigation(NavAction::ZoomOut, total);
    assert!(card.viewport.horizontal.visible > zoomed_in);
    card.apply_navigation(NavAction::ScrollLeft, total);
    assert!(card.viewport.horizontal.right_offset > 0.0);
    let scrolled = card.viewport.horizontal.right_offset;
    card.apply_navigation(NavAction::ScrollRight, total);
    assert!(card.viewport.horizontal.right_offset < scrolled);
    card.viewport.vertical.zoom = 3.0;
    card.apply_navigation(NavAction::Reset, total);
    assert_eq!(
        (
            card.viewport.horizontal.visible,
            card.viewport.horizontal.right_offset,
            card.viewport.vertical.zoom
        ),
        (120, 0.0, 1.0)
    );
}

#[test]
fn scrolling_to_the_latest_bar_keeps_the_zoom_and_the_price_range() {
    let mut card = ChartCard::default();
    let total = 500;
    assert!(!card.latest_is_away(), "a fresh chart is on its newest bar");
    card.apply_navigation(NavAction::ZoomIn, total);
    for _ in 0..3 {
        card.apply_navigation(NavAction::ScrollLeft, total);
    }
    card.viewport.vertical.zoom = 3.0;
    let zoom = card.viewport.horizontal.visible;
    assert!(card.latest_is_away());
    card.apply_navigation(NavAction::ScrollToLatest, total);
    assert_eq!(
        (
            card.viewport.horizontal.visible,
            card.viewport.horizontal.right_offset,
            card.viewport.vertical.zoom
        ),
        (zoom, 0.0, 3.0)
    );
    assert!(!card.latest_is_away());
}

#[test]
fn the_latest_button_comes_up_when_the_newest_bar_leaves_the_plot() {
    let mut card = ChartCard::default();
    let reserved = card.reserved_slots() as f64;
    // The rule is the newest bar's centre being in the plot: a view a few bars back still shows it.
    card.viewport.horizontal.right_offset = reserved;
    assert!(!card.latest_is_away());
    card.viewport.horizontal.right_offset = reserved + 1.0;
    assert!(card.latest_is_away());
    // Dragged into the empty space until the newest bar left on the other side.
    card.viewport.horizontal.right_offset = -(card.viewport.horizontal.visible as f64);
    assert!(card.latest_is_away());
}

#[test]
fn navigation_stays_inside_the_data_and_the_zoom_limits() {
    let mut card = ChartCard::default();
    for _ in 0..40 {
        card.apply_navigation(NavAction::ZoomIn, 500);
    }
    assert_eq!(card.viewport.horizontal.visible, MIN_VISIBLE_CANDLES);
    for _ in 0..80 {
        card.apply_navigation(NavAction::ZoomOut, 500);
    }
    assert_eq!(card.viewport.horizontal.visible, 500);
    for _ in 0..80 {
        card.apply_navigation(NavAction::ScrollLeft, 500);
    }
    assert_eq!(
        card.viewport.horizontal.right_offset,
        (500 - MIN_VISIBLE_CANDLES) as f64
    );
    for _ in 0..200 {
        card.apply_navigation(NavAction::ScrollRight, 500);
    }
    assert_eq!(card.viewport.horizontal.right_offset, 0.0);
    // Too little data to scroll at all, and none of it makes the bars wider: the chart keeps the
    // bar width a deep market has instead of jumping to fit what it holds.
    let mut tiny = ChartCard::default();
    tiny.apply_navigation(NavAction::ZoomOut, 5);
    tiny.apply_navigation(NavAction::ScrollLeft, 5);
    assert_eq!(
        (
            tiny.viewport.horizontal.visible,
            tiny.viewport.horizontal.right_offset
        ),
        (crate::model::chart::viewport::DEFAULT_VISIBLE, 0.0)
    );
}

// MARK: Panes

const PANE_SCRIPT: &str = "//@version=6\nindicator(\"Pane\")\nplot(close)\n";
const PANE_SCRIPT_B: &str = "//@version=6\nindicator(\"Second\")\nplot(open)\n";
const OVERLAY_SCRIPT: &str = "//@version=6\nindicator(\"Overlay\", overlay = true)\nplot(close)\n";

pub(super) fn wait_for_run(harness: &mut Harness, id: u64) {
    wait_until(&format!("Pine script {id} did not finish"), || {
        harness.frame();
        harness.card.pine_status(id).is_some()
    });
}

#[test]
fn a_chart_runs_scripts_only_while_one_is_visible() {
    let mut harness = Harness::new(ChartCanvas::default());
    assert!(!harness.card.runs_scripts());
    let id = harness
        .card
        .add_pine_instance(None, "Overlay", OVERLAY_SCRIPT);
    assert!(harness.card.runs_scripts());
    harness.card.set_pine_visible(id, false);
    assert!(
        !harness.card.runs_scripts(),
        "a hidden script does not run, so it asks for no history"
    );
}

#[test]
fn a_new_overlay_script_never_claims_a_pane_while_it_evaluates() {
    let mut harness = Harness::new(ChartCanvas::default());
    let id = harness
        .card
        .add_pine_instance(None, "Overlay", OVERLAY_SCRIPT);

    harness.frame();
    assert!(
        harness.card.pine_status(id).is_none(),
        "the first frame only schedules the run"
    );
    assert_eq!(
        harness.card.pane_count(),
        0,
        "unknown placement must not default to an own pane"
    );

    wait_for_run(&mut harness, id);
    assert!(harness.card.pine_status(id).unwrap().output.overlay);
    assert_eq!(harness.card.pane_count(), 0, "the result stays overlaid");
}

#[test]
fn the_pine_studio_preview_also_waits_for_real_output() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness
        .card
        .set_pine_source(Some(OVERLAY_SCRIPT.to_owned()));

    harness.frame();
    assert!(harness.card.pine_visual().is_none());
    assert_eq!(harness.card.pane_count(), 0);

    wait_for_run(&mut harness, PREVIEW_INSTANCE);
    assert!(harness.card.pine_visual().unwrap().overlay);
    assert_eq!(harness.card.pane_count(), 0);
}

#[test]
fn an_own_pane_stands_from_what_the_script_declares() {
    let mut harness = Harness::new(ChartCanvas::default());
    let id = harness.card.add_pine_instance(None, "Pane", PANE_SCRIPT);

    harness.frame();
    assert!(harness.card.pine_status(id).is_none());
    assert_eq!(harness.card.pane_count(), 1, "before the first run is in");

    wait_for_run(&mut harness, id);
    assert!(!harness.card.pine_status(id).unwrap().output.overlay);
    assert_eq!(harness.card.pane_count(), 1);
}

#[test]
fn a_script_that_cannot_compile_reports_the_error_without_claiming_a_pane() {
    let mut harness = Harness::new(ChartCanvas::default());
    let id = harness
        .card
        .add_pine_instance(None, "Broken", "indicator(\"Broken\")\nplot(");

    harness.frame();
    assert!(harness.card.pine_status(id).is_none());
    wait_for_run(&mut harness, id);
    assert!(harness.card.pine_status(id).unwrap().error.is_some());
    assert_eq!(harness.card.pane_count(), 0);
}

#[test]
fn a_reconfigured_script_keeps_its_last_valid_placement_until_the_new_run_arrives() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.card.set_pine_source(Some(PANE_SCRIPT.to_owned()));
    harness.frame();
    wait_for_run(&mut harness, PREVIEW_INSTANCE);
    assert_eq!(harness.card.pane_count(), 1);

    harness
        .card
        .set_pine_source(Some(OVERLAY_SCRIPT.to_owned()));
    harness.frame();
    assert_eq!(
        harness.card.pane_count(),
        1,
        "the last valid output remains visible while the replacement evaluates"
    );

    wait_until("the replacement never ran", || {
        harness.frame();
        harness
            .card
            .pine_status(PREVIEW_INSTANCE)
            .is_some_and(|status| status.output.overlay)
    });
    assert!(harness.card.pine_visual().unwrap().overlay);
    assert_eq!(harness.card.pane_count(), 0);
}

const LOGGING_SCRIPT: &str =
    "//@version=6\nindicator(\"Logging\", overlay = true)\nlog.info(\"bar {0}\", bar_index)\n";

#[test]
fn a_runs_log_messages_reach_the_card() {
    let mut harness = Harness::new(ChartCanvas::default());
    let id = harness
        .card
        .add_pine_instance(None, "Logging", LOGGING_SCRIPT);
    wait_for_run(&mut harness, id);
    let logs = harness.card.pine_logs(id).expect("a run");
    assert_eq!(logs.history.len(), 300);
    assert_eq!(logs.history.buffer().get(299).unwrap().message, "bar 299");
    assert!(!logs.history.gap);
}

#[test]
fn a_script_without_log_calls_has_an_empty_history() {
    let mut harness = Harness::new(ChartCanvas::default());
    let id = harness.card.add_pine_instance(None, "Pane", PANE_SCRIPT);
    wait_for_run(&mut harness, id);
    assert!(harness.card.pine_logs(id).unwrap().history.is_empty());
}

#[test]
fn a_restarted_run_gets_a_new_epoch_and_forgets_the_old_messages() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness
        .card
        .set_pine_source(Some(LOGGING_SCRIPT.to_owned()));
    wait_for_run(&mut harness, PREVIEW_INSTANCE);
    let first = harness.card.pine_logs(PREVIEW_INSTANCE).unwrap().epoch;

    harness.card.set_pine_source(Some(
        "//@version=6\nindicator(\"Other\", overlay = true)\nlog.warning(\"other\")\n".to_owned(),
    ));
    wait_until("the second run never logged", || {
        harness.frame();
        let logs = harness.card.pine_logs(PREVIEW_INSTANCE).unwrap();
        logs.epoch != first && !logs.history.is_empty()
    });
    let logs = harness.card.pine_logs(PREVIEW_INSTANCE).unwrap();
    assert_ne!(logs.epoch, first);
    assert!(
        logs.history
            .buffer()
            .iter()
            .all(|event| event.message == "other")
    );
}

#[test]
fn logging_can_be_paused_per_script_without_losing_what_was_kept() {
    let mut harness = Harness::new(ChartCanvas::default());
    let id = harness
        .card
        .add_pine_instance(None, "Logging", LOGGING_SCRIPT);
    wait_for_run(&mut harness, id);
    let kept = harness.card.pine_logs(id).unwrap().history.len();
    assert!(harness.card.pine_logging(id));
    harness.card.set_pine_logging(id, false);
    assert!(!harness.card.pine_logging(id));
    // Pausing never touches the history, and the script keeps running.
    assert_eq!(harness.card.pine_logs(id).unwrap().history.len(), kept);
    harness.card.set_pine_logging(id, true);
    assert!(harness.card.pine_logging(id));
}

#[test]
fn clearing_a_scripts_messages_keeps_its_run() {
    let mut harness = Harness::new(ChartCanvas::default());
    let id = harness
        .card
        .add_pine_instance(None, "Logging", LOGGING_SCRIPT);
    wait_for_run(&mut harness, id);
    let epoch = harness.card.pine_logs(id).unwrap().epoch;
    assert!(!harness.card.pine_logs(id).unwrap().history.is_empty());
    harness.card.clear_pine_logs(id);
    let logs = harness.card.pine_logs(id).unwrap();
    assert!(logs.history.is_empty() && !logs.history.gap);
    assert_eq!(logs.epoch, epoch, "the run was not restarted");
    // Frames that change nothing do not bring the messages back.
    harness.frame();
    harness.frame();
    assert!(harness.card.pine_logs(id).unwrap().history.is_empty());
    // An instance with no run has nothing to clear.
    harness.card.clear_pine_logs(id + 100);
}

#[test]
fn removing_a_script_drops_its_messages() {
    let mut harness = Harness::new(ChartCanvas::default());
    let id = harness
        .card
        .add_pine_instance(None, "Logging", LOGGING_SCRIPT);
    wait_for_run(&mut harness, id);
    harness.card.remove_pine_instance(id);
    harness.frame();
    assert!(harness.card.pine_logs(id).is_none());
}

/// A chart with two script panes, drawn until their runs have arrived.
pub(super) fn with_panes(canvas: ChartCanvas) -> Harness {
    let mut harness = Harness::new(canvas);
    harness.card.add_pine_instance(None, "Pane", PANE_SCRIPT);
    harness
        .card
        .add_pine_instance(None, "Second", PANE_SCRIPT_B);
    wait_until("the scripts never both ran", || {
        harness.frame();
        harness.card.pane_count() == 2
    });
    harness
}

#[test]
fn a_chart_scrolled_back_fits_its_axes_to_the_bars_on_screen() {
    let jump = |overlay: bool| {
        format!(
            "//@version=6\nindicator(\"Jump\", overlay = {overlay})\nplot(bar_index < 200 ? close : close * 20)\n"
        )
    };
    let mut harness = Harness::new(ChartCanvas::default());
    for (name, overlay) in [("Overlay", true), ("Pane", false)] {
        let id = harness.card.add_pine_instance(None, name, &jump(overlay));
        wait_for_run(&mut harness, id);
    }
    assert_eq!(harness.card.pane_count(), 1);
    let (at_rest, _) = harness.draw();
    let largest = |drawn: &Drawn| {
        axis_texts(drawn)
            .iter()
            .filter_map(|text| text.replace(',', "").parse::<f64>().ok())
            .fold(f64::MIN, f64::max)
    };
    assert!(
        largest(&at_rest) > 1_000.0,
        "at the right edge the axes reach today's values: {:?}",
        axis_texts(&at_rest)
    );
    harness.card.set_visible_candles(40);
    harness.card.viewport.horizontal.right_offset = 120.0;
    let (scrolled, _) = harness.draw();
    assert!(
        largest(&scrolled) < 400.0,
        "scrolled back, neither axis keeps today's values: {:?}",
        axis_texts(&scrolled)
    );
}

/// Applies the bundled indicator `id` to the harness's chart and draws until its run has arrived.
pub(super) fn add_bundled(harness: &mut Harness, id: &str) {
    let indicator = crate::model::pine::bundled::find(id).expect("a bundled indicator");
    let instance = harness.card.add_pine_instance(
        Some(crate::model::pine::bundled::script_id(indicator)),
        indicator.name.msgid(),
        indicator.source,
    );
    let ran = |harness: &Harness| {
        harness
            .card
            .pine_status(instance)
            .is_some_and(|status| status.error.is_none())
    };
    wait_until(&format!("{id} never ran"), || {
        harness.frame();
        ran(harness)
    });
}

/// A chart with one bundled indicator on it, drawn until its run has arrived.
fn with_bundled(id: &str) -> Harness {
    let mut harness = Harness::new(ChartCanvas::default());
    add_bundled(&mut harness, id);
    harness
}

/// The numbers a chart prints on its price axis below `top`: what its panes' scales say.
fn axis_values_below(drawn: &Drawn, top: f32) -> Vec<f64> {
    drawn
        .texts
        .iter()
        .filter(|(pos, ..)| pos.x > SIZE.x - 90.0 && pos.y > top)
        .filter_map(|(_, text, _)| text.parse::<f64>().ok())
        .collect()
}

#[test]
fn rsi_gets_a_pane_of_its_own_with_its_own_scale() {
    let mut harness = with_bundled("rsi");
    let (drawn, _) = harness.draw();
    assert_eq!(harness.card.pane_count(), 1, "RSI is a pane like MACD");
    // The price axis keeps its prices: the candles are not squeezed or overdrawn by the RSI.
    let prices = axis_values_below(&drawn, 0.0);
    assert!(
        prices.iter().any(|value| *value > 200.0),
        "the price axis is still there: {prices:?}"
    );
    // The pane has an axis of its own, in the RSI's own units.
    let pane_scale = axis_values_below(&drawn, SIZE.y * 0.7);
    assert!(
        pane_scale.len() >= 2 && pane_scale.iter().all(|value| (0.0..=100.0).contains(value)),
        "an RSI scale of its own: {pane_scale:?}"
    );
}

/// Issue #893: the pointer on an oscillator's pane had the crosshair's column but no horizontal
/// line, since a hover only ever carried a price of the price chart.
#[test]
fn the_crosshair_is_level_with_the_pointer_in_a_script_pane() {
    use crate::model::CursorMode;
    let colour = Color32::from_rgba_unmultiplied(255, 128, 0, 200);
    for (mode, lines) in [(CursorMode::Cross, true), (CursorMode::Dot, false)] {
        let mut harness = with_bundled("rsi");
        let canvas = &mut harness.card.appearance_mut().canvas;
        canvas.crosshair.color = Some([255, 128, 0, 200]);
        canvas.crosshair.dash = LineDash::Solid;
        harness.card.set_cursor_mode(mode);
        harness.draw();
        let plot = harness.card.probe.expect("a plot").plot;
        let at = Pos2::new(plot.center().x, plot.bottom() + 60.0);

        harness.pointer = Some(at);
        let (_, pointer) = harness.draw();
        let Some(HoverLevel::Pane { value, .. }) = pointer.hover_level else {
            panic!("a level in the pane: {:?}", pointer.hover_level);
        };
        assert!(
            (0.0..=100.0).contains(&value),
            "on the RSI's scale: {value}"
        );
        assert_eq!(pointer.hover_anchor, None, "no price under the pointer");

        harness.crosshair = Some(CrosshairInfo {
            frozen: false,
            owner_id: 1,
            x_fraction: pointer.hover_x_fraction.expect("a column"),
            time: pointer.hover_time,
            level: pointer.hover_level,
        });
        let (drawn, _) = harness.draw();
        let horizontal: Vec<_> = drawn
            .segments
            .iter()
            .filter(|([a, b], stroke)| stroke.color == colour && a.y == b.y)
            .collect();
        assert_eq!(horizontal.len(), usize::from(lines), "{mode:?}");
        assert!(
            horizontal
                .iter()
                .all(|([a, _], _)| (a.y - at.y).abs() <= 1.0),
            "{mode:?}: {horizontal:?} at {at:?}"
        );
        assert!(
            !value_tags(&drawn, plot.right(), at.y, value).is_empty(),
            "{mode:?}: the value {value} is tagged on the pane's axis"
        );
        assert_eq!(
            drawn.circles.iter().any(|(centre, _)| *centre == at),
            mode == CursorMode::Dot,
            "{mode:?}: the dot marks the pointer in a pane too"
        );
    }
}

/// The tag at height `y` on the axis right of `left` that reads as `value`, to the places a pane
/// writes.
pub(super) fn value_tags(drawn: &Drawn, left: f32, y: f32, value: f64) -> Vec<(Pos2, String, f32)> {
    drawn
        .texts
        .iter()
        .filter(|(at, ..)| at.x > left && (at.y - y).abs() <= 1.5)
        .filter(|(_, text, _)| {
            let places = text.split_once('.').map_or(0, |(_, after)| after.len());
            text.replace(',', "")
                .parse::<f64>()
                .is_ok_and(|read| (read - value).abs() <= 0.51 * 10f64.powi(-(places as i32)))
        })
        .cloned()
        .collect()
}

/// A chart with the RSI and MACD panes, hovered at `y` in the middle of the plot's width. Returns
/// the pointer's report and the frame drawn with the crosshair it made, `owner` holding it.
fn hovered_panes(harness: &mut Harness, y: f32, owner: u64) -> (ChartPointer, Drawn) {
    let x = harness.card.probe.expect("a plot").plot.center().x;
    harness.crosshair = None;
    harness.pointer = Some(Pos2::new(x, y));
    let (_, pointer) = harness.draw();
    harness.crosshair = pointer.hover_x_fraction.map(|x_fraction| CrosshairInfo {
        frozen: false,
        owner_id: owner,
        x_fraction,
        time: pointer.hover_time,
        level: pointer.hover_level,
    });
    let (drawn, _) = harness.draw();
    (pointer, drawn)
}

fn two_panes() -> Harness {
    let mut harness = with_bundled("rsi");
    add_bundled(&mut harness, "macd");
    let canvas = &mut harness.card.appearance_mut().canvas;
    canvas.crosshair.color = Some([255, 128, 0, 200]);
    canvas.crosshair.dash = LineDash::Solid;
    harness.draw();
    harness
}

/// The heights of the crosshair's horizontal lines.
fn level_lines(drawn: &Drawn) -> Vec<f32> {
    let colour = Color32::from_rgba_unmultiplied(255, 128, 0, 200);
    drawn
        .segments
        .iter()
        .filter(|([a, b], stroke)| stroke.color == colour && a.y == b.y)
        .map(|([a, _], _)| a.y)
        .collect()
}

/// What each pane gives at every pointer height under the price chart: the pane and the value.
fn pane_levels(harness: &mut Harness) -> std::collections::BTreeMap<i32, (u64, f64)> {
    let plot = harness.card.probe.expect("a plot").plot;
    let mut levels = std::collections::BTreeMap::new();
    let mut y = plot.bottom() + 1.0;
    while y < harness.size.y {
        let (pointer, _) = hovered_panes(harness, y, 1);
        if let Some(HoverLevel::Pane { id, value }) = pointer.hover_level {
            levels.insert(y as i32, (id, value));
        }
        y += 5.0;
    }
    levels
}

/// The levels of pane `id`, by pointer height.
fn levels_of(levels: &std::collections::BTreeMap<i32, (u64, f64)>, id: u64) -> Vec<(i32, f64)> {
    levels
        .iter()
        .filter(|(_, (pane, _))| *pane == id)
        .map(|(y, (_, value))| (*y, *value))
        .collect()
}

/// A hidden script does not run, but its pane keeps the scale it had, so a value can still be read
/// there and the drawings made on it stay where they were (TradingView keeps drawing them).
#[test]
fn a_hidden_scripts_pane_keeps_the_scale_its_drawings_stand_on() {
    let mut harness = two_panes();
    let before = pane_levels(&mut harness);
    let hidden = *harness.card.pane_ids.first().expect("a pane");
    harness.card.set_pine_visible(hidden, false);
    harness.draw();
    let after = pane_levels(&mut harness);
    assert!(
        !levels_of(&before, hidden).is_empty(),
        "the pane answered shown"
    );
    assert_eq!(
        levels_of(&before, hidden),
        levels_of(&after, hidden),
        "the hidden pane reads the values it read shown"
    );
    // Removing the script and undoing it brings the pane back hidden, on the scale it had.
    let scripts = harness.card.instances.clone();
    harness.card.remove_pine_instance(hidden);
    harness.draw();
    harness.card.set_pine_instances(scripts);
    harness.draw();
    assert_eq!(
        levels_of(&before, hidden),
        levels_of(&pane_levels(&mut harness), hidden),
        "a removed script's pane keeps its scale for the undo"
    );
}

/// A pane stands on its remembered scale only while it has no output of its own: a script shown
/// with one draws it, and the preview of a script being written has no drawings to keep.
#[test]
fn a_pane_without_an_output_stands_on_its_remembered_scale_and_one_with_an_output_on_its_own() {
    let harness = two_panes();
    let [first, second] = [harness.card.pane_ids[0], harness.card.pane_ids[1]];
    let none = |id: u64| (Arc::<VisualOutput>::default(), VisualOrder::Script, id);
    let held = harness
        .card
        .held_pane_scales(&[none(first), none(PREVIEW_INSTANCE)]);
    assert_eq!(held.keys().copied().collect::<Vec<_>>(), vec![first]);
    assert!(
        held[&first].bar_count > 0,
        "what it drew, not a placeholder"
    );
    // The scripts' own outputs, as the frame hands them over, are not held.
    let own: Vec<_> = harness
        .card
        .pane_ids
        .clone()
        .into_iter()
        .map(|id| {
            (
                Arc::clone(&harness.card.pane_scales[&id]),
                VisualOrder::Script,
                id,
            )
        })
        .collect();
    assert!(harness.card.held_pane_scales(&own).is_empty());
    // A pane never drawn has nothing to stand on.
    assert!(
        harness
            .card
            .held_pane_scales(&[none(second + 100)])
            .is_empty()
    );
}

/// Sweeps the whole chart: wherever a pane gives a level, the one line is at the pointer, and the
/// tag fits the price axis.
#[test]
fn every_pane_gives_one_level_at_the_pointer_on_its_own_scale() {
    let mut harness = two_panes();
    let plot = harness.card.probe.expect("a plot").plot;
    let mut panes = std::collections::BTreeSet::new();
    let mut y = plot.bottom() + 1.0;
    while y < harness.size.y {
        let (pointer, drawn) = hovered_panes(&mut harness, y, 1);
        if let Some(HoverLevel::Pane { id, value }) = pointer.hover_level {
            panes.insert(id);
            let lines = level_lines(&drawn);
            assert_eq!(lines.len(), 1, "at {y}: {lines:?}");
            assert!((lines[0] - y).abs() <= 1.0, "at {y}: {lines:?}");
            let tags = value_tags(&drawn, plot.right(), y, value);
            let (at, text, size) = tags
                .first()
                .unwrap_or_else(|| panic!("no tag for {value} at {y}"));
            // A character is at most about 0.6 of the size.
            let half = text.chars().count() as f32 * size * 0.6 / 2.0;
            assert!(
                at.x - half >= plot.right() && at.x + half <= harness.size.x,
                "{text} at {at:?} does not fit the axis from {}",
                plot.right()
            );
        }
        y += 5.0;
    }
    assert_eq!(panes.len(), 2, "both panes answered: {panes:?}");
}

/// A pane's tag takes its places from the range, not from each value: near zero it does not grow
/// into digits nobody can aim at, and the axis measured for the range's ends holds every tag.
#[test]
fn a_pane_tag_keeps_its_ranges_places_and_is_longest_at_an_end() {
    for (low, high, value, expected) in [
        (0.0, 80.0, 48.0412, "48.04"),
        (-5_000.0, 5_000.0, -2_306.4, "-2,306"),
        (-5_000.0, 5_000.0, -0.0055, "0"),
        (-1.2, 1.2, 0.0586, "0.059"),
        (-1.2, 1.2, -0.0000001, "0.000"),
        (-0.002, 0.003, 0.0012345, "0.001234"),
    ] {
        let scale = PriceScale::linear(low, high, 0.0, 100.0);
        let pine = Default::default();
        let tag = pane_tag_label(&pine, &scale, value);
        assert_eq!(tag, expected, "{low}..{high}");
    }
    for (low, high) in [
        (-1.2, 1.2),
        (0.0, 100.0),
        (-0.002, 0.003),
        (-2_500.0, 40.0),
        (0.4, 0.9),
        (-0.0000004, 0.0000004),
        (1_000_000.0, 9_000_000.0),
    ] {
        let scale = PriceScale::linear(low, high, 0.0, 100.0);
        let pine = Default::default();
        let length = |value| pane_tag_label(&pine, &scale, value).chars().count();
        let longest = length(low).max(length(high));
        for step in 0..=20_000 {
            let value = low + (high - low) * f64::from(step) / 20_000.0;
            assert!(length(value) <= longest, "{value} in {low}..{high}");
        }
    }
}

/// A pane's scale writes numbers as its script declares them, ticks and the crosshair's tag
/// alike, as on TradingView.
#[test]
fn a_panes_scale_follows_the_declared_format() {
    for (format, value, written) in [
        ("format.percent", "close / 1000", "%"),
        ("format.volume", "close * 1000", "K"),
    ] {
        let mut harness = Harness::new(ChartCanvas::default());
        let source = format!("//@version=6\nindicator(\"P\", format = {format})\nplot({value})\n");
        let id = harness.card.add_pine_instance(None, "P", &source);
        wait_for_run(&mut harness, id);
        let (drawn, _) = harness.draw();
        let plot = harness.card.probe.expect("a plot").plot;
        // Under the price plot and right of it: the pane's scale. The time axis stands between.
        let labels: Vec<&str> = drawn
            .texts
            .iter()
            .filter(|(at, ..)| at.x > plot.right() && at.y > plot.bottom() + 30.0)
            .map(|(_, text, _)| text.as_str())
            .filter(|text| *text != "0")
            .collect();
        assert!(labels.len() >= 2, "{format}: {labels:?}");
        assert!(
            labels.iter().all(|text| text.ends_with(written)),
            "{format}: {labels:?}"
        );

        let pine = degenview_pine::compiler::program::VisualOutput {
            format: Some(format.trim_start_matches("format.").to_owned()),
            ..Default::default()
        };
        let scale = PriceScale::linear(0.0, 5_000.0, 0.0, 100.0);
        assert!(pane_tag_label(&pine, &scale, 2_500.0).ends_with(written));
    }
}

#[test]
fn a_pane_level_is_the_owners_alone_and_goes_with_a_folded_pane() {
    let mut harness = two_panes();
    let plot = harness.card.probe.expect("a plot").plot;
    let y = plot.bottom() + 60.0;
    let (pointer, _) = hovered_panes(&mut harness, y, 1);
    let Some(HoverLevel::Pane { id, .. }) = pointer.hover_level else {
        panic!("{:?}", pointer.hover_level);
    };

    // Another chart's crosshair does not share a value read in this chart's pane.
    let (_, drawn) = hovered_panes(&mut harness, y, 99);
    assert!(level_lines(&drawn).is_empty());

    // Maximized, the pane covers the price chart and still has its level.
    harness.pane_button(id, PaneAction::ToggleMaximize);
    harness.draw();
    let middle = harness.size.y / 2.0;
    let (pointer, drawn) = hovered_panes(&mut harness, middle, 1);
    assert!(
        matches!(pointer.hover_level, Some(HoverLevel::Pane { id: pane, .. }) if pane == id),
        "{:?}",
        pointer.hover_level
    );
    assert_eq!(level_lines(&drawn).len(), 1);

    // Folded, no pointer position in it is a value.
    harness.pane_button(id, PaneAction::ToggleMaximize);
    harness.pane_button(id, PaneAction::ToggleCollapse);
    harness.draw();
    let plot = harness.card.probe.expect("a plot").plot;
    let mut y = plot.bottom() + 1.0;
    while y < harness.size.y {
        let (pointer, _) = hovered_panes(&mut harness, y, 1);
        assert!(
            !matches!(pointer.hover_level, Some(HoverLevel::Pane { id: pane, .. }) if pane == id),
            "at {y}"
        );
        y += 3.0;
    }
}

/// A price from another chart is a level here too: the horizontal line and its tag are placed
/// on this chart's own scale, and no line is drawn when the price is off it.
#[test]
fn another_charts_price_level_is_drawn_on_this_charts_scale() {
    let mut harness = zoomed(60, 0.0);
    let canvas = &mut harness.card.appearance_mut().canvas;
    canvas.crosshair.color = Some([255, 128, 0, 200]);
    canvas.crosshair.dash = LineDash::Solid;
    harness.draw();
    let probe = harness.card.probe.expect("a plot");
    let price = 0.5 * (probe.minimum + probe.maximum);
    let mut crosshair = CrosshairInfo {
        frozen: false,
        owner_id: 99,
        x_fraction: 0.5,
        time: Some(BarPeriod {
            from: 290 * HOUR,
            until: 291 * HOUR,
            dated: false,
            opens: 290 * HOUR,
        }),
        level: Some(HoverLevel::Price(price)),
    };
    harness.crosshair = Some(crosshair);
    let (drawn, _) = harness.draw();
    let lines = level_lines(&drawn);
    assert_eq!(lines.len(), 1, "the shared price line: {lines:?}");
    assert!(
        !value_tags(&drawn, probe.plot.right(), lines[0], price).is_empty(),
        "the price is tagged on this chart's axis: {price}"
    );

    // Outside this chart's scale there is no line or tag to draw.
    crosshair.level = Some(HoverLevel::Price(probe.maximum * 2.0));
    harness.crosshair = Some(crosshair);
    let (drawn, _) = harness.draw();
    assert!(level_lines(&drawn).is_empty(), "{:?}", level_lines(&drawn));
}

/// The price needs no column: a chart scrolled away from the time, or one handed none (the
/// pointer past what a chart can date), still draws the horizontal line and its tag, and no
/// vertical line.
#[test]
fn another_charts_price_level_needs_no_column() {
    let colour = Color32::from_rgba_unmultiplied(255, 128, 0, 200);
    for (case, mut harness, time) in [
        ("time off screen", zoomed(60, 0.0), Some(100 * HOUR)),
        ("no time shared", zoomed(60, 0.0), None),
    ] {
        let canvas = &mut harness.card.appearance_mut().canvas;
        canvas.crosshair.color = Some([255, 128, 0, 200]);
        canvas.crosshair.dash = LineDash::Solid;
        harness.draw();
        let probe = harness.card.probe.expect("a plot");
        let price = 0.5 * (probe.minimum + probe.maximum);
        harness.crosshair = Some(CrosshairInfo {
            frozen: false,
            owner_id: 99,
            x_fraction: 0.5,
            time: time.map(|from| BarPeriod {
                from,
                until: from + HOUR,
                dated: false,
                opens: from,
            }),
            level: Some(HoverLevel::Price(price)),
        });
        let (drawn, _) = harness.draw();
        let lines = level_lines(&drawn);
        assert_eq!(lines.len(), 1, "{case}: the shared price line: {lines:?}");
        assert!(
            !value_tags(&drawn, probe.plot.right(), lines[0], price).is_empty(),
            "{case}: the price is tagged on this chart's axis: {price}"
        );
        assert!(
            !drawn
                .segments
                .iter()
                .any(|([a, b], stroke)| stroke.color == colour && a.x == b.x),
            "{case}: no column"
        );
    }
}

#[test]
fn a_bundled_indicator_gets_the_placement_it_declares() {
    for indicator in &crate::model::pine::bundled::ALL {
        let harness = with_bundled(indicator.id);
        assert_eq!(
            harness.card.pane_count(),
            usize::from(!indicator.overlay),
            "{}: {}",
            indicator.name.msgid(),
            if indicator.overlay {
                "an overlay stays on the price pane"
            } else {
                "declared a pane of its own"
            }
        );
    }
}

#[test]
fn pane_buttons_move_collapse_maximize_and_remove_the_right_script() {
    let mut harness = with_panes(ChartCanvas::default());
    let ids = harness.card.pane_ids.clone();
    assert_eq!(ids.len(), 2);
    let names = |card: &ChartCard| -> Vec<String> {
        card.pine_instances()
            .iter()
            .map(|i| i.name.clone())
            .collect()
    };
    assert_eq!(names(&harness.card), ["Pane", "Second"]);
    harness.pane_button(ids[0], PaneAction::MoveDown);
    assert_eq!(
        names(&harness.card),
        ["Second", "Pane"],
        "the order is the scripts' order"
    );
    harness.pane_button(ids[0], PaneAction::MoveUp);
    assert_eq!(names(&harness.card), ["Pane", "Second"]);
    // Moving the first pane up, or the last down, changes nothing.
    harness.pane_button(ids[0], PaneAction::MoveUp);
    harness.pane_button(ids[1], PaneAction::MoveDown);
    assert_eq!(names(&harness.card), ["Pane", "Second"]);

    harness.pane_button(ids[1], PaneAction::ToggleCollapse);
    assert!(harness.card.pine_instances()[1].pane.collapsed);
    assert!(!harness.card.pine_instances()[0].pane.collapsed);
    assert_eq!(
        harness.card.pine_instances().len(),
        2,
        "collapsing removes nothing"
    );
    harness.draw();
    assert_eq!(
        harness.card.pane_count(),
        2,
        "a collapsed script still runs and keeps its pane"
    );
    harness.pane_button(ids[1], PaneAction::ToggleMaximize);
    assert_eq!(harness.card.maximized_pane, Some(ids[1]));
    assert!(
        !harness.card.pine_instances()[1].pane.collapsed,
        "maximizing expands"
    );
    harness.draw();
    harness.pane_button(ids[1], PaneAction::ToggleMaximize);
    assert_eq!(harness.card.maximized_pane, None);

    harness.pane_button(ids[0], PaneAction::Remove);
    assert_eq!(
        names(&harness.card),
        ["Second"],
        "only the intended script went"
    );
}

/// Presses on `from`, drags to `to` and lets go, a frame each.
fn drag_pointer(harness: &mut Harness, from: Pos2, to: Pos2) {
    harness.pointer = Some(from);
    harness.frame();
    harness.button = Some(true);
    harness.frame();
    harness.pointer = Some(to);
    harness.frame();
    harness.frame();
    harness.button = Some(false);
    harness.frame();
}

/// The heights the chart's panes have by default, and where its first pane's line is.
fn pane_heights(harness: &Harness) -> (chart::canvas::PaneHeights, f32) {
    let specs: Vec<chart::canvas::PaneSpec> = harness
        .card
        .pine_instances()
        .iter()
        .map(|instance| chart::canvas::PaneSpec::of(instance.id, instance.pane))
        .collect();
    let area = harness.card.body_rect;
    let heights = chart::canvas::split_panes(area.height(), &specs, None, 0.0);
    let line = area.top() + heights.main;
    (heights, line)
}

#[test]
fn dragging_the_line_above_a_pane_resizes_it_and_the_height_stays() {
    let mut harness = with_panes(ChartCanvas::default());
    harness.draw();
    let (before, line) = pane_heights(&harness);
    let x = harness.card.body_rect.center().x;
    drag_pointer(&mut harness, Pos2::new(x, line), Pos2::new(x, line - 40.0));
    let (after, _) = pane_heights(&harness);
    assert!(
        (after.panes[0] - before.panes[0] - 40.0).abs() <= 1.0,
        "{before:?} {after:?}"
    );
    assert_eq!(
        after.panes[1], before.panes[1],
        "the other pane is untouched"
    );
    assert!(after.main < before.main, "the main chart gave the height");
    assert!(harness.card.pine_instances()[0].pane.share.is_some());
    assert!(harness.card.pane_drag.is_none(), "letting go ends the drag");
    // The saved height is what the next frames draw.
    harness.draw();
    assert_eq!(pane_heights(&harness).0, after);
}

#[test]
fn the_line_keeps_its_resize_pointer_and_its_drag_under_the_zoom_tool() {
    let mut harness = with_panes(ChartCanvas::default());
    harness.card.set_zoom_armed(true);
    harness.draw();
    let (before, line) = pane_heights(&harness);
    let x = harness.card.body_rect.center().x;
    // Just above the line: still the main plot, where the zoom tool shows its own pointer.
    let on = Pos2::new(x, line - 2.0);
    harness.pointer = Some(on);
    harness.frame();
    harness.frame();
    assert_eq!(harness.cursor, egui::CursorIcon::ResizeVertical);
    harness.button = Some(true);
    harness.frame();
    harness.pointer = Some(Pos2::new(x, line - 32.0));
    harness.frame();
    assert_eq!(harness.cursor, egui::CursorIcon::ResizeVertical);
    assert!(
        !harness.card.zoom_claims_drag(),
        "no zoom rectangle under the line"
    );
    harness.frame();
    harness.button = Some(false);
    harness.frame();
    let (after, _) = pane_heights(&harness);
    assert!(
        (after.panes[0] - before.panes[0] - 30.0).abs() <= 1.0,
        "{before:?} {after:?}"
    );
}

#[test]
fn select_portion_and_a_pick_of_bars_own_the_line_too() {
    for pick in [false, true] {
        let mut harness = with_panes(ChartCanvas::default());
        harness.draw();
        let (before, line) = pane_heights(&harness);
        let x = harness.card.body_rect.center().x;
        if pick {
            harness.picking = true;
        } else {
            harness.card.set_snapshot_select(true);
        }
        harness.pointer = Some(Pos2::new(x, line));
        harness.frame();
        harness.frame();
        assert_ne!(
            harness.cursor,
            egui::CursorIcon::ResizeVertical,
            "pick {pick}"
        );
        drag_pointer(&mut harness, Pos2::new(x, line), Pos2::new(x, line - 40.0));
        assert_eq!(
            pane_heights(&harness).0,
            before,
            "pick {pick}: not a resize"
        );
        assert!(
            harness
                .card
                .pine_instances()
                .iter()
                .all(|instance| instance.pane.share.is_none())
        );
    }
}

#[test]
fn a_press_beside_the_line_leaves_the_panes_alone() {
    let mut harness = with_panes(ChartCanvas::default());
    harness.draw();
    let (_, line) = pane_heights(&harness);
    let x = harness.card.body_rect.center().x;
    drag_pointer(
        &mut harness,
        Pos2::new(x, line - 40.0),
        Pos2::new(x - 60.0, line - 40.0),
    );
    assert!(
        harness
            .card
            .pine_instances()
            .iter()
            .all(|instance| instance.pane.share.is_none())
    );
}

#[test]
fn a_drag_ends_when_the_panes_change_under_it() {
    let mut harness = with_panes(ChartCanvas::default());
    harness.draw();
    let (_, line) = pane_heights(&harness);
    let x = harness.card.body_rect.center().x;
    harness.pointer = Some(Pos2::new(x, line));
    harness.frame();
    harness.button = Some(true);
    harness.frame();
    harness.pointer = Some(Pos2::new(x, line - 20.0));
    harness.frame();
    assert!(harness.card.pane_drag.is_some());
    let ids = harness.card.pane_ids.clone();
    // The pane below the held line goes away mid-drag; the rest must keep their own heights.
    harness.pane_button(ids[1], PaneAction::Remove);
    harness.pointer = Some(Pos2::new(x, line - 60.0));
    for _ in 0..3 {
        harness.frame();
    }
    assert!(harness.card.pane_drag.is_none());
    harness.button = Some(false);
    harness.frame();
    let shares: Vec<_> = harness
        .card
        .pine_instances()
        .iter()
        .map(|instance| instance.pane.share)
        .collect();
    assert_eq!(shares.len(), 1);
    assert!(
        shares[0].is_none_or(|share| share < 0.4),
        "no stale height was written: {shares:?}"
    );
}

/// A pane squeezed to a strip beside a maximized one has no room for its chart: it keeps its
/// legend row, name first, and draws nothing else, as a folded pane does.
#[test]
fn a_pane_squeezed_beside_a_maximized_one_shows_only_its_legend_row() {
    let mut harness = with_panes(ChartCanvas::default());
    let ids = harness.card.pane_ids.clone();
    // The first maximized leaves the second a strip at the bottom of the chart.
    harness.pane_button(ids[0], PaneAction::ToggleMaximize);
    let (drawn, pointer) = harness.draw();
    let bottom = pointer.rect.expect("chart").bottom();
    let strip = bottom - COLLAPSED_PANE_HEIGHT;
    let names: Vec<&str> = drawn
        .texts
        .iter()
        .filter(|(at, ..)| at.y > strip)
        .map(|(_, text, _)| text.as_str())
        .collect();
    // The row's values follow the name once the run is in.
    assert_eq!(names.first(), Some(&harness.card.script_name(ids[1])));
    assert!(
        names[1..].iter().all(|value| value.parse::<f64>().is_ok()),
        "{names:?}"
    );
    let lines = drawn
        .paths
        .iter()
        .filter(|path| path.iter().all(|point| point.y > strip))
        .count();
    assert_eq!(lines, 0, "no series in the strip");
}

#[test]
fn a_maximized_pane_leaves_the_time_axis_and_a_vanished_one_restores_the_chart() {
    let mut harness = with_panes(ChartCanvas::default());
    let ids = harness.card.pane_ids.clone();
    harness.pane_button(ids[0], PaneAction::ToggleMaximize);
    let (drawn, pointer) = harness.draw();
    let rect = pointer.rect.expect("chart");
    assert!(
        drawn.texts.iter().any(|(pos, text, _)| pos.y > rect.top()
            && pos.y < rect.top() + 40.0
            && is_time_label(text)),
        "the time axis stays, at the top"
    );
    assert!(
        price_labels(&drawn)
            .iter()
            .all(|(y, _)| *y > rect.top() + 24.0),
        "no price chart"
    );
    harness.pane_button(ids[0], PaneAction::Remove);
    harness.draw();
    assert_eq!(
        harness.card.maximized_pane, None,
        "nothing is left maximized"
    );
    let (restored, _) = harness.draw();
    assert!(price_labels(&restored).len() >= 3);
}

// MARK: Templates

#[test]
fn applying_a_template_restyles_the_chart_and_keeps_everything_else() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.card.add_pine_instance(None, "Pane", PANE_SCRIPT);
    harness.card.set_y_zoom(2.0);
    harness.card.set_visible_candles(80);
    harness.card.set_series_cutoff(Some(5));
    harness.card.set_title(Some("Title".into()));
    harness.card.appearance_mut().axis_decimals = Some(3);
    let mut template = ChartAppearance::default();
    template.bullish = Some([1, 2, 3]);
    template.canvas.margins.right = 33;
    template.canvas.background.mode = BackgroundMode::Gradient;
    template.style.chart_type = ChartType::Renko;
    template.axis_decimals = Some(6);
    harness.card.viewport.horizontal.right_offset = 7.0;
    harness.card.apply_template(
        &template,
        crate::model::chart::template::ApplyScope::AppearanceAndCanvas,
    );
    let after = harness.card.appearance();
    assert_eq!(after.bullish, Some([1, 2, 3]));
    assert_eq!(after.canvas, template.canvas);
    assert_eq!(after.style.chart_type, ChartType::Renko);
    assert_eq!(after.axis_decimals, Some(3), "the market's precision stays");
    assert_eq!(harness.card.pine_instances().len(), 1);
    assert_eq!(harness.card.y_zoom(), 2.0);
    assert_eq!(harness.card.visible_candles(), 80);
    assert_eq!(harness.card.title(), Some("Title"));
    assert_eq!(
        harness.card.viewport.horizontal.right_offset, 0.0,
        "a price-based type starts from its newest bar"
    );
}

#[test]
fn colours_only_keeps_the_type_and_the_scroll() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.card.set_chart_type(ChartType::Kagi);
    harness.card.viewport.horizontal.right_offset = 12.0;
    let mut template = ChartAppearance::default();
    template.style.chart_type = ChartType::Candles;
    template.canvas.horizontal_grid.visible = false;
    harness.card.apply_template(
        &template,
        crate::model::chart::template::ApplyScope::ColorsAndCanvas,
    );
    assert_eq!(harness.card.appearance().style.chart_type, ChartType::Kagi);
    assert!(!harness.card.appearance().canvas.horizontal_grid.visible);
    assert_eq!(harness.card.viewport.horizontal.right_offset, 12.0);
}

#[test]
fn a_restored_card_heals_a_canvas_with_out_of_range_values() {
    let mut card = ChartCard::default();
    let mut appearance = ChartAppearance::default();
    appearance.canvas.margins = ChartMargins {
        top: 250,
        bottom: 250,
        right: 60_000,
    };
    appearance.canvas.crosshair.width = 99;
    card.set_appearance(appearance);
    let healed = card.appearance().canvas;
    assert_eq!(healed, healed.sanitized());
    assert!(healed.margins.top + healed.margins.bottom <= ChartMargins::MAX_COMBINED);
}

#[test]
fn a_chart_saved_with_a_default_look_draws_that_looks_lines_as_they_are_now() {
    let lines = |canvas: &ChartCanvas| {
        [
            canvas.vertical_grid.color,
            canvas.horizontal_grid.color,
            canvas.scales.line_color,
        ]
    };
    // What the two looks wrote into a chart before their lines were made fainter.
    let former = [
        (
            "Default Dark",
            [[90, 105, 112, 70], [90, 105, 112, 110], [57, 68, 73, 255]],
        ),
        (
            "Default Light",
            [
                [200, 203, 210, 90],
                [200, 203, 210, 140],
                [208, 209, 213, 255],
            ],
        ),
    ];
    for (name, [vertical, horizontal, scale]) in former {
        let preset = chart::template::BUILT_INS
            .iter()
            .find(|preset| preset.name == name)
            .expect("a preset")
            .appearance();
        let mut saved = preset;
        saved.canvas.vertical_grid.color = Some(vertical);
        saved.canvas.horizontal_grid.color = Some(horizontal);
        saved.canvas.scales.line_color = Some(scale);
        let mut card = ChartCard::default();
        card.set_appearance(saved);
        assert_eq!(card.appearance().canvas, preset.canvas, "{name}");

        // Coloured by hand since: all of them stay.
        saved.canvas.vertical_grid.color = Some([1, 2, 3, 255]);
        card.set_appearance(saved);
        let kept = &card.appearance().canvas;
        assert_eq!(lines(kept), lines(&saved.canvas), "{name}");
    }
}

#[test]
fn a_failed_load_with_no_candles_shows_only_the_error_card() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.candles.clear();
    harness.error = Some(ProviderError::refused(
        degenview_market_core::DataSource::Binance,
        "down",
    ));
    let (drawn, pointer) = harness.draw();
    let texts: Vec<&str> = drawn
        .texts
        .iter()
        .map(|(_, text, _)| text.as_str())
        .collect();
    assert!(texts.contains(&"Binance error: down"), "{texts:?}");
    assert!(drawn.segments.is_empty(), "no grid or axis without data");
    assert!(
        pointer.rect.is_some(),
        "the chart still reports its rectangle"
    );
    assert!(pointer.hover_level.is_none() && pointer.context.is_none());
}

#[test]
fn the_try_again_of_an_error_card_asks_for_the_candles_again() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.candles.clear();
    harness.error = Some(ProviderError::refused(
        degenview_market_core::DataSource::Binance,
        "down",
    ));
    let (drawn, pointer) = harness.draw();
    assert_eq!(pointer.error_action, None, "nothing is asked until a press");
    let (at, _, _) = drawn
        .texts
        .iter()
        .find(|(_, text, _)| text == "Try again")
        .expect("a failure that may pass offers a new attempt");
    // Inside the button whether the text is placed by its corner or its middle.
    harness.pointer = Some(*at + Vec2::new(8.0, 6.0));
    harness.draw();
    harness.tap = true;
    let (_, pointer) = harness.frame();
    assert_eq!(pointer.error_action, Some(ErrorAction::Retry));
}

#[test]
fn an_error_card_waiting_on_a_new_attempt_offers_no_second_one() {
    use std::time::Duration;
    let mut harness = Harness::new(ChartCanvas::default());
    harness.candles.clear();
    harness.error = Some(ProviderError::refused(
        degenview_market_core::DataSource::Binance,
        "down",
    ));
    harness.waited = Some(Duration::from_secs(1));
    let (drawn, _) = harness.draw();
    assert!(drawn.texts.iter().all(|(_, text, _)| text != "Try again"));
}

#[test]
fn no_candles_and_no_error_draws_an_empty_chart_without_panicking() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.candles.clear();
    harness.pointer = Some(Pos2::new(300.0, 200.0));
    let (drawn, pointer) = harness.draw();
    assert!(drawn.texts.is_empty() && drawn.segments.is_empty());
    assert!(pointer.rect.is_some());
    assert!(pointer.hover_level.is_none() && pointer.hover_anchor.is_none());
}

#[test]
fn a_chart_still_waiting_for_its_first_candles_says_so_once_it_takes_long() {
    use std::time::Duration;
    let texts = |harness: &mut Harness| -> Vec<String> {
        let (drawn, _) = harness.draw();
        drawn.texts.into_iter().map(|(_, text, _)| text).collect()
    };
    let mut harness = Harness::new(ChartCanvas::default());
    let candles = std::mem::take(&mut harness.candles);

    // A short wait shows nothing yet, and the long one the message.
    harness.waited = Some(Duration::ZERO);
    assert!(texts(&mut harness).is_empty());
    harness.waited = Some(crate::ui::kit::loading::SHOWN_AFTER);
    assert_eq!(texts(&mut harness), ["Loading market data…"]);

    // The answer is that there are no candles: nothing is being waited for.
    harness.waited = None;
    assert!(texts(&mut harness).is_empty());

    // An error, or candles to draw, say more than the wait does.
    harness.waited = Some(Duration::from_secs(2));
    harness.error = Some(ProviderError::refused(
        degenview_market_core::DataSource::Binance,
        "down",
    ));
    let shown = texts(&mut harness);
    assert!(
        shown.contains(&"Binance error: down".to_owned()),
        "{shown:?}"
    );
    assert!(!shown.contains(&"Loading market data…".to_owned()));
    harness.error = None;
    harness.candles = candles;
    assert!(!texts(&mut harness).contains(&"Loading market data…".to_owned()));
}

#[test]
fn a_failed_refresh_keeps_the_last_candles_and_adds_a_warning() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.error = Some(ProviderError::refused(
        degenview_market_core::DataSource::Binance,
        "timeout",
    ));
    let (drawn, pointer) = harness.draw();
    assert!(
        price_labels(&drawn).len() >= 2,
        "the chart is still drawn with its axis"
    );
    assert!(
        drawn
            .texts
            .iter()
            .any(|(_, text, _)| text.contains("last result")),
        "{:?}",
        drawn.texts
    );
    assert!(pointer.rect.is_some());
}

/// A prediction market's points are not one timeframe apart, and a currency market shuts at
/// weekends: past their data nothing is counted by the timeframe.
#[test]
fn only_a_series_that_follows_a_clock_is_counted_on_one_past_its_data() {
    let harness = Harness::new(ChartCanvas::default());
    for (source, counted) in [
        (DataSource::Binance, true),
        (DataSource::Alpaca, true),
        (DataSource::Polymarket, false),
        (DataSource::Kalshi, false),
        (DataSource::CoinMarketCap, false),
        (DataSource::Oanda, false),
    ] {
        let calendar = harness.card.bar_calendar(ChartType::Candles, ("X", source));
        assert_eq!(calendar.is_some(), counted, "{source:?}");
    }
}

/// Many charts in a row, or a side panel, can leave a card narrower than its own price axis. Its
/// plot rect is then inside out, and nothing may clamp the pointer into it.
#[test]
fn a_card_narrower_than_its_price_axis_takes_the_pointer_without_panicking() {
    for width in [1.0, 20.0, 40.0, 60.0, 90.0, 160.0] {
        for height in [1.0, 40.0, 120.0, SIZE.y] {
            let mut harness = Harness::new(ChartCanvas::default());
            harness.size = Vec2::new(width, height);
            for x in [0.0, 0.5, 1.0] {
                harness.pointer = Some(Pos2::new(width * x, height * 0.5));
                harness.draw();
                harness.button = Some(true);
                harness.frame();
                harness.pointer = Some(Pos2::new(width * (1.0 - x), height * 0.25));
                harness.frame();
                harness.button = Some(false);
                harness.frame();
            }
        }
    }
}

/// A card can be any size, with anything on it: every drawing tool, a highlighted log range, a
/// chart of several lines. Nothing placed or kept inside the plot may count on there being room.
#[test]
fn every_drawing_and_label_survives_a_card_of_any_size() {
    use crate::model::drawings::tool::Placement;
    use crate::model::{Anchor, Drawing, Tool};

    let bars = series(300);
    let anchors: Vec<Anchor> = (0..7)
        .map(|i| Anchor {
            time_ms: bars[230 + i * 11].open_time,
            price: bars[230 + i * 11].close,
        })
        .collect();
    let drawings: Vec<Drawing> = Tool::GROUPED
        .into_iter()
        .enumerate()
        .map(|(id, tool)| {
            let count = match tool.spec().placement {
                Placement::Points(count) => count as usize,
                Placement::Single => 1,
                _ => 3,
            };
            let mut style = tool.default_style();
            style.extend_left = true;
            style.extend_right = true;
            Drawing::sample(tool, id as u64 + 1, &anchors[..count], style).expect("builds")
        })
        .collect();
    for source in [DataSource::Binance, DataSource::Polymarket] {
        for width in [1.0, 30.0, 55.0, 70.0, 90.0, 120.0, 160.0, 240.0] {
            for height in [1.0, 20.0, 26.0, 30.0, 34.0, 40.0, 55.0, 75.0, 120.0, SIZE.y] {
                let mut harness = Harness::new(ChartCanvas::default());
                harness.source = source;
                harness.size = Vec2::new(width, height);
                harness.drawings = drawings.clone();
                harness.card.set_series(vec![SeriesLine {
                    label: "Yes".into(),
                    color: Color32::GREEN,
                    candles: bars.clone(),
                }]);
                harness
                    .card
                    .set_logs_range(Some((bars[280].open_time, bars[290].open_time)));
                harness.draw();
                harness.pointer = Some(Pos2::new(width * 0.3, height * 0.5));
                harness.draw();
            }
        }
    }
}

/// The labelled prices between `minimum` and `maximum` on a plot with room for about `budget`
/// labels, which is how many 30 point gaps it holds.
fn ticks_for(minimum: f64, maximum: f64, budget: usize) -> Vec<f64> {
    let height = budget as f32 * 30.0;
    let y = |price: f64| (f64::from(height) * (maximum - price) / (maximum - minimum)) as f32;
    degenview_chart_core::axis::price::marks(&degenview_chart_core::axis::price::PriceAxis {
        top: maximum,
        bottom: minimum,
        height,
        min_gap: 30.0,
        decimals: None,
        logarithmic: false,
        y: &y,
    })
    .into_iter()
    .map(|mark| mark.value)
    .collect()
}

/// Whether `text` reads as a label of the time axis: a time, a day of the month, a month or a year.
/// Which of them a zoom shows is the axis' own rule; a price has a point, a comma or a sign.
pub(super) fn is_time_label(text: &str) -> bool {
    text.contains(':')
        || text
            .parse::<u32>()
            .is_ok_and(|number| number <= 31 || (1970..3000).contains(&number))
        || [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ]
        .contains(&text)
}

#[test]
fn a_scroll_button_moves_a_fifth_of_the_plot_over_uneven_slots() {
    use crate::model::chart::viewport::{BarAxis, BarWidths};
    // The older bars are several units wide: a fifth of the plot is far fewer of them.
    let widths =
        BarWidths::by_volume((0..500).map(|index| if index < 200 { 1000.0 } else { 10.0 }))
            .expect("volume");
    let axis = BarAxis::new(500, 0, Some(&widths));
    let mut card = ChartCard::default();
    card.viewport.horizontal.right_offset = 350.0;
    let visible = card.viewport.horizontal.visible;
    let edge = axis.right_edge(350.0);
    card.apply_navigation(NavAction::ScrollLeft, axis);
    let moved = edge - axis.right_edge(card.viewport.horizontal.right_offset);
    assert!((moved - (visible / 5) as f64).abs() < 1e-6, "{moved}");
}

#[test]
fn a_picks_tag_is_clear_of_the_status_line_and_the_legend() {
    use crate::ui::replay::overlay::PickKind;
    for (kind, words) in [
        (PickKind::Replay, "Start here · "),
        (PickKind::StopAtBar, "Stop here · "),
        (PickKind::LogsRange, "Logs · "),
    ] {
        let mut heights = Vec::new();
        for all in [false, true] {
            let mut harness = Harness::new(ChartCanvas::default());
            harness.card.set_top_inset(36.0);
            harness.card.set_pick_kind(kind);
            harness.indicators.show_volume = all;
            harness.indicators.show_ema = all;
            harness.indicators.show_bollinger = all;
            harness.picking = true;
            // Near the left edge, where the status line and the legend are written.
            harness.pointer = Some(Pos2::new(60.0, 400.0));
            let (drawn, _) = harness.draw();
            let (at, ..) = drawn
                .texts
                .iter()
                .find(|(_, text, _)| text.starts_with(words))
                .cloned()
                .expect("the tag is painted");
            let written_below = drawn
                .texts
                .iter()
                .filter(|(pos, text, _)| pos.x < 400.0 && pos.y < 300.0 && !text.starts_with(words))
                .filter(|(pos, ..)| pos.y + 8.0 > at.y)
                .collect::<Vec<_>>();
            assert!(
                written_below.is_empty(),
                "{kind:?} {at:?}: {written_below:?}"
            );
            heights.push(at.y);
        }
        assert!(
            heights[1] > heights[0],
            "{kind:?}: a taller legend moves it down"
        );
    }
}

#[test]
fn a_click_on_the_plus_button_asks_for_its_menu_at_the_crosshairs_price() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.draw();
    let plot = harness.card.probe.as_ref().expect("plot").plot;
    let y = plot.center().y;
    // The pointer is just left of the price axis, where the button stands.
    let at = Pos2::new(plot.right() - 6.0, y);
    harness.pointer = Some(at);
    let (_, pointer) = harness.draw();
    harness.crosshair = pointer.crosshair(1);
    harness.draw();
    let price = harness.card.plus_spot().expect("a button").value;
    harness.tap = true;
    let (_, pointer) = harness.frame();
    let request = pointer.context.expect("the menu");
    assert_eq!(request.target, Target::PriceAdd { pane: None });
    assert_eq!(request.price, Some(price));

    // A chart with nothing plotted keeps no level for a shortcut to act at.
    let candles = std::mem::take(&mut harness.candles);
    harness.draw();
    assert!(harness.card.plus_spot().is_none());
    harness.candles = candles;
    harness.draw();
    assert!(harness.card.plus_spot().is_some());

    // With a tool in hand there is no button.
    harness.tool = crate::model::Tool::TrendLine;
    harness.draw();
    assert!(harness.card.plus_spot().is_none());
}

/// A frame with the crosshair fed back to the chart, as the workspace does: the plus button
/// stands on it.
fn frame_with_crosshair(harness: &mut Harness, at: Pos2) {
    harness.pointer = Some(at);
    for _ in 0..2 {
        let (_, pointer) = harness.frame();
        harness.crosshair = pointer.crosshair(1);
    }
}

#[test]
fn a_gesture_crossing_the_plus_button_is_not_dropped() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.draw();
    let plot = harness.card.probe.as_ref().expect("plot").plot;
    let start = plot.center();
    let edge = Pos2::new(plot.right() - 6.0, start.y - 40.0);

    // A measurement placed by clicks, its pointer resting on the button.
    harness.modifiers = egui::Modifiers::SHIFT;
    frame_with_crosshair(&mut harness, start);
    harness.tap = true;
    harness.frame();
    harness.modifiers = egui::Modifiers::NONE;
    frame_with_crosshair(&mut harness, edge);
    frame_with_crosshair(&mut harness, edge);
    assert!(harness.card.measure_drawing().is_some(), "still there");
    harness.card.end_measure();

    // A line's end dragged to the price axis, through the button that follows the crosshair.
    harness.tool = crate::model::Tool::TrendLine;
    frame_with_crosshair(&mut harness, start);
    harness.button = Some(true);
    harness.frame();
    let end = start + Vec2::new(120.0, -60.0);
    frame_with_crosshair(&mut harness, end);
    harness.button = Some(false);
    harness.frame();
    crate::model::drawings::apply_commands(&mut harness.drawings, harness.commands.clone());
    assert_eq!(harness.drawings.len(), 1);
    let drawn = harness.commands.len();
    harness.tool = crate::model::Tool::Cursor;
    frame_with_crosshair(&mut harness, end);
    harness.button = Some(true);
    harness.frame();
    for _ in 0..3 {
        frame_with_crosshair(&mut harness, edge);
    }
    harness.button = Some(false);
    harness.frame();
    assert_eq!(harness.commands.len(), drawn + 1, "the drag is stored");
}

#[test]
fn a_point_placed_on_a_trade_or_alert_line_is_the_drawings() {
    use crate::model::Tool;
    for target in [
        "position close",
        "live order cancel",
        "alert bin",
        "alert arrow",
    ] {
        let mut harness = Harness::new(ChartCanvas::default());
        super::snapshot_tests::with_account(&mut harness);
        harness.card.live.show_lines = true;
        harness.card.live.lines = vec![crate::ui::broker::chart_trading::OrderLine {
            id: "1".into(),
            side: degenview_brokers::Side::Buy,
            tag: "LMT".into(),
            price: 220.0,
            price_text: "220".into(),
            remaining_text: "1 BTC".into(),
            tint: Color32::from_rgb(1, 2, 3),
            note: None,
            can_edit: true,
            can_cancel: true,
        }];
        harness.draw();
        let plot = harness.card.probe.as_ref().expect("plot").plot;
        let (shapes, _) = harness.frame();
        // The words a pill writes inside the plot, which says where its line is.
        let written = |has: &str| {
            shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    Shape::Text(text) if text.galley.text().contains(has) => {
                        let rect = Rect::from_min_size(text.pos, text.galley.size());
                        plot.contains(rect.center()).then_some(rect)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{target}: no {has:?} in the plot"))
        };
        let at = match target {
            "position close" => Pos2::new(plot.right() - 17.0, written("@ 240").center().y),
            "live order cancel" => Pos2::new(plot.right() - 17.0, written("@ 220").center().y),
            "alert bin" => {
                let price = written("230");
                Pos2::new(price.right() + 23.0, price.center().y)
            }
            _ => Pos2::new(plot.right() - 14.0, written("230").center().y),
        };

        harness.tool = Tool::TrendLine;
        for point in [plot.center() - vec2(200.0, 40.0), at] {
            harness.pointer = Some(point);
            harness.frame();
            harness.tap = true;
            harness.clock += 1.0;
            harness.frame();
        }
        harness.frame();
        assert!(
            !harness.card.layer.is_placing(),
            "{target}: the second point was not the drawing's"
        );
        assert_eq!(harness.commands.len(), 1, "{target}");
        assert!(harness.card.paper.actions.is_empty(), "{target}");
    }
}
