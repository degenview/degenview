//! The little chart on a card: a fixed synthetic candle series with the indicator drawn over or
//! under it. Native indicators are computed on the spot; Pine ones run once in the background
//! (`host::pine::batch`, the first time the picker opens) and are cached, so a frame never waits
//! for a script.

use crate::host::pine::batch::{BatchRun, Finished};
use crate::model::indicators::catalog::{CatalogEntry, EntryKey};
use crate::model::pine::bundled;
use crate::model::{BuiltIn, bollinger, ema, supertrend_flips};
use crate::ui::pine::geometry::{extended_box, extended_line, is_visible, rgba};
use crate::ui::theme;
use degenview_market_core::Kline;
use degenview_pine::compiler::program::{SymbolInfo, VisualOutput};
use degenview_pine::outputs::{
    BoxOutput, CandleBar, CandleOutput, DISPLAY_PANE, LineOutput, MarkerLocation, PlotStyle,
};
use degenview_pine::syntax::token::Diagnostic;
use eframe::egui::{self, Color32, Painter, Pos2, Rect, Shape, Stroke, pos2};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

const BARS: usize = 120;

/// One drawn series, aligned to the preview's bars.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub values: Vec<Option<f64>>,
    pub color: Color32,
    /// Drawn as columns up from zero (a histogram) instead of a line.
    pub columns: bool,
}

/// A mark above or below a bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub bar: usize,
    pub above: bool,
    pub color: Color32,
}

/// What an indicator draws over the synthetic bars.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Preview {
    /// On the price pane; otherwise in a pane under the candles.
    pub overlay: bool,
    pub lines: Vec<Line>,
    pub levels: Vec<f64>,
    pub marks: Vec<Mark>,
    /// Pine drawing objects use bar indexes in a run's output, even for time-anchored drawings.
    pub boxes: Vec<BoxOutput>,
    pub segments: Vec<LineOutput>,
    pub candles: Vec<CandleOutput>,
}

/// The series every preview is drawn over: a rise, a pull-back and a second leg with wicks and
/// uneven volume, so trend, momentum and volume indicators all have something to show.
pub fn bars() -> &'static Arc<Vec<Kline>> {
    static BARS_CELL: OnceLock<Arc<Vec<Kline>>> = OnceLock::new();
    BARS_CELL.get_or_init(|| {
        let mut previous = 100.0_f64;
        let series = (0..BARS)
            .map(|i| {
                let t = i as f64;
                let trend = (t * 0.11).sin() * 15.0 + (t * 0.031).cos() * 7.0 + t * 0.08;
                let wobble = (t * 0.9).sin() * 0.9 + (t * 0.37).cos() * 0.6;
                let close = 100.0 + trend + wobble;
                let open = previous;
                previous = close;
                let wick = 0.8 + (t * 1.3).sin().abs() * 1.6;
                Kline {
                    open_time: 1_700_000_000_000 + i as i64 * 3_600_000,
                    close_time: 1_700_000_000_000 + (i as i64 + 1) * 3_600_000 - 1,
                    open,
                    high: open.max(close) + wick,
                    low: open.min(close) - wick,
                    close,
                    volume: 800.0 + (t * 0.5).sin().abs() * 900.0 + (t * 0.13).cos().abs() * 400.0,
                }
            })
            .collect();
        Arc::new(series)
    })
}

fn symbol() -> SymbolInfo {
    SymbolInfo {
        ticker: "PREVIEW".into(),
        ticker_id: "DEGENVIEW:PREVIEW".into(),
        currency: "USD".into(),
        kind: "crypto".into(),
        base_currency: None,
        ..SymbolInfo::default()
    }
}

fn line(values: Vec<Option<f64>>, color: Color32) -> Line {
    Line {
        values,
        color,
        columns: false,
    }
}

/// The preview of a native indicator, computed from the shared bars.
pub fn native(kind: BuiltIn) -> Preview {
    let bars = bars();
    match kind {
        BuiltIn::Ema => Preview {
            overlay: true,
            lines: vec![line(ema(bars, 20), theme::EMA)],
            ..Preview::default()
        },
        BuiltIn::Bollinger => {
            let (upper, middle, lower) = bollinger(bars, 20, 2.0);
            Preview {
                overlay: true,
                lines: vec![
                    line(upper, theme::BOLLINGER),
                    line(middle, theme::BOLLINGER.gamma_multiply(0.6)),
                    line(lower, theme::BOLLINGER),
                ],
                ..Preview::default()
            }
        }
        BuiltIn::TrendFlips => Preview {
            overlay: true,
            marks: supertrend_flips(bars, 10, 3.0)
                .into_iter()
                .enumerate()
                .filter_map(|(bar, flip)| {
                    flip.map(|up| Mark {
                        bar,
                        above: !up,
                        color: if up { theme::up() } else { theme::down() },
                    })
                })
                .collect(),
            ..Preview::default()
        },
        BuiltIn::Volume => Preview {
            overlay: false,
            lines: vec![Line {
                values: bars.iter().map(|bar| Some(bar.volume)).collect(),
                color: theme::up().gamma_multiply(0.6),
                columns: true,
            }],
            ..Preview::default()
        },
    }
}

/// The preview of a Pine script's run over the shared bars: its plots, horizontal levels and
/// markers. `None` when it failed to run.
fn pine(output: &VisualOutput, failure: Option<&Diagnostic>) -> Option<Preview> {
    if failure.is_some() {
        return None;
    }
    let mut preview = Preview {
        overlay: output.overlay,
        levels: output
            .hlines
            .iter()
            .filter(|level| level.display & DISPLAY_PANE != 0)
            .map(|level| level.value)
            .collect(),
        ..Preview::default()
    };
    for plot in &output.plots {
        if plot.force_overlay || plot.display & DISPLAY_PANE == 0 || !is_visible(plot.color) {
            continue;
        }
        let mut values: Vec<_> = (0..plot.values.len())
            .map(|slot| plot.drawn_value(slot))
            .collect();
        values.resize(BARS, None);
        preview.lines.push(Line {
            values,
            color: rgba(plot.color),
            columns: matches!(plot.style, PlotStyle::Columns | PlotStyle::Histogram),
        });
    }
    for marker in &output.markers {
        for (bar, shown) in marker.values.iter().enumerate() {
            if *shown && bar < BARS {
                preview.marks.push(Mark {
                    bar,
                    above: matches!(marker.location, MarkerLocation::AboveBar),
                    color: rgba(
                        marker
                            .colors
                            .get(bar)
                            .copied()
                            .flatten()
                            .unwrap_or(marker.color),
                    ),
                });
            }
        }
    }
    preview.candles = output
        .candles
        .iter()
        .filter(|item| item.display & DISPLAY_PANE != 0)
        .cloned()
        .map(CandleOutput::finished)
        .filter(|item| {
            item.bars
                .iter()
                .flatten()
                .any(|bar| visible_candle(item.bar_style, bar))
        })
        .collect();
    if output.overlay {
        preview.boxes = output
            .boxes
            .iter()
            .filter(|item| {
                item.is_complete()
                    && (item.background_color.is_some_and(is_visible)
                        || (item.border_width > 0 && item.border_color.is_some_and(is_visible)))
            })
            .cloned()
            .collect();
        preview.segments = output
            .lines
            .iter()
            .filter(|item| item.is_complete() && is_visible(item.color))
            .cloned()
            .collect();
    }
    (!preview.lines.is_empty()
        || !preview.marks.is_empty()
        || !preview.boxes.is_empty()
        || !preview.segments.is_empty()
        || !preview.candles.is_empty())
    .then_some(preview)
}

/// The cache the picker draws from.
#[derive(Default)]
pub struct Previews {
    ready: HashMap<EntryKey, Option<Arc<Preview>>>,
    runs: Option<BatchRun<EntryKey>>,
}

impl Previews {
    /// Starts running every bundled script, once.
    fn start(&mut self, ctx: &egui::Context) {
        if self.runs.is_some() {
            return;
        }
        let scripts = bundled::ALL
            .iter()
            .map(|indicator| (EntryKey::Bundled(indicator.id), indicator.source.to_owned()))
            .collect();
        self.runs = Some(BatchRun::start(
            scripts,
            Arc::clone(bars()),
            symbol(),
            ctx.clone(),
        ));
    }

    /// The preview of `entry` if it is ready; starts the work the first time it is asked for.
    pub fn get(&mut self, ctx: &egui::Context, entry: &CatalogEntry) -> Option<Arc<Preview>> {
        self.start(ctx);
        if let Some(runs) = &self.runs {
            for Finished {
                key,
                output,
                failure,
            } in runs.finished()
            {
                let preview = pine(&output, failure.as_ref());
                self.ready.insert(key, preview.map(Arc::new));
            }
        }
        match &entry.key {
            EntryKey::Native(kind) => self
                .ready
                .entry(entry.key.clone())
                .or_insert_with(|| Some(Arc::new(native(*kind))))
                .clone(),
            EntryKey::Bundled(_) => self.ready.get(&entry.key).cloned().flatten(),
            EntryKey::Script(_) => None,
        }
    }

    /// Whether `entry` has no preview and will not get one (a script, or one that failed).
    pub fn is_missing(&self, entry: &CatalogEntry) -> bool {
        match &entry.key {
            EntryKey::Script(_) => true,
            EntryKey::Native(_) => false,
            EntryKey::Bundled(_) => matches!(self.ready.get(&entry.key), Some(None)),
        }
    }
}

/// Paints the candles and `preview` into `rect`. With no preview only the candles are drawn.
pub fn paint(painter: &Painter, rect: Rect, preview: Option<&Preview>) {
    let painter = painter.with_clip_rect(rect);
    let bars = bars();
    let overlay = preview.is_none_or(|preview| preview.overlay);
    let price = if overlay {
        rect
    } else {
        Rect::from_min_max(
            rect.min,
            pos2(rect.right(), rect.top() + rect.height() * 0.58),
        )
    };
    // A profile may be drawn to the right of the newest candle. Reserve real future slots,
    // capped at the candle count so a remote anchor cannot shrink the chart to nothing.
    let last = bars.len() as i64 - 1;
    let reach = preview
        .filter(|preview| preview.overlay)
        .into_iter()
        .flat_map(|preview| {
            preview
                .boxes
                .iter()
                .flat_map(|item| [item.left, item.right])
                .chain(preview.segments.iter().flat_map(|item| [item.x1, item.x2]))
        })
        .max()
        .unwrap_or(last);
    let last = reach.clamp(last, last + bars.len() as i64);
    let slots = (last + 1) as f32;
    let (mut low, mut high) = bars.iter().fold((f64::MAX, f64::MIN), |(low, high), bar| {
        (low.min(bar.low), high.max(bar.high))
    });
    if overlay && let Some(preview) = preview {
        // Bands and clouds that leave the candles' range still fit.
        for value in preview
            .lines
            .iter()
            .filter(|line| !line.columns)
            .flat_map(|line| line.values.iter().flatten())
            .filter(|value| value.is_finite())
        {
            low = low.min(*value);
            high = high.max(*value);
        }
        for item in &preview.boxes {
            if item.left.min(item.right) <= last && item.left.max(item.right) >= 0
                || item.extend.extends_left()
                || item.extend.extends_right()
            {
                low = low.min(item.top.min(item.bottom));
                high = high.max(item.top.max(item.bottom));
            }
        }
        for item in &preview.segments {
            if item.x1.min(item.x2) <= last && item.x1.max(item.x2) >= 0
                || item.extend.extends_left()
                || item.extend.extends_right()
            {
                low = low.min(item.y1.min(item.y2));
                high = high.max(item.y1.max(item.y2));
            }
        }
    }
    if let Some(preview) = preview {
        for item in preview
            .candles
            .iter()
            .filter(|item| overlay || item.force_overlay)
        {
            for bar in item
                .bars
                .iter()
                .take(bars.len())
                .flatten()
                .filter(|bar| visible_candle(item.bar_style, bar))
            {
                low = low.min(bar.low.min(bar.open).min(bar.close).min(bar.high));
                high = high.max(bar.high.max(bar.open).max(bar.close).max(bar.low));
            }
        }
    }
    let inset = price.shrink2(egui::vec2(4.0, 6.0));
    let x_index = |i: i64| inset.left() + inset.width() * (i as f32 + 0.5) / slots;
    let x_of = |i: usize| x_index(i as i64);
    let y_of = |value: f64| {
        inset.bottom() - inset.height() * ((value - low) / (high - low).max(1e-9)) as f32
    };
    let step = inset.width() / slots;
    for (i, bar) in bars.iter().enumerate() {
        let color = if bar.close >= bar.open {
            theme::up()
        } else {
            theme::down()
        }
        .gamma_multiply(if preview.is_some() { 0.45 } else { 0.8 });
        let x = x_of(i);
        painter.line_segment(
            [pos2(x, y_of(bar.high)), pos2(x, y_of(bar.low))],
            Stroke::new(0.8, color),
        );
        let (top, bottom) = (y_of(bar.open.max(bar.close)), y_of(bar.open.min(bar.close)));
        painter.rect_filled(
            Rect::from_min_max(
                pos2(x - step * 0.32, top),
                pos2(x + step * 0.32, bottom.max(top + 0.8)),
            ),
            0.0,
            color,
        );
    }
    let Some(preview) = preview else { return };
    draw_candles(
        &painter.with_clip_rect(inset),
        preview
            .candles
            .iter()
            .filter(|item| overlay || item.force_overlay),
        &x_of,
        &y_of,
        step,
    );

    if overlay {
        let drawings = painter.with_clip_rect(inset);
        for item in &preview.boxes {
            let anchored = Rect::from_two_pos(
                pos2(x_index(item.left), y_of(item.top)),
                pos2(x_index(item.right), y_of(item.bottom)),
            );
            let width = item.border_width.min(2) as f32;
            let drawn = extended_box(anchored, item.extend, inset, width);
            if !drawn.intersects(inset) {
                continue;
            }
            if let Some(fill) = item.background_color.filter(|color| is_visible(*color)) {
                drawings.rect_filled(drawn.intersect(inset), 0.0, rgba(fill));
            }
            if let Some(border) = item.border_color.filter(|color| is_visible(*color))
                && width > 0.0
            {
                drawings.rect_stroke(
                    drawn,
                    0.0,
                    Stroke::new(width, rgba(border)),
                    egui::StrokeKind::Inside,
                );
            }
        }
        for item in &preview.segments {
            let a = pos2(x_index(item.x1), y_of(item.y1));
            let b = pos2(x_index(item.x2), y_of(item.y2));
            let (a, b) = extended_line(a, b, item.extend, inset);
            drawings.line_segment(
                [a, b],
                Stroke::new(item.width.clamp(1, 2) as f32, rgba(item.color)),
            );
        }
        draw_lines(&painter, preview, inset, &x_of, &|value| y_of(value), step);
        for mark in &preview.marks {
            let Some(bar) = bars.get(mark.bar) else {
                continue;
            };
            let y = if mark.above {
                y_of(bar.high) - 4.0
            } else {
                y_of(bar.low) + 4.0
            };
            painter.circle_filled(pos2(x_of(mark.bar), y), 2.2, mark.color);
        }
        return;
    }

    // A pane under the candles with its own scale.
    let pane = Rect::from_min_max(pos2(rect.left(), price.bottom()), rect.max);
    painter.hline(pane.x_range(), pane.top(), Stroke::new(1.0, theme::ink(18)));
    let inner = pane.shrink2(egui::vec2(4.0, 5.0));
    let mut values: Vec<f64> = preview.levels.clone();
    for line in &preview.lines {
        values.extend(line.values.iter().flatten());
        if line.columns {
            values.push(0.0);
        }
    }
    for item in preview.candles.iter().filter(|item| !item.force_overlay) {
        for bar in item
            .bars
            .iter()
            .take(bars.len())
            .flatten()
            .filter(|bar| visible_candle(item.bar_style, bar))
        {
            values.extend([bar.open, bar.high, bar.low, bar.close]);
        }
    }
    let (low, high) = values
        .iter()
        .filter(|value| value.is_finite())
        .fold((f64::MAX, f64::MIN), |(low, high), v| {
            (low.min(*v), high.max(*v))
        });
    if low > high {
        return;
    }
    let span = (high - low).max(1e-9);
    let y_pane = |value: f64| inner.bottom() - inner.height() * ((value - low) / span) as f32;
    for level in &preview.levels {
        painter.hline(
            inner.x_range(),
            y_pane(*level),
            Stroke::new(0.8, theme::ink(30)),
        );
    }
    draw_candles(
        &painter.with_clip_rect(inner),
        preview.candles.iter().filter(|item| !item.force_overlay),
        &x_of,
        &y_pane,
        step,
    );
    draw_lines(&painter, preview, inner, &x_of, &y_pane, step);
}

fn visible_candle(bar_style: bool, bar: &CandleBar) -> bool {
    [bar.open, bar.high, bar.low, bar.close]
        .iter()
        .all(|v| v.is_finite())
        && (bar.color.is_some_and(is_visible)
            || (!bar_style
                && (bar.wick_color.is_some_and(is_visible)
                    || bar.border_color.is_some_and(is_visible))))
}

fn draw_candles<'a>(
    painter: &Painter,
    candles: impl Iterator<Item = &'a CandleOutput>,
    x_of: &dyn Fn(usize) -> f32,
    y_of: &dyn Fn(f64) -> f32,
    step: f32,
) {
    for item in candles {
        for (i, bar) in item.bars.iter().take(BARS).enumerate() {
            let Some(bar) = bar
                .as_ref()
                .filter(|bar| visible_candle(item.bar_style, bar))
            else {
                continue;
            };
            let x = x_of(i);
            let high = bar.high.max(bar.low).max(bar.open).max(bar.close);
            let low = bar.low.min(bar.high).min(bar.open).min(bar.close);
            let open = y_of(bar.open);
            let close = y_of(bar.close);
            if item.bar_style {
                if let Some(color) = bar.color.filter(|color| is_visible(*color)) {
                    let stroke = Stroke::new(0.8, rgba(color));
                    painter.line_segment([pos2(x, y_of(high)), pos2(x, y_of(low))], stroke);
                    painter.line_segment([pos2(x - step * 0.32, open), pos2(x, open)], stroke);
                    painter.line_segment([pos2(x, close), pos2(x + step * 0.32, close)], stroke);
                }
                continue;
            }
            if let Some(wick) = bar.wick_color.filter(|color| is_visible(*color)) {
                painter.line_segment(
                    [pos2(x, y_of(high)), pos2(x, y_of(low))],
                    Stroke::new(0.8, rgba(wick)),
                );
            }
            let body = Rect::from_min_max(
                pos2(x - step * 0.32, open.min(close)),
                pos2(x + step * 0.32, open.max(close).max(open.min(close) + 0.8)),
            );
            if let Some(fill) = bar.color.filter(|color| is_visible(*color)) {
                painter.rect_filled(body, 0.0, rgba(fill));
            }
            if let Some(border) = bar.border_color.filter(|color| is_visible(*color)) {
                painter.rect_stroke(
                    body,
                    0.0,
                    Stroke::new(0.6, rgba(border)),
                    egui::StrokeKind::Inside,
                );
            }
        }
    }
}

fn draw_lines(
    painter: &Painter,
    preview: &Preview,
    area: Rect,
    x_of: &dyn Fn(usize) -> f32,
    y_of: &dyn Fn(f64) -> f32,
    step: f32,
) {
    for line in &preview.lines {
        if line.columns {
            let base = y_of(0.0f64.max(0.0)).clamp(area.top(), area.bottom());
            for (i, value) in line.values.iter().enumerate() {
                let Some(value) = value else { continue };
                let x = x_of(i);
                painter.rect_filled(
                    Rect::from_x_y_ranges(
                        (x - step * 0.34)..=(x + step * 0.34),
                        y_of(*value).min(base)..=y_of(*value).max(base).max(y_of(*value) + 0.8),
                    ),
                    0.0,
                    line.color,
                );
            }
            continue;
        }
        let mut run: Vec<Pos2> = Vec::new();
        let flush = |run: &mut Vec<Pos2>| {
            if run.len() > 1 {
                painter.add(Shape::line(
                    std::mem::take(run),
                    Stroke::new(1.4, line.color),
                ));
            }
            run.clear();
        };
        for (i, value) in line.values.iter().enumerate() {
            match value {
                Some(value) if value.is_finite() => run.push(pos2(x_of(i), y_of(*value))),
                _ => flush(&mut run),
            }
        }
        flush(&mut run);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::work_queue::wait_until;

    #[test]
    fn the_shared_bars_are_valid_candles() {
        let bars = bars();
        assert_eq!(bars.len(), BARS);
        for bar in bars.iter() {
            assert!(bar.high >= bar.open.max(bar.close) && bar.low <= bar.open.min(bar.close));
        }
    }

    #[test]
    fn every_native_has_something_to_draw() {
        for kind in BuiltIn::ALL {
            let preview = native(kind);
            assert!(
                !preview.lines.is_empty() || !preview.marks.is_empty(),
                "{}",
                kind.menu_title()
            );
        }
        assert!(native(BuiltIn::Ema).overlay);
    }

    #[test]
    fn every_bundled_script_previews_and_agrees_on_its_pane() {
        for indicator in &bundled::ALL {
            let (output, failure) = crate::host::pine::run_script_checked(
                indicator.source,
                bars(),
                &symbol(),
                &HashMap::new(),
            );
            let preview = pine(&output, failure.as_ref())
                .unwrap_or_else(|| panic!("{} has no preview", indicator.name.msgid()));
            assert_eq!(
                preview.overlay,
                indicator.overlay,
                "{}",
                indicator.name.msgid()
            );
            if indicator.id == "williams-fractals" {
                assert!(!preview.marks.is_empty(), "fractals are marks");
            } else if indicator.id == "slexo-cvd-pro" {
                assert!(
                    preview
                        .candles
                        .iter()
                        .any(|item| item.bars.iter().flatten().count() > 10),
                    "CVD draws real candles"
                );
                assert!(
                    preview
                        .lines
                        .iter()
                        .any(|line| line.values.iter().flatten().count() > 10),
                    "CVD draws EMA lines"
                );
            } else if indicator.id == "slexo-hybrid-svp" {
                assert!(!preview.boxes.is_empty(), "SVP draws profile boxes");
                assert!(!preview.segments.is_empty(), "SVP draws profile levels");
            } else {
                assert!(
                    preview
                        .lines
                        .iter()
                        .any(|line| line.values.iter().flatten().count() > 10),
                    "{} drew a line with almost no values",
                    indicator.name.msgid()
                );
            }
        }
    }

    #[test]
    fn a_drawing_only_overlay_has_a_visible_preview() {
        let source = r#"//@version=6
indicator("Drawing preview", overlay=true)
if barstate.islast
    box.new(bar_index - 10, high, bar_index + 5, low, bgcolor=color.aqua, border_width=0)
    line.new(bar_index - 10, close, bar_index + 5, close, color=color.fuchsia)
"#;
        let (output, failure) =
            crate::host::pine::run_script_checked(source, bars(), &symbol(), &HashMap::new());
        let preview = pine(&output, failure.as_ref()).expect("drawing-only preview");
        assert!(preview.lines.is_empty() && preview.marks.is_empty());
        assert_eq!(preview.boxes.len(), 1);
        assert_eq!(preview.segments.len(), 1);
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(200.0, 100.0));
        let mut frame = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ui| {
                paint(ui.painter(), rect, Some(&preview));
            },
        );
        frame.textures_delta.clear();
        let box_color = rgba(preview.boxes[0].background_color.unwrap());
        let line_color = rgba(preview.segments[0].color);
        assert!(frame.shapes.iter().any(|shape| matches!(&shape.shape, Shape::Rect(r) if r.fill == box_color && r.rect.is_positive())));
        assert!(frame.shapes.iter().any(|shape| matches!(&shape.shape, Shape::LineSegment { points, stroke } if stroke.color == line_color && points[0] != points[1])));
    }

    #[test]
    fn a_pane_of_pine_candles_draws_its_own_candle_colors() {
        let source = r#"//@version=6
indicator("Candle preview")
plotcandle(open*1000, high*1000, low*1000, close*1000, color=color.aqua, wickcolor=color.fuchsia, bordercolor=color.aqua)
plotcandle(open, high, low, close, color=color.red, display=display.none)
plot(close, display=display.data_window)
"#;
        let (output, failure) =
            crate::host::pine::run_script_checked(source, bars(), &symbol(), &HashMap::new());
        let preview = pine(&output, failure.as_ref()).expect("candle preview");
        assert!(!preview.overlay);
        assert!(preview.lines.is_empty());
        assert_eq!(preview.candles.len(), 1);
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(200.0, 100.0));
        let mut frame = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ui| {
                paint(ui.painter(), rect, Some(&preview));
            },
        );
        frame.textures_delta.clear();
        let fill = rgba(
            preview.candles[0]
                .bars
                .iter()
                .flatten()
                .next()
                .unwrap()
                .color
                .unwrap(),
        );
        assert!(frame.shapes.iter().any(|shape| matches!(&shape.shape, Shape::Rect(r) if r.fill == fill && r.rect.top() >= rect.height()*0.58 && r.rect.bottom() <= rect.bottom())));
    }

    #[test]
    fn previews_arrive_from_the_worker_and_natives_are_immediate() {
        let ctx = egui::Context::default();
        let mut previews = Previews::default();
        let catalog = crate::model::indicators::catalog::all(&[]);
        let ema = catalog
            .iter()
            .find(|entry| entry.key == EntryKey::Native(BuiltIn::Ema))
            .unwrap();
        assert!(previews.get(&ctx, ema).is_some());
        let macd = catalog
            .iter()
            .find(|entry| entry.key == EntryKey::Bundled("macd"))
            .unwrap();
        wait_until("the worker never delivered", || {
            previews.get(&ctx, macd).is_some()
        });
        assert!(!previews.is_missing(macd));
    }
}
