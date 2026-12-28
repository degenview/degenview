//! Paints a Pine script's visual output onto a chart: over the candles for `overlay=true`
//! scripts, or into a script pane for the rest. A port of `PineChartLayer` and its
//! `+Plots / +Drawings / +Markers / +Tables` extensions; the geometry it needs lives in
//! `pine_geometry` and is tested there.
//!
//! The caller owns the chart's coordinate system and hands it in as two closures: where a visible
//! candle slot sits horizontally (slots may be negative or past the last candle, for drawings
//! anchored outside the view) and where a price sits vertically. Per-bar series are right-aligned
//! with the candles; drawing objects carry absolute `bar_index` coordinates.
//!
//! Filled shapes are triangle meshes (egui's polygon fill assumes convex shapes): quad strips for
//! fills and areas, and a fan from the centroid for closed polylines, which is exact for convex and
//! star-shaped outlines.

use crate::model::chart::look::drawn_extremes;
use crate::ui::chart::canvas;
use crate::ui::chart::series::{
    WICK_WIDTH, candle_half_width, snap_candle, snap_column, snap_rows,
};
use crate::ui::pine::geometry::{
    self as geometry, LabelGlyph, LabelShape, arrowhead, arrowheads, band_triangles,
    block_font_size, box_text_placement, candle_index_for_bar, dash_pattern, extended_box,
    extended_line, faded, is_visible, label_font_size, label_layout, plot_dashes, polyline_points,
    rgba, series_index,
};
use degenview_market_core::Kline;
use degenview_pine::compiler::program::VisualOutput;
use degenview_pine::outputs::{
    DISPLAY_PANE, FillAnchors, FillGradient, FillOutput, FontFamily, LabelOutput, LabelStyle,
    LineExtend, LineOutput, MarkerLocation, MarkerOutput, MarkerShape, PlotOutput, PlotStyle,
    ScreenCorner, ScreenLabelOutput, Size, TableOutput, TextAlign, YLocation,
};
use degenview_pine::strategy::StrategyReport;
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, Vec2,
    epaint::{Mesh, Vertex, WHITE_UV},
    text::LayoutJob,
};

/// Profit and loss colours, shared with the strategy report.
pub const WIN_COLOR: u32 = 0x26a6_9aff;
pub const LOSS_COLOR: u32 = 0xef53_50ff;

const AREA_OPACITY: f32 = 0.3;
/// The corner radius of a `label.new` bubble.
const LABEL_RADIUS: f32 = 3.0;
/// Top space kept clear of the chart header and script legend for MQL screen-anchored labels.
const SCREEN_LABEL_HEADER: f32 = 44.0;
const CROSS_HALF_SIZE: f32 = 3.0;
/// How far from its bar a `plotarrow()` tip stands.
const MARKER_OFFSET: f32 = 8.0;
/// The width of the arms of a `shape.cross` or `shape.xcross`.
const CROSS_WIDTH: f32 = 2.0;

/// A place a script gave a tooltip: a label, or a table cell. `rect` is what was drawn, so the
/// hover and the picture agree.
#[derive(Clone, Debug, PartialEq)]
pub struct HoverTarget {
    pub rect: Rect,
    pub text: String,
}

/// The tooltip under `pointer`: the last target that holds it, as the later one is drawn on top
/// (tables over labels).
pub fn target_at(targets: &[HoverTarget], pointer: Pos2) -> Option<&HoverTarget> {
    targets
        .iter()
        .rev()
        .find(|target| target.rect.contains(pointer))
}

/// The tooltips of every script on the chart, last drawn last: the labels of `layers`, which
/// come in the order they are painted, then every script's tables, which lie over them all.
/// Layers with no tooltip are not measured.
pub fn hover_targets_in_order(layers: &[&PineLayer<'_>], painter: &Painter) -> Vec<HoverTarget> {
    let with_tips: Vec<&PineLayer> = layers
        .iter()
        .copied()
        .filter(|layer| layer.has_tooltips())
        .collect();
    let mut targets = Vec::new();
    for layer in &with_tips {
        targets.extend(layer.label_targets(painter));
    }
    for layer in &with_tips {
        targets.extend(layer.table_targets(painter));
    }
    targets
}

pub struct PineLayer<'a> {
    pub pine: &'a VisualOutput,
    /// The candles in view; per-bar series are right-aligned with these, ending `tail` bars before
    /// the last one when the chart is scrolled back.
    pub candles: &'a [Kline],
    /// How many bars lie after the last one in view.
    pub tail: usize,
    /// In its own pane, where the chart's trades have no place.
    pub in_pane: bool,
    /// The y of the lines `location.top` and `bottom` markers stand from: where the price scale's
    /// top and bottom margins end, and in a script pane where its highest and lowest values are.
    pub margins: egui::Rangef,
    /// The plot area that drawings are clipped to and tables are pinned inside.
    pub plot: Rect,
    /// The width of one candle slot.
    pub slot_width: f32,
    /// The x of the centre of visible candle slot `i` (negative or past the end allowed).
    pub x_for_index: &'a dyn Fn(i64) -> f32,
    /// The width of the slot of visible bar `i`: wider or narrower on Volume Candles only.
    pub width_for: &'a dyn Fn(i64) -> f32,
    /// The y of a value the script wrote (a plot, a drawing's price, `location.absolute`): a price
    /// on the chart's axis, a value of the pane's own scale in a script pane, or of the hidden
    /// scale of an overlay on `scale.none`.
    pub y_for: &'a dyn Fn(f64) -> f32,
    /// The y of a price of the chart: what hangs off a candle (the high and low a label or marker
    /// sits against) and what a strategy traded at. It differs from `y_for` only on `scale.none`.
    pub price_y: &'a dyn Fn(f64) -> f32,
    /// Whether prices grow downward. What hangs off a bar keeps its side of the price, so it
    /// swaps its side of the screen: `location.abovebar` stands past the high, which is now
    /// lower down. Shapes and labels are not turned over; they point as they always do.
    pub inverted: bool,
}

/// `barcolor()` for visible candle `index` of `count` (the last of them `tail` bars before the
/// newest), if the script coloured it. A script may call `barcolor()` more than once; the last
/// call that gave the bar a colour (not `na`) wins.
pub fn bar_color_at(
    pine: &VisualOutput,
    count: usize,
    tail: usize,
    index: usize,
) -> Option<Color32> {
    pine.bar_colors
        .iter()
        .rev()
        .find_map(|series| {
            series_index(series.colors.len(), count + tail, index)
                .and_then(|slot| series.colors[slot])
        })
        .map(rgba)
}

// MARK: Mesh helpers

fn vertex(pos: Pos2, color: Color32) -> Vertex {
    Vertex {
        pos,
        uv: WHITE_UV,
        color,
    }
}

/// A filled quad `a, b, c, d` (in order around the outline).
fn quad(mesh: &mut Mesh, corners: [Pos2; 4], colors: [Color32; 4]) {
    let base = mesh.vertices.len() as u32;
    for (corner, color) in corners.into_iter().zip(colors) {
        mesh.vertices.push(vertex(corner, color));
    }
    mesh.indices
        .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
}

/// One filled triangle.
fn triangle(mesh: &mut Mesh, corners: [Pos2; 3], color: Color32) {
    let base = mesh.vertices.len() as u32;
    mesh.vertices
        .extend(corners.map(|corner| vertex(corner, color)));
    mesh.indices.extend([base, base + 1, base + 2]);
}

/// A polygon filled as a fan from its centroid.
fn fan(mesh: &mut Mesh, points: &[Pos2], color: Color32) {
    if points.len() < 3 {
        return;
    }
    let count = points.len() as f32;
    let centre = Pos2::new(
        points.iter().map(|p| p.x).sum::<f32>() / count,
        points.iter().map(|p| p.y).sum::<f32>() / count,
    );
    let base = mesh.vertices.len() as u32;
    mesh.vertices.push(vertex(centre, color));
    for point in points {
        mesh.vertices.push(vertex(*point, color));
    }
    for index in 0..points.len() as u32 {
        let next = (index + 1) % points.len() as u32;
        mesh.indices
            .extend([base, base + 1 + index, base + 1 + next]);
    }
}

fn paint_mesh(painter: &Painter, mesh: Mesh) {
    if !mesh.is_empty() {
        painter.add(Shape::mesh(mesh));
    }
}

/// A stroke along `points` in a dash pattern (solid when the pattern is empty).
fn stroke_path(painter: &Painter, points: &[Pos2], stroke: Stroke, dashes: &[f32]) {
    if points.len() < 2 {
        return;
    }
    if let [dash, gap] = dashes {
        painter.extend(canvas::dashed(
            points,
            painter.clip_rect(),
            stroke,
            *dash,
            *gap,
        ));
    } else {
        painter.add(Shape::line(points.to_vec(), stroke));
    }
}

/// The face a script asked for its text (`font.family_*`), at `size` points.
fn font_id(size: f32, family: FontFamily) -> FontId {
    match family {
        FontFamily::Default => FontId::proportional(size),
        FontFamily::Monospace => FontId::monospace(size),
    }
}

fn text_at(painter: &Painter, text: &str, font: FontId, color: Color32, at: Pos2, anchor: Align2) {
    aligned_text_at(painter, text, font, color, at, anchor, Align::Min);
}

/// [`text_at`] with the lines of a text of several set against each other as `lines` says.
fn aligned_text_at(
    painter: &Painter,
    text: &str,
    font: FontId,
    color: Color32,
    at: Pos2,
    anchor: Align2,
    lines: Align,
) {
    let mut job = LayoutJob::simple(text.to_owned(), font, color, f32::INFINITY);
    job.halign = lines;
    let galley = painter.layout_job(job);
    let rect = anchor.anchor_size(at, galley.size());
    // A galley of centred or right-aligned lines starts left of its own origin.
    painter.galley(rect.min - galley.rect.min.to_vec2(), galley, color);
}

fn measure(painter: &Painter, text: &str, font: FontId) -> Vec2 {
    painter
        .layout_no_wrap(text.to_owned(), font, Color32::WHITE)
        .size()
}

/// MQL5 font sizes are pixels here; named Pine sizes keep their own scale.
fn screen_label_font(label: &ScreenLabelOutput) -> f32 {
    match label.size {
        Size::Points(points) => f32::from(points),
        other => label_font_size(other),
    }
}

impl PineLayer<'_> {
    // MARK: Coordinates

    fn count(&self) -> usize {
        self.candles.len()
    }

    /// The value of a per-bar series at visible candle `i`.
    fn visible<'s, T>(&self, series: &'s [T], i: usize) -> Option<&'s T> {
        series_index(series.len(), self.count() + self.tail, i).map(|k| &series[k])
    }

    fn visible_opt<T: Copy>(&self, series: &[Option<T>], i: usize) -> Option<T> {
        self.visible(series, i).copied().flatten()
    }

    /// How many slots a series reaching `ahead` bars past the last has to be drawn over: the
    /// candles, and while the newest is among them, the empty slots after it.
    fn slots(&self, ahead: usize) -> usize {
        match self.count() {
            count if count > 0 && self.tail == 0 => count + ahead,
            count => count,
        }
    }

    /// Where [`Self::slot`] reads the `i`th bar in view of a series of `len` bars: a position
    /// counting those bars and then what is past them.
    fn position(&self, len: usize, i: usize) -> Option<usize> {
        match i.checked_sub(self.count()) {
            None => series_index(len, self.count() + self.tail, i),
            Some(past) => (self.tail == 0).then_some(len + past),
        }
    }

    /// [`Self::visible`] for a series that runs on past the last bar with `ahead`.
    fn slot<'s, T>(&self, series: &'s [T], ahead: &'s [T], i: usize) -> Option<&'s T> {
        match i.checked_sub(self.count()) {
            None => self.visible(series, i),
            Some(past) if self.tail == 0 => ahead.get(past),
            Some(_) => None,
        }
    }

    fn slot_opt<T: Copy>(&self, series: &[Option<T>], ahead: &[Option<T>], i: usize) -> Option<T> {
        self.slot(series, ahead, i).copied().flatten()
    }

    fn x_bar(&self, bar: i64) -> f32 {
        (self.x_for_index)(candle_index_for_bar(
            bar,
            self.pine.bar_count.saturating_sub(self.tail),
            self.count(),
        ))
    }

    fn x_at(&self, i: usize) -> f32 {
        (self.x_for_index)(i as i64)
    }

    fn y(&self, price: f64) -> f32 {
        (self.y_for)(price)
    }

    /// The y of `price` on the chart's price axis, whatever scale the script's own values are on.
    fn y_of_price(&self, price: f64) -> f32 {
        (self.price_y)(price)
    }

    /// `gap` points past `candle`'s low, or past its high: where what hangs off a bar sits. Past
    /// is under on an upright scale and over on an inverted one.
    fn off_candle(&self, candle: &Kline, below: bool, gap: f32) -> f32 {
        let (price, outward) = if below {
            (candle.low, gap)
        } else {
            (candle.high, -gap)
        };
        self.y_of_price(price) + if self.inverted { -outward } else { outward }
    }

    /// Whether `location`'s text goes under its shape on the screen: under it on an upright
    /// scale where the marker stands below its bar, and the other way up on an inverted one,
    /// where past the bar is the other way. A pane's edges are of the screen either way.
    fn text_under(&self, location: MarkerLocation) -> bool {
        location.text_below() != (self.inverted && location.hangs_off_bar())
    }

    fn point_bar(&self, bar: i64, price: f64) -> Pos2 {
        Pos2::new(self.x_bar(bar), self.y(price))
    }

    /// A line's two points on screen, run on to the edges of `bounds` as `extend` says.
    fn line_ends(&self, line: &LineOutput, extend: LineExtend, bounds: Rect) -> (Pos2, Pos2) {
        extended_line(
            self.point_bar(line.x1, line.y1),
            self.point_bar(line.x2, line.y2),
            extend,
            bounds,
        )
    }

    /// `barcolor()` for the candle at `index`, if the script set one.
    #[cfg(test)]
    pub fn bar_color(&self, index: usize) -> Option<Color32> {
        bar_color_at(self.pine, self.count(), self.tail, index)
    }

    /// Everything the script draws on the chart, behind the candles: `behind_chart`, or the user
    /// sending it to the back. Trade markers stay in front, see [`Self::draw_trades_in_front`].
    pub fn draw_behind(&self, painter: &Painter) {
        self.draw_visuals(&painter.with_clip_rect(self.plot), true);
    }

    /// The strategy's trades, which sit in front of the candles even when its plots do not.
    pub fn draw_trades_in_front(&self, painter: &Painter) {
        self.draw_strategy_trades(&painter.with_clip_rect(self.plot));
    }

    // MARK: Order

    /// Above the candles, in the chart's deterministic draw order.
    pub fn draw_foreground(&self, painter: &Painter) {
        let clipped = painter.with_clip_rect(self.plot);
        self.draw_visuals(&clipped, true);
        self.draw_strategy_trades(&clipped);
    }

    /// Everything but the strategy's trade markers, which stay in front of the candles even when
    /// the script's own plots sit behind them (`behind_chart`). `plotcandle()` is left out when
    /// `including_candles` is false: it recolours the real candles, so it has to be drawn after them.
    pub fn draw_visuals(&self, painter: &Painter, including_candles: bool) {
        self.draw_fills(painter);
        self.draw_boxes(painter, true);
        if including_candles {
            self.draw_candles(painter);
        }
        self.draw_plots(painter);
        self.draw_linefills(painter);
        self.draw_polylines(painter, true);
        self.draw_lines(painter);
        self.draw_horizontal_lines(painter);
        self.draw_markers(painter);
        self.draw_arrows(painter);
        self.draw_labels(painter);
        self.draw_screen_labels(painter);
    }

    /// What of the script's visuals a pointer can take hold of: its plots, lines and marks.
    /// Backgrounds, fills and tables are left out; the strategy's trades are
    /// [`Self::draw_trades_in_front`], which has its own place in the paint order.
    pub fn draw_targets(&self, painter: &Painter) {
        let painter = painter.with_clip_rect(self.plot);
        self.draw_boxes(&painter, false);
        self.draw_candles(&painter);
        self.draw_plots(&painter);
        self.draw_polylines(&painter, false);
        self.draw_lines(&painter);
        self.draw_horizontal_lines(&painter);
        self.draw_markers(&painter);
        self.draw_arrows(&painter);
        self.draw_labels(&painter);
        self.draw_screen_labels(&painter);
    }

    // MARK: Background

    /// Behind the candles: one candle-width band for each non-empty `bgcolor()` result.
    pub fn draw_background(&self, painter: &Painter) {
        let painter = painter.with_clip_rect(self.plot);
        let mut mesh = Mesh::default();
        for output in &self.pine.backgrounds {
            for i in 0..self.slots(output.ahead.len()) {
                let Some(color) = self.slot_opt(&output.colors, &output.ahead, i) else {
                    continue;
                };
                let x = self.x_at(i);
                let half = (self.width_for)(i as i64) / 2.0;
                let band = Rect::from_min_max(
                    Pos2::new(x - half, self.plot.min.y),
                    Pos2::new(x + half, self.plot.max.y),
                );
                mesh.add_colored_rect(band, rgba(color));
            }
        }
        paint_mesh(&painter, mesh);
    }

    // MARK: plot

    /// Contiguous `plot()` segments. A missing value ends the segment so Pine gaps are not
    /// bridged; the segment ending at a bar takes that bar's colour.
    pub fn draw_plots(&self, painter: &Painter) {
        for output in self
            .pine
            .plots
            .iter()
            .filter(|o| o.display & DISPLAY_PANE != 0)
        {
            let ahead = &output.ahead;
            let point = |i: usize| {
                self.slot_opt(&output.values, &ahead.values, i)
                    .filter(|_| {
                        self.position(output.values.len(), i)
                            .is_some_and(|at| output.draws(at))
                    })
                    .map(|value| Pos2::new(self.x_at(i), self.y(value)))
            };
            let color = |i: usize| {
                self.slot_opt(&output.colors, &ahead.colors, i)
                    .unwrap_or(output.color)
            };
            if matches!(
                output.style,
                PlotStyle::Line | PlotStyle::Stepline | PlotStyle::SteplineDiamond
            ) {
                self.draw_line_plot(painter, output, &point, &color);
            } else {
                self.draw_discrete_plot(painter, output, &point, &color);
            }
        }
    }

    fn draw_line_plot(
        &self,
        painter: &Painter,
        output: &PlotOutput,
        point: &dyn Fn(usize) -> Option<Pos2>,
        color: &dyn Fn(usize) -> u32,
    ) {
        let count = self.slots(output.ahead.values.len());
        let width = output.line_width as f32;
        let dashes = plot_dashes(output.line_style, width);
        let stepped = matches!(
            output.style,
            PlotStyle::Stepline | PlotStyle::SteplineDiamond
        );
        // Where along its dashes the next path starts: they run on over a change of colour, and
        // TradingView counts them back from the line's end, which closes a whole dash. So they stay
        // on the bars while the chart is panned.
        let mut travelled = dashes.map_or(0.0, |(dash, _)| {
            let length: f32 = (1..count)
                .filter_map(|i| Some((point(i - 1)?, point(i)?)))
                .map(|(from, to)| {
                    if stepped {
                        (to.x - from.x).abs() + (to.y - from.y).abs()
                    } else {
                        from.distance(to)
                    }
                })
                .sum();
            dash - length
        });
        let mut i = 0;
        while i < count {
            let Some(start) = point(i) else {
                i += 1;
                continue;
            };
            let run_color = if i + 1 < count {
                color(i + 1)
            } else {
                color(i)
            };
            let mut path = vec![start];
            // Where the value is new: a run's first bar when no earlier run owns it (a run that
            // follows another starts on that one's last bar), and each bar whose value differs.
            let mut changes = if i == 0 || point(i - 1).is_none() {
                vec![start]
            } else {
                Vec::new()
            };
            let mut j = i;
            let mut previous = start;
            while j + 1 < count
                && let Some(next) = point(j + 1)
                && color(j + 1) == run_color
            {
                if stepped {
                    path.push(Pos2::new(next.x, previous.y));
                }
                if next.y != previous.y {
                    changes.push(next);
                }
                path.push(next);
                previous = next;
                j += 1;
            }
            if is_visible(run_color) {
                let stroke = Stroke::new(width, rgba(run_color));
                match dashes {
                    Some((dash, gap)) if path.len() > 1 => painter.extend(canvas::dashed_from(
                        &path,
                        painter.clip_rect(),
                        stroke,
                        dash,
                        gap,
                        travelled,
                    )),
                    _ => stroke_path(painter, &path, stroke, &[]),
                }
                if output.style == PlotStyle::SteplineDiamond {
                    let radius = (output.line_width as f32 * 2.0).max(DIAMOND_RADIUS);
                    for centre in changes {
                        draw_diamond(painter, centre, radius, rgba(run_color));
                    }
                }
            }
            travelled += path
                .windows(2)
                .map(|pair| pair[0].distance(pair[1]))
                .sum::<f32>();
            i = if j == i { i + 1 } else { j };
        }
    }

    /// Histogram, columns, area, circles and cross plot styles.
    fn draw_discrete_plot(
        &self,
        painter: &Painter,
        output: &PlotOutput,
        point: &dyn Fn(usize) -> Option<Pos2>,
        color: &dyn Fn(usize) -> u32,
    ) {
        let base = self.y(output.hist_base);
        if output.style == PlotStyle::Area {
            self.draw_area(painter, output, point, color, base);
            // TradingView outlines an area with a line, in the plot's `linestyle`.
            self.draw_line_plot(painter, output, point, color);
            return;
        }
        let ppp = painter.ctx().pixels_per_point();
        let size = output.line_width.max(1) as f32;
        let mut mesh = Mesh::default();
        for i in 0..self.slots(output.ahead.values.len()) {
            let Some(p) = point(i) else { continue };
            if !is_visible(color(i)) {
                continue;
            }
            let tint = rgba(color(i));
            match output.style {
                PlotStyle::Histogram | PlotStyle::Columns => {
                    let (left, right) = if output.style == PlotStyle::Columns {
                        snap_column(p.x, (self.width_for)(i as i64), ppp)
                    } else {
                        let half = (self.slot_width * 0.35).max(1.0) / 2.0;
                        (p.x - half, p.x + half)
                    };
                    let rect = Rect::from_min_size(
                        Pos2::new(left, p.y.min(base)),
                        Vec2::new(right - left, (base - p.y).abs().max(1.0)),
                    );
                    mesh.add_colored_rect(rect, tint);
                }
                PlotStyle::Circles => {
                    painter.circle_filled(p, size + 1.0, tint);
                }
                _ => {
                    let h = CROSS_HALF_SIZE;
                    let stroke = Stroke::new(size, tint);
                    painter
                        .line_segment([Pos2::new(p.x - h, p.y), Pos2::new(p.x + h, p.y)], stroke);
                    painter
                        .line_segment([Pos2::new(p.x, p.y - h), Pos2::new(p.x, p.y + h)], stroke);
                }
            }
        }
        paint_mesh(painter, mesh);
    }

    /// One filled strip per contiguous run of values, tinted by the run's last bar.
    fn draw_area(
        &self,
        painter: &Painter,
        output: &PlotOutput,
        point: &dyn Fn(usize) -> Option<Pos2>,
        color: &dyn Fn(usize) -> u32,
        base: f32,
    ) {
        let count = self.slots(output.ahead.values.len());
        let mut i = 0;
        while i < count {
            let Some(first) = point(i) else {
                i += 1;
                continue;
            };
            let mut run = vec![first];
            let mut j = i;
            while j + 1 < count
                && let Some(next) = point(j + 1)
            {
                run.push(next);
                j += 1;
            }
            let tint = faded(color(j), AREA_OPACITY);
            let mut mesh = Mesh::default();
            for pair in run.windows(2) {
                quad(
                    &mut mesh,
                    [
                        pair[0],
                        pair[1],
                        Pos2::new(pair[1].x, base),
                        Pos2::new(pair[0].x, base),
                    ],
                    [tint; 4],
                );
            }
            paint_mesh(painter, mesh);
            i = j + 1;
        }
    }

    // MARK: plotcandle and plotbar

    /// `plotcandle()` and `plotbar()`: the script's own OHLC, drawn over (or behind) the chart's
    /// candles at the same width. They are a layer of their own and look the same whatever type
    /// the chart is drawn as: a script that asked for candles gets candles on a Bars chart.
    ///
    /// The wicks reach at least the open and close and the high and low are ordered, whatever the
    /// script's values say; the values themselves are not changed.
    pub fn draw_candles(&self, painter: &Painter) {
        let ppp = painter.ctx().pixels_per_point();
        for output in self
            .pine
            .candles
            .iter()
            .filter(|o| o.display & DISPLAY_PANE != 0)
        {
            for i in 0..self.count() {
                let Some(bar) = self.visible(&output.bars, i).and_then(Option::as_ref) else {
                    continue;
                };
                let x = self.x_at(i);
                let (high, low) = drawn_extremes(bar.open, bar.high, bar.low, bar.close);
                if output.bar_style {
                    self.draw_ohlc_bar(painter, x, bar, (high, low));
                    continue;
                }
                let columns = snap_candle(
                    x,
                    candle_half_width((self.width_for)(i as i64)),
                    WICK_WIDTH,
                    (self.width_for)(i as i64),
                    ppp,
                );
                let rows = snap_rows(
                    self.y(bar.open),
                    self.y(bar.close),
                    self.y(high),
                    self.y(low),
                    ppp,
                );
                if let Some(wick) = bar.wick_color.filter(|c| is_visible(*c)) {
                    let rect = Rect::from_min_max(
                        Pos2::new(columns.wick.0, rows.wick.0),
                        Pos2::new(columns.wick.1, rows.wick.1),
                    );
                    painter.rect_filled(rect, 0.0, rgba(wick));
                }
                let body = Rect::from_min_max(
                    Pos2::new(columns.body.0, rows.body.0),
                    Pos2::new(columns.body.1, rows.body.1),
                );
                if let Some(fill) = bar.color.filter(|c| is_visible(*c)) {
                    painter.rect_filled(body, 0.0, rgba(fill));
                }
                if let Some(border) = bar.border_color.filter(|c| is_visible(*c)) {
                    painter.rect_stroke(
                        body,
                        0.0,
                        Stroke::new(1.0, rgba(border)),
                        egui::StrokeKind::Inside,
                    );
                }
            }
        }
    }

    /// A conventional bar: a stem from the high to the low, the open as a tick to its left and
    /// the close as a tick to its right. Unlike a candle it has no wick or border of its own.
    fn draw_ohlc_bar(
        &self,
        painter: &Painter,
        x: f32,
        bar: &degenview_pine::outputs::CandleBar,
        extremes: (f64, f64),
    ) {
        let Some(color) = bar.color.filter(|c| is_visible(*c)) else {
            return;
        };
        let stroke = Stroke::new((self.slot_width * 0.12).clamp(1.0, 2.5), rgba(color));
        let tick = (self.slot_width * 0.34).clamp(1.5, 7.0);
        let (open, close) = (self.y(bar.open), self.y(bar.close));
        painter.line_segment(
            [
                Pos2::new(x, self.y(extremes.0)),
                Pos2::new(x, self.y(extremes.1)),
            ],
            stroke,
        );
        painter.line_segment([Pos2::new(x - tick, open), Pos2::new(x, open)], stroke);
        painter.line_segment([Pos2::new(x, close), Pos2::new(x + tick, close)], stroke);
    }

    // MARK: fill and hline

    /// `fill()` between two plots or two hlines: one strip per run of bars where both have values
    /// and the fill colour stays the same (or per-bar gradient quads).
    pub fn draw_fills(&self, painter: &Painter) {
        for fill in &self.pine.fills {
            match fill.anchors {
                FillAnchors::Plots(a, b) => self.draw_plot_fill(painter, fill, a, b),
                FillAnchors::Hlines(a, b) => self.draw_hline_fill(painter, fill, a, b),
            }
        }
    }

    fn draw_plot_fill(&self, painter: &Painter, fill: &FillOutput, a: usize, b: usize) {
        let plot = |id| self.pine.plots.iter().find(|p| p.id == id);
        let (Some(a), Some(b)) = (plot(a), plot(b)) else {
            return;
        };
        let ahead = a.ahead.values.len().max(b.ahead.values.len());
        let shown = |i: usize| {
            self.position(a.values.len(), i)
                .is_some_and(|at| fill.draws(at))
        };
        if fill.fill_gaps {
            // Bridged on the screen, so an edge between two bars is straight whatever the scale.
            let bridged = if ahead == 0 {
                fill.bridged(&a.values, &b.values, self.count(), self.tail, &|price| {
                    f64::from(self.y(price))
                })
            } else {
                // The plots whole, past the last bar too. The kept index covers the bars only.
                let unindexed = FillOutput {
                    gap_index: None,
                    ..fill.clone()
                };
                let (count, tail) = match self.tail {
                    0 => (self.count() + ahead, 0),
                    tail => (self.count(), tail + ahead),
                };
                let axis = |price| f64::from(self.y(price));
                unindexed.bridged(&a.through(ahead), &b.through(ahead), count, tail, &axis)
            };
            let pair = |i: usize| -> Option<(f32, f32, f32)> {
                let (top, bottom) = bridged.get(i).copied().flatten().filter(|_| shown(i))?;
                Some((self.x_at(i), top as f32, bottom as f32))
            };
            return self.draw_fill_strips(painter, fill, self.slots(ahead), &pair);
        }
        let pair = |i: usize| -> Option<(f32, f32, f32)> {
            let top = self
                .slot_opt(&a.values, &a.ahead.values, i)
                .filter(|_| shown(i))?;
            let bottom = self.slot_opt(&b.values, &b.ahead.values, i)?;
            Some((self.x_at(i), self.y(top), self.y(bottom)))
        };
        self.draw_fill_strips(painter, fill, self.slots(ahead), &pair);
    }

    /// The band between two levels. With `const` colours it belongs to no bar and spans the plot,
    /// as the levels' lines do; any other colour is drawn bar by bar, as a fill between plots is.
    fn draw_hline_fill(&self, painter: &Painter, fill: &FillOutput, a: usize, b: usize) {
        let level = |id| self.pine.hlines.iter().find(|line| line.id == id);
        // A level without a price (`na`) is not in the output.
        let (Some(a), Some(b)) = (level(a), level(b)) else {
            return;
        };
        let (top, bottom) = (self.y(a.value), self.y(b.value));
        if !fill.constant {
            let pair = |i: usize| Some((self.x_at(i), top, bottom));
            return self.draw_fill_strips(painter, fill, self.count(), &pair);
        }
        let left = (self.plot.min.x, top, bottom);
        let right = (self.plot.max.x, top, bottom);
        let mut mesh = Mesh::default();
        if let Some(gradient) = fill.gradients.iter().flatten().next() {
            self.gradient_quad(&mut mesh, *gradient, left, right);
        } else if let Some(color) = fill.colors.iter().flatten().next() {
            quad(
                &mut mesh,
                [
                    Pos2::new(left.0, top),
                    Pos2::new(right.0, top),
                    Pos2::new(right.0, bottom),
                    Pos2::new(left.0, bottom),
                ],
                [rgba(*color); 4],
            );
        }
        paint_mesh(painter, mesh);
    }

    fn draw_fill_strips(
        &self,
        painter: &Painter,
        fill: &FillOutput,
        count: usize,
        pair: &dyn Fn(usize) -> Option<(f32, f32, f32)>,
    ) {
        if fill.gradients.is_empty() {
            self.draw_flat_fill(painter, fill, count, pair);
        } else {
            self.draw_gradient_fill(painter, fill, count, pair);
        }
    }

    fn draw_gradient_fill(
        &self,
        painter: &Painter,
        fill: &FillOutput,
        count: usize,
        pair: &dyn Fn(usize) -> Option<(f32, f32, f32)>,
    ) {
        let mut mesh = Mesh::default();
        for i in 0..count.saturating_sub(1) {
            let (Some(p), Some(q)) = (pair(i), pair(i + 1)) else {
                continue;
            };
            let Some(gradient) = self.slot_opt(&fill.gradients, &fill.ahead.gradients, i + 1)
            else {
                continue;
            };
            self.gradient_quad(&mut mesh, gradient, p, q);
        }
        paint_mesh(painter, mesh);
    }

    /// One piece of a gradient fill, from `p` to `q`, each `(x, top y, bottom y)`: the colour
    /// runs with the height, between the gradient's two values.
    fn gradient_quad(
        &self,
        mesh: &mut Mesh,
        gradient: FillGradient,
        p: (f32, f32, f32),
        q: (f32, f32, f32),
    ) {
        let (top_y, bottom_y) = (self.y(gradient.top), self.y(gradient.bottom));
        let color_at = |y: f32| {
            let span = bottom_y - top_y;
            let t = if span.abs() < f32::EPSILON {
                0.0
            } else {
                ((y - top_y) / span).clamp(0.0, 1.0)
            };
            let (a, b) = (rgba(gradient.top_color), rgba(gradient.bottom_color));
            let mix =
                |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
            Color32::from_rgba_premultiplied(
                mix(a.r(), b.r()),
                mix(a.g(), b.g()),
                mix(a.b(), b.b()),
                mix(a.a(), b.a()),
            )
        };
        quad(
            mesh,
            [
                Pos2::new(p.0, p.1),
                Pos2::new(q.0, q.1),
                Pos2::new(q.0, q.2),
                Pos2::new(p.0, p.2),
            ],
            [color_at(p.1), color_at(q.1), color_at(q.2), color_at(p.2)],
        );
    }

    fn draw_flat_fill(
        &self,
        painter: &Painter,
        fill: &FillOutput,
        count: usize,
        pair: &dyn Fn(usize) -> Option<(f32, f32, f32)>,
    ) {
        let color = |i: usize| self.slot_opt(&fill.colors, &fill.ahead.colors, i);
        let mut i = 0;
        while i + 1 < count {
            let Some(run_color) = color(i + 1) else {
                i += 1;
                continue;
            };
            if pair(i).is_none() || pair(i + 1).is_none() {
                i += 1;
                continue;
            }
            let mut j = i + 1;
            while j + 1 < count && pair(j + 1).is_some() && color(j + 1) == Some(run_color) {
                j += 1;
            }
            let points: Vec<(f32, f32, f32)> = (i..=j).filter_map(pair).collect();
            let tint = rgba(run_color);
            let mut mesh = Mesh::default();
            for window in points.windows(2) {
                let (p, q) = (window[0], window[1]);
                quad(
                    &mut mesh,
                    [
                        Pos2::new(p.0, p.1),
                        Pos2::new(q.0, q.1),
                        Pos2::new(q.0, q.2),
                        Pos2::new(p.0, p.2),
                    ],
                    [tint; 4],
                );
            }
            paint_mesh(painter, mesh);
            i = j;
        }
    }

    pub fn draw_horizontal_lines(&self, painter: &Painter) {
        for line in self
            .pine
            .hlines
            .iter()
            .filter(|l| l.display & DISPLAY_PANE != 0)
        {
            let y = self.y(line.value);
            stroke_path(
                painter,
                &[Pos2::new(self.plot.min.x, y), Pos2::new(self.plot.max.x, y)],
                Stroke::new(line.width as f32, rgba(line.color)),
                dash_pattern(line.style),
            );
        }
    }

    // MARK: Drawings

    pub fn draw_boxes(&self, painter: &Painter, filled: bool) {
        for item in self.pine.boxes.iter().filter(|b| b.is_complete()) {
            let anchored = Rect::from_two_pos(
                self.point_bar(item.left, item.top),
                self.point_bar(item.right, item.bottom),
            );
            let rect = extended_box(anchored, item.extend, self.plot, item.border_width as f32);
            if filled && let Some(fill) = item.background_color {
                painter.rect_filled(rect, 0.0, rgba(fill));
            }
            if let Some(border) = item.border_color
                && item.border_width > 0
            {
                let corners = [
                    rect.left_top(),
                    rect.right_top(),
                    rect.right_bottom(),
                    rect.left_bottom(),
                    rect.left_top(),
                ];
                stroke_path(
                    painter,
                    &corners,
                    Stroke::new(item.border_width as f32, rgba(border)),
                    dash_pattern(item.border_style),
                );
            }
            if !item.text.is_empty() && is_visible(item.text_color) {
                // As on TradingView, extending a box does not move its text: it is placed by the
                // box's own coordinates.
                let (point, anchor) = box_text_placement(
                    anchored,
                    item.text_horizontal_align,
                    item.text_vertical_align,
                    4.0,
                );
                // TradingView lets a box's text run past the box's sides (a `size.huge` `0123` in a
                // narrow box is wider than it); only its top and bottom hold it.
                let clip = Rect::from_x_y_ranges(painter.clip_rect().x_range(), rect.y_range());
                text_at(
                    &painter.with_clip_rect(clip.intersect(painter.clip_rect())),
                    &item.text,
                    font_id(block_font_size(item.text_size), item.text_font_family),
                    rgba(item.text_color),
                    point,
                    anchor,
                );
            }
        }
    }

    /// The band between a linefill's two lines, under the lines themselves. As on TradingView it
    /// runs on only to the sides both lines extend, and ends where each leaves an area a plot's
    /// size past every edge: that shows when the lines run opposite ways, as the joins of their
    /// ends then cross the view.
    pub fn draw_linefills(&self, painter: &Painter) {
        let bounds = self.plot.expand2(self.plot.size());
        for fill in &self.pine.linefills {
            let (Some(first), Some(second)) = (
                self.pine.lines.iter().find(|l| l.id == fill.line1),
                self.pine.lines.iter().find(|l| l.id == fill.line2),
            ) else {
                continue;
            };
            if !first.is_complete() || !second.is_complete() {
                continue;
            }
            let shared = first.extend.shared(second.extend);
            let (a0, a1) = self.line_ends(first, shared, bounds);
            let (b0, b1) = self.line_ends(second, shared, bounds);
            let mut mesh = Mesh::default();
            for corners in band_triangles([a0, a1, b1, b0]) {
                triangle(&mut mesh, corners, rgba(fill.color));
            }
            paint_mesh(painter, mesh);
        }
    }

    /// Segments (or a spline) through each polyline's points: filled when closed with a fill
    /// colour, stroked in its line colour.
    pub fn draw_polylines(&self, painter: &Painter, filled: bool) {
        for polyline in self.pine.polylines.iter().filter(|p| p.points.len() > 1) {
            let locations: Vec<Pos2> = polyline
                .points
                .iter()
                .map(|point| self.point_bar(point.index, point.price))
                .collect();
            let mut path = polyline_points(&locations, polyline.curved, polyline.closed);
            if filled
                && polyline.closed
                && let Some(fill) = polyline.fill_color
            {
                let mut mesh = Mesh::default();
                fan(&mut mesh, &path, rgba(fill));
                paint_mesh(painter, mesh);
            }
            let Some(color) = polyline.line_color else {
                continue;
            };
            if polyline.width == 0 {
                continue;
            }
            if polyline.closed
                && let Some(first) = path.first().copied()
            {
                path.push(first);
            }
            stroke_path(
                painter,
                &path,
                Stroke::new(polyline.width as f32, rgba(color)),
                dash_pattern(polyline.style),
            );
        }
    }

    pub fn draw_lines(&self, painter: &Painter) {
        for line in &self.pine.vertical_lines {
            let x = self.x_bar(line.x);
            stroke_path(
                painter,
                &[
                    Pos2::new(x, self.plot.top()),
                    Pos2::new(x, self.plot.bottom()),
                ],
                Stroke::new(line.width.max(1) as f32, rgba(line.color)),
                dash_pattern(line.style),
            );
        }
        for line in self.pine.lines.iter().filter(|l| l.is_complete()) {
            let (start, end) = self.line_ends(line, LineExtend::None, self.plot);
            let width = line.width.max(1) as f32;
            // Past the edge by its width, so an extended end's own cut stays out of sight.
            let (from, to) = self.line_ends(line, line.extend, self.plot.expand(width));
            let color = rgba(line.color);
            stroke_path(
                painter,
                &[from, to],
                Stroke::new(width, color),
                dash_pattern(line.style),
            );
            let (show_start, show_end) = arrowheads(line.style);
            let size = width * 2.0 + 6.0;
            for (show, tip, origin) in [(show_start, start, end), (show_end, end, start)] {
                if !show {
                    continue;
                }
                if let Some(points) = arrowhead(tip, origin, size, size / 2.5) {
                    painter.add(Shape::convex_polygon(points.to_vec(), color, Stroke::NONE));
                }
            }
        }
    }

    // MARK: Arrows

    /// `plotarrow()`: an up arrow whose tip sits just under a bar's low for each positive value and
    /// a down arrow just over its high for each negative one. The length is in proportion to the
    /// value against the series' largest (inferred: the reference only says that the larger the
    /// value, the longer the arrow). A script pane reads the same prices on its own scale.
    pub fn draw_arrows(&self, painter: &Painter) {
        for arrow in self
            .pine
            .arrows
            .iter()
            .filter(|a| a.display & DISPLAY_PANE != 0)
        {
            let largest = arrow.largest();
            let ahead = &arrow.ahead;
            for i in 0..self.slots(ahead.values.len()) {
                let Some(value) = self
                    .slot_opt(&arrow.values, &ahead.values, i)
                    .filter(|v| *v != 0.0)
                else {
                    continue;
                };
                let up = value > 0.0;
                let (colors, past) = if up {
                    (&arrow.up_colors, &ahead.up_colors)
                } else {
                    (&arrow.down_colors, &ahead.down_colors)
                };
                let Some(color) = self
                    .slot_opt(colors, past, i)
                    .filter(|color| is_visible(*color))
                else {
                    continue;
                };
                let location = if up {
                    MarkerLocation::BelowBar
                } else {
                    MarkerLocation::AboveBar
                };
                let tip = self.marker_y(location, None, i, MARKER_OFFSET);
                draw_arrow(
                    painter,
                    Pos2::new(self.x_at(i), tip),
                    up,
                    arrow.height(value, largest) as f32,
                    rgba(color),
                );
            }
        }
    }

    // MARK: Labels

    /// Labels draw as a bubble with a pointer toward their anchor; a transparent label colour
    /// leaves just text.
    pub fn draw_labels(&self, painter: &Painter) {
        for label in self.pine.labels.iter().filter(|l| l.is_complete()) {
            let Some(layout) = self.label_geometry(painter, label) else {
                continue;
            };
            let font = font_id(label_font_size(label.size), label.font_family);
            let text = rgba(label.text_color);
            if let Some(fill) = label.color.filter(|c| is_visible(*c)) {
                draw_label_shape(painter, &layout, rgba(fill), LABEL_RADIUS);
            }
            let lines = match label.text_align {
                TextAlign::Left => Align::Min,
                TextAlign::Right => Align::Max,
                _ => Align::Center,
            };
            aligned_text_at(
                painter,
                &label.text,
                font,
                text,
                layout.body.center(),
                Align2::CENTER_CENTER,
                lines,
            );
        }
    }

    /// Screen-anchored text labels (`OBJ_LABEL`): pixel distances from a chart plot corner.
    pub fn draw_screen_labels(&self, painter: &Painter) {
        for label in &self.pine.screen_labels {
            if label.text.is_empty() || !is_visible(label.text_color) {
                continue;
            }
            let rect = self.screen_label_rect(painter, label);
            let font = font_id(screen_label_font(label), label.font_family);
            aligned_text_at(
                painter,
                &label.text,
                font,
                rgba(label.text_color),
                rect.min,
                Align2::LEFT_TOP,
                Align::Min,
            );
        }
    }

    /// Top-anchored labels that would sit under the chart header are moved down as a group so
    /// their rows keep their spacing and the script legend stays readable.
    fn screen_label_shift(&self, painter: &Painter) -> f32 {
        let top = self
            .pine
            .screen_labels
            .iter()
            .filter(|label| {
                matches!(
                    label.corner,
                    ScreenCorner::LeftUpper | ScreenCorner::RightUpper
                )
            })
            .map(|label| self.screen_label_rect_raw(painter, label).min.y)
            .fold(f32::INFINITY, f32::min);
        if top.is_finite() && top < SCREEN_LABEL_HEADER {
            SCREEN_LABEL_HEADER - top
        } else {
            0.0
        }
    }

    fn screen_label_rect(&self, painter: &Painter, label: &ScreenLabelOutput) -> Rect {
        let rect = self.screen_label_rect_raw(painter, label);
        if matches!(
            label.corner,
            ScreenCorner::LeftUpper | ScreenCorner::RightUpper
        ) {
            rect.translate(Vec2::new(0.0, self.screen_label_shift(painter)))
        } else {
            rect
        }
    }

    fn screen_label_rect_raw(&self, painter: &Painter, label: &ScreenLabelOutput) -> Rect {
        let font = font_id(screen_label_font(label), label.font_family);
        let measured = measure(painter, &label.text, font);
        let point = match label.corner {
            ScreenCorner::LeftUpper => {
                Pos2::new(self.plot.left() + label.x, self.plot.top() + label.y)
            }
            ScreenCorner::LeftLower => {
                Pos2::new(self.plot.left() + label.x, self.plot.bottom() - label.y)
            }
            ScreenCorner::RightLower => {
                Pos2::new(self.plot.right() - label.x, self.plot.bottom() - label.y)
            }
            ScreenCorner::RightUpper => {
                Pos2::new(self.plot.right() - label.x, self.plot.top() + label.y)
            }
        };
        let origin = Pos2::new(
            point.x - label.anchor_x * measured.x,
            point.y - label.anchor_y * measured.y,
        );
        Rect::from_min_size(origin, measured)
    }

    /// Where a label sits: its bubble, pointer and glyph, from its anchor and measured text. None
    /// when the bar is not on screen.
    fn label_geometry(
        &self,
        painter: &Painter,
        label: &LabelOutput,
    ) -> Option<geometry::LabelLayout> {
        let y = self.label_y(label)?;
        let anchor = Pos2::new(self.x_bar(label.x), y);
        let font = label_font_size(label.size);
        let measured = measure(painter, &label.text, font_id(font, label.font_family));
        Some(label_layout(
            label.style,
            anchor,
            measured + geometry::label_padding(font),
            geometry::label_pointer(font),
        ))
    }

    /// Where a label's anchor sits vertically: its own price, or off the high / low of its bar by
    /// [`geometry::label_off_bar`] for `yloc.abovebar` / `yloc.belowbar`. None when the bar is
    /// not on screen.
    fn label_y(&self, label: &LabelOutput) -> Option<f32> {
        let below = match label.yloc {
            YLocation::Price => return Some(self.y(label.y)),
            YLocation::AboveBar => false,
            YLocation::BelowBar => true,
        };
        let slot = geometry::candle_index_for_bar(
            label.x,
            self.pine.bar_count.saturating_sub(self.tail),
            self.count(),
        );
        let candle = self.candles.get(usize::try_from(slot).ok()?)?;
        let gap = geometry::label_off_bar(label.style, label_font_size(label.size));
        Some(self.off_candle(candle, below, gap))
    }

    // MARK: Markers

    /// `plotshape` / `plotchar` markers.
    pub fn draw_markers(&self, painter: &Painter) {
        for marker in self
            .pine
            .markers
            .iter()
            .filter(|m| m.display & DISPLAY_PANE != 0)
        {
            let ahead = &marker.ahead;
            for i in 0..self.slots(ahead.values.len()) {
                if self.slot(&marker.values, &ahead.values, i) != Some(&true) {
                    continue;
                }
                let x = self.x_at(i);
                if marker.character.is_none()
                    && matches!(marker.style, MarkerShape::LabelUp | MarkerShape::LabelDown)
                {
                    self.draw_label_shape_marker(painter, marker, i, x);
                    continue;
                }
                let text = self
                    .slot(&marker.texts, &ahead.texts, i)
                    .and_then(Option::as_deref);
                let below = self.text_under(marker.location);
                // How far the marker stands from its bar (a shape's centre, a glyph's capital)
                // and how far the centre of the text's first line does.
                let slot = self.slot_width;
                let stand = match marker.character {
                    Some(_) => geometry::char_stand(marker.size, slot, below),
                    None => geometry::marker_stand(marker.size, slot),
                };
                let font = FontId::proportional(label_font_size(Size::Normal));
                let line = text.map_or(0.0, |_| measure(painter, "A", font.clone()).y);
                // From the marker's point to the centre of the text's first line.
                let past = stand.text - stand.shape;
                let price = self.slot_opt(&marker.prices, &ahead.prices, i);
                let y = self.marker_y(marker.location, price, i, stand.shape) + marker.offset_px;
                let color = rgba(
                    self.slot_opt(&marker.colors, &ahead.colors, i)
                        .unwrap_or(marker.color),
                );
                match &marker.character {
                    Some(glyph) => {
                        let lift = if marker.location == MarkerLocation::Absolute {
                            geometry::char_lift(marker.size, slot)
                        } else {
                            0.0
                        };
                        let font = geometry::char_font_size(marker.size, slot);
                        draw_char(painter, glyph, font, Pos2::new(x, y - lift), color);
                    }
                    // Drawn, not typeset: "▲" and "▼" are in no font bundled with egui, so
                    // anywhere without the macOS symbol fonts they came out as tofu squares.
                    None => draw_marker_shape(
                        painter,
                        marker.style,
                        Pos2::new(
                            x,
                            y + geometry::apex_offset(marker.style, marker.size, slot),
                        ),
                        geometry::marker_size(marker.size, slot),
                        color,
                    ),
                }
                if let Some(text) = text {
                    let text_color = rgba(
                        self.visible_opt(&marker.text_colors, i)
                            .unwrap_or(marker.color),
                    );
                    // The first line stands where a single line would, and the rest run on away
                    // from the shape.
                    let (at, anchor) = if below {
                        (Pos2::new(x, y + past - line / 2.0), Align2::CENTER_TOP)
                    } else {
                        (Pos2::new(x, y - past + line / 2.0), Align2::CENTER_BOTTOM)
                    };
                    aligned_text_at(painter, text, font, text_color, at, anchor, Align::Center);
                }
            }
        }
    }

    /// A `shape.labelup` / `shape.labeldown` marker: a bubble around its `text`, its pointer's tip
    /// where `location` puts it (the price for `location.absolute`, else a size's gap from the bar).
    fn draw_label_shape_marker(&self, painter: &Painter, marker: &MarkerOutput, i: usize, x: f32) {
        let metrics = geometry::shape_label(marker.size, self.slot_width);
        let ahead = &marker.ahead;
        let text = self
            .slot(&marker.texts, &ahead.texts, i)
            .and_then(|text| text.as_deref())
            .unwrap_or("");
        let font = FontId::proportional(label_font_size(Size::Normal));
        // An empty string still measures a line high, so the bubble without text has its own size.
        let body = if text.is_empty() {
            metrics.empty
        } else {
            measure(painter, text, font.clone()) + metrics.padding
        };
        let tip = Pos2::new(
            x,
            self.marker_y(
                marker.location,
                self.slot_opt(&marker.prices, &ahead.prices, i),
                i,
                metrics.gap,
            ),
        );
        let style = if marker.style.points_down() {
            LabelStyle::LabelDown
        } else {
            LabelStyle::LabelUp
        };
        let layout = label_layout(style, tip, body, metrics.pointer);
        let fill = rgba(
            self.slot_opt(&marker.colors, &ahead.colors, i)
                .unwrap_or(marker.color),
        );
        draw_label_shape(painter, &layout, fill, geometry::SHAPE_LABEL_RADIUS);
        if !text.is_empty() {
            let text_color = rgba(
                self.slot_opt(&marker.text_colors, &ahead.text_colors, i)
                    .unwrap_or(marker.color),
            );
            aligned_text_at(
                painter,
                text,
                font,
                text_color,
                layout.body.center(),
                Align2::CENTER_CENTER,
                Align::Center,
            );
        }
    }

    /// Where a marker (or a label shape's tip, or an arrow's) stands vertically: `distance` off
    /// its bar's high or low for `location.abovebar` / `belowbar` (in a script pane too, on the
    /// pane's scale), off the margin line for `location.top` / `bottom`, and at its
    /// price for `location.absolute`.
    fn marker_y(
        &self,
        location: MarkerLocation,
        price: Option<f64>,
        i: usize,
        distance: f32,
    ) -> f32 {
        if location == MarkerLocation::Absolute
            && let Some(price) = price
        {
            return self.y(price);
        }
        let below = location.is_below();
        if !location.hangs_off_bar() {
            return if below {
                self.margins.max - distance
            } else {
                self.margins.min + distance
            };
        }
        // Past the last bar there is no candle: TradingView hangs the marker off the last one.
        let candle = &self.candles[i.min(self.count() - 1)];
        self.off_candle(candle, below, distance)
    }

    // MARK: Strategy trades

    /// Strategy round trips: an arrow at each entry, a dot at each exit, and a dashed connector
    /// coloured by the trade's result. Prices are absolute, so this is chart-only.
    pub fn draw_strategy_trades(&self, painter: &Painter) {
        let Some(report) = self.pine.strategy.as_ref().filter(|_| !self.in_pane) else {
            return;
        };
        self.draw_trades(painter, report);
    }

    fn draw_trades(&self, painter: &Painter, report: &StrategyReport) {
        let end = self.pine.bar_count.saturating_sub(self.tail);
        let first = end.saturating_sub(self.count());
        let visible = |bar: usize| bar >= first && bar < end;
        let point =
            |bar: usize, price: f64| Pos2::new(self.x_bar(bar as i64), self.y_of_price(price));
        let (win, loss) = (rgba(WIN_COLOR), rgba(LOSS_COLOR));
        for trade in report
            .trades
            .iter()
            .filter(|t| visible(t.entry_bar) || visible(t.exit_bar))
        {
            let entry = point(trade.entry_bar, trade.entry_price);
            let exit = point(trade.exit_bar, trade.exit_price);
            let tint = if trade.profit >= 0.0 { win } else { loss };
            stroke_path(
                painter,
                &[entry, exit],
                Stroke::new(1.0, tint.gamma_multiply(0.7)),
                &[3.0, 3.0],
            );
            entry_arrow(
                painter,
                trade.is_long,
                entry,
                if trade.is_long { win } else { loss },
            );
            painter.circle_filled(exit, 3.0, tint);
        }
        for trade in report.open_trades.iter().filter(|t| visible(t.entry_bar)) {
            let entry = point(trade.entry_bar, trade.entry_price);
            entry_arrow(
                painter,
                trade.is_long,
                entry,
                if trade.is_long { win } else { loss },
            );
        }
    }

    // MARK: Tables

    /// `table.new` grids, sized to their cell text and pinned to a plot corner or edge. Tables are
    /// never value-anchored, so callers draw them outside the series clip. Returns the rect each
    /// table took, for the chart's own controls to keep clear of.
    pub fn draw_tables(&self, painter: &Painter) -> Vec<Rect> {
        self.table_placements(painter)
            .into_iter()
            .map(|(table, layout, origin)| {
                draw_table(painter, table, &layout, origin);
                Rect::from_min_size(origin, layout.size())
            })
            .collect()
    }

    /// Each table that has cells, with its measured layout and the corner it is pinned at.
    fn table_placements(
        &self,
        painter: &Painter,
    ) -> Vec<(&TableOutput, geometry::TableLayout, Pos2)> {
        let area = self.plot.shrink(geometry::TABLE_MARGIN);
        self.pine
            .tables
            .iter()
            .filter(|t| t.columns > 0 && t.rows > 0 && !t.cells.is_empty())
            .map(|table| {
                let layout = geometry::measure_table(table, area.size(), &|text, size, family| {
                    measure(painter, text, font_id(size, family))
                });
                let origin = geometry::table_origin(layout.size(), table.position, area);
                (table, layout, origin)
            })
            .collect()
    }

    // MARK: Tooltips

    /// Whether the script gave anything a tooltip, so a caller can skip measuring when not.
    pub fn has_tooltips(&self) -> bool {
        self.pine
            .labels
            .iter()
            .any(|l| l.tooltip.as_deref().is_some_and(|t| !t.is_empty()))
            || self
                .pine
                .screen_labels
                .iter()
                .any(|l| l.tooltip.as_deref().is_some_and(|t| !t.is_empty()))
            || self
                .pine
                .tables
                .iter()
                .any(|t| t.cells.iter().any(|c| c.tooltip.is_some()))
    }

    /// The tooltips of labels and table cells with the rectangle each was drawn in, in drawing
    /// order (labels, then tables, which are painted over them). A part outside the plot is cut
    /// off, as it is not visible there. For several scripts use [`hover_targets_in_order`].
    pub fn hover_targets(&self, painter: &Painter) -> Vec<HoverTarget> {
        let mut targets = self.label_targets(painter);
        targets.extend(self.table_targets(painter));
        targets
    }

    /// The labels' tooltips. A label is hovered over what it is drawn as: its bubble, its pointer
    /// when the bubble is filled (the pointer is only painted then) and a marker's glyph.
    pub fn label_targets(&self, painter: &Painter) -> Vec<HoverTarget> {
        let mut targets = Vec::new();
        for label in self.pine.labels.iter().filter(|l| l.is_complete()) {
            let Some(text) = label.tooltip.as_deref().filter(|t| !t.is_empty()) else {
                continue;
            };
            let Some(layout) = self.label_geometry(painter, label) else {
                continue;
            };
            let mut shown = layout
                .glyph
                .map_or(layout.body, |glyph| layout.body.union(glyph));
            if label.color.is_some_and(is_visible)
                && let LabelShape::Bubble { pointer } = &layout.shape
            {
                // The triangle's bounding box: a little more than the stem, never less.
                for point in pointer {
                    shown.extend_with(*point);
                }
            }
            let rect = shown.intersect(self.plot);
            if rect.is_positive() {
                targets.push(HoverTarget {
                    rect,
                    text: text.to_owned(),
                });
            }
        }
        for label in &self.pine.screen_labels {
            let Some(text) = label.tooltip.as_deref().filter(|t| !t.is_empty()) else {
                continue;
            };
            let rect = self.screen_label_rect(painter, label).intersect(self.plot);
            if rect.is_positive() {
                targets.push(HoverTarget {
                    rect,
                    text: text.to_owned(),
                });
            }
        }
        targets
    }

    /// The table cells' tooltips.
    pub fn table_targets(&self, painter: &Painter) -> Vec<HoverTarget> {
        let mut targets = Vec::new();
        for (table, layout, origin) in self.table_placements(painter) {
            for cell in &table.cells {
                let Some(text) = cell.tooltip.as_deref() else {
                    continue;
                };
                if cell.column >= table.columns || cell.row >= table.rows {
                    continue;
                }
                let rect = layout.rect_of(cell, origin).intersect(self.plot);
                if rect.is_positive() {
                    targets.push(HoverTarget {
                        rect,
                        text: text.to_owned(),
                    });
                }
            }
        }
        targets
    }
}

fn entry_arrow(painter: &Painter, long: bool, tip: Pos2, color: Color32) {
    let half = 5.0;
    let depth = half * 1.6 * if long { 1.0 } else { -1.0 };
    painter.add(Shape::convex_polygon(
        vec![
            tip,
            Pos2::new(tip.x - half, tip.y + depth),
            Pos2::new(tip.x + half, tip.y + depth),
        ],
        color,
        Stroke::NONE,
    ));
}

/// Half the width of the diamonds a `plot.style_stepline_diamond` plot marks its changes with, at
/// least.
const DIAMOND_RADIUS: f32 = 3.5;

fn draw_diamond(painter: &Painter, centre: Pos2, radius: f32, color: Color32) {
    painter.add(Shape::convex_polygon(
        geometry::diamond_points(centre, radius).to_vec(),
        color,
        Stroke::NONE,
    ));
}

/// An arrow of length `height` whose tip is at `tip`, pointing up (its tail below) or down.
fn draw_arrow(painter: &Painter, tip: Pos2, up: bool, height: f32, color: Color32) {
    let arrow = geometry::arrow_shape(tip, up, height);
    painter.add(Shape::convex_polygon(
        arrow.head.to_vec(),
        color,
        Stroke::NONE,
    ));
    if let Some(shaft) = arrow.shaft {
        painter.add(Shape::rect_filled(shaft, 0.0, color));
    }
}

/// A `plotchar` glyph at `font` points, its capitals centred on `centre`. It is placed by its
/// baseline, so a glyph that hangs under it or stands small over it does as in any line of text.
fn draw_char(painter: &Painter, glyph: &str, font: f32, centre: Pos2, color: Color32) {
    let galley = painter.layout_no_wrap(glyph.to_owned(), FontId::proportional(font), color);
    let Some((row, first)) = galley
        .rows
        .first()
        .and_then(|row| Some((row, row.glyphs.first()?)))
    else {
        return;
    };
    let baseline = row.pos.y + first.pos.y;
    let at = Pos2::new(
        centre.x - galley.size().x / 2.0,
        centre.y + geometry::CHAR_CAP_EM * font / 2.0 - baseline,
    );
    painter.galley(at, galley, color);
}

/// A `plotshape` marker (`shape.*`) centred on `centre` in a box `size` points a side. The
/// proportions are TradingView's (2x screen). Label shapes are not among them.
fn draw_marker_shape(
    painter: &Painter,
    style: MarkerShape,
    centre: Pos2,
    size: f32,
    color: Color32,
) {
    let half = size / 2.0;
    match style {
        MarkerShape::Circle => {
            painter.circle_filled(centre, half, color);
        }
        MarkerShape::TriangleUp | MarkerShape::TriangleDown => {
            painter.add(Shape::convex_polygon(
                geometry::triangle_points(centre, half, style.points_down()).to_vec(),
                color,
                Stroke::NONE,
            ));
        }
        MarkerShape::Square => {
            painter.rect_filled(
                Rect::from_center_size(centre, Vec2::splat(size)),
                0.0,
                color,
            );
        }
        MarkerShape::Diamond => draw_diamond(painter, centre, half, color),
        MarkerShape::ArrowUp | MarkerShape::ArrowDown => {
            draw_arrow_marker(painter, style == MarkerShape::ArrowUp, centre, size, color);
        }
        MarkerShape::Cross => {
            // A shade smaller than the other shapes' box, in whole points.
            let reach = (size - 0.5).floor() / 2.0;
            let stroke = Stroke::new(CROSS_WIDTH, color);
            let (x, y) = (Vec2::new(reach, 0.0), Vec2::new(0.0, reach));
            painter.line_segment([centre - x, centre + x], stroke);
            painter.line_segment([centre - y, centre + y], stroke);
        }
        MarkerShape::Xcross => {
            // The arms end square, so their corners reach the box.
            let reach = half - CROSS_WIDTH * std::f32::consts::FRAC_1_SQRT_2 / 2.0;
            let stroke = Stroke::new(CROSS_WIDTH, color);
            let (fall, rise) = (Vec2::new(reach, reach), Vec2::new(reach, -reach));
            painter.line_segment([centre - fall, centre + fall], stroke);
            painter.line_segment([centre - rise, centre + rise], stroke);
        }
        MarkerShape::Flag => draw_flag(painter, centre, size, color),
        // `draw_label_shape_marker` draws these round their text.
        MarkerShape::LabelUp | MarkerShape::LabelDown => {}
    }
}

/// `shape.arrowup` / `arrowdown`: a hairline shaft one screen pixel wide, a small head at its tip
/// and a short foot at its tail.
fn draw_arrow_marker(painter: &Painter, up: bool, centre: Pos2, size: f32, color: Color32) {
    const HALF_WIDTH: f32 = 1.25;
    const HEAD: f32 = 1.5;
    const FOOT: f32 = 0.5;
    let height = size - 0.5;
    // From the tip towards the tail, down the screen for an up arrow.
    let towards_tail = if up { 1.0 } else { -1.0 };
    let tip = Pos2::new(centre.x, centre.y - towards_tail * height / 2.0);
    let tail = Pos2::new(centre.x, centre.y + towards_tail * height / 2.0);
    let base = tip.y + towards_tail * HEAD;
    painter.line_segment(
        [tip, tail],
        Stroke::new(1.0 / painter.pixels_per_point(), color),
    );
    painter.add(Shape::convex_polygon(
        vec![
            tip,
            Pos2::new(tip.x + HALF_WIDTH, base),
            Pos2::new(tip.x - HALF_WIDTH, base),
        ],
        color,
        Stroke::NONE,
    ));
    painter.rect_filled(
        Rect::from_two_pos(
            Pos2::new(tail.x - HALF_WIDTH, tail.y),
            Pos2::new(tail.x + HALF_WIDTH, tail.y - towards_tail * FOOT),
        ),
        0.0,
        color,
    );
}

/// `shape.flag`: a waving cloth on a pole at its left. The pole is as wide at every size and ends
/// on the bottom of the marker's box; the cloth starts a little over the top.
fn draw_flag(painter: &Painter, centre: Pos2, size: f32, color: Color32) {
    const POLE: f32 = 4.0;
    // The cloth's upper edge, in box widths from the flag's top left corner; the lower edge runs
    // the same wave a fixed drop under it.
    const WAVE: [(f32, f32); 12] = [
        (0.0, 0.095),
        (0.08, 0.07),
        (0.12, 0.029),
        (0.18, 0.0),
        (0.27, 0.0),
        (0.36, 0.02),
        (0.47, 0.078),
        (0.59, 0.127),
        (0.71, 0.167),
        (0.82, 0.167),
        (0.93, 0.12),
        (1.0, 0.078),
    ];
    const DROP: f32 = 0.505;
    let left = centre.x - size / 2.0;
    let bottom = centre.y + size / 2.0;
    let top = bottom - 1.075 * size;
    let upper = WAVE.map(|(u, v)| Pos2::new(left + u * size, top + v * size));
    let lower = upper.map(|point| Pos2::new(point.x, point.y + DROP * size));
    let mut cloth = Mesh::default();
    for i in 1..WAVE.len() {
        let corners = [upper[i - 1], upper[i], lower[i], lower[i - 1]];
        quad(&mut cloth, corners, [color; 4]);
    }
    paint_mesh(painter, cloth);
    // A mesh has hard edges: a hairline round it softens them.
    let outline = upper.into_iter().chain(lower.into_iter().rev()).collect();
    painter.add(Shape::closed_line(
        outline,
        Stroke::new(1.0 / painter.pixels_per_point(), color),
    ));
    painter.rect_filled(
        Rect::from_min_max(
            Pos2::new(left, top + WAVE[0].1 * size),
            Pos2::new(left + POLE, bottom),
        ),
        0.0,
        color,
    );
}

fn draw_label_shape(painter: &Painter, layout: &geometry::LabelLayout, fill: Color32, radius: f32) {
    match &layout.shape {
        LabelShape::Bubble { pointer } => {
            painter.rect_filled(layout.body, radius, fill);
            if let [from, tip, to] = pointer[..] {
                // Run an opaque pointer on into the bubble: two edges that only meet show a
                // seam between them, and a pointer as wide as the bubble would leave its rounded
                // corners as notches. A see-through one would show the overlap instead.
                let outline = if fill.is_opaque() {
                    let inwards = (from + (to - from) / 2.0 - tip).normalized() * radius;
                    vec![from + inwards, from, tip, to, to + inwards]
                } else {
                    vec![from, tip, to]
                };
                painter.add(Shape::convex_polygon(outline, fill, Stroke::NONE));
            }
        }
        LabelShape::Ellipse => {
            painter.circle_filled(layout.body.center(), layout.body.width() / 2.0, fill);
        }
        LabelShape::Rectangle => {
            painter.rect_filled(layout.body, 2.0, fill);
        }
        LabelShape::Diamond => {
            let b = layout.body;
            painter.add(Shape::convex_polygon(
                vec![
                    Pos2::new(b.center().x, b.min.y),
                    Pos2::new(b.max.x, b.center().y),
                    Pos2::new(b.center().x, b.max.y),
                    Pos2::new(b.min.x, b.center().y),
                ],
                fill,
                Stroke::NONE,
            ));
        }
        LabelShape::Marker(glyph) => {
            if let Some(rect) = layout.glyph {
                draw_glyph(painter, *glyph, rect, fill);
            }
        }
        LabelShape::TextOnly => {}
    }
}

/// Simplified glyphs for the marker label styles.
fn draw_glyph(painter: &Painter, glyph: LabelGlyph, b: Rect, fill: Color32) {
    let stroke = Stroke::new(2.0, fill);
    match glyph {
        LabelGlyph::TriangleUp | LabelGlyph::ArrowUp => {
            painter.add(Shape::convex_polygon(
                vec![
                    Pos2::new(b.center().x, b.min.y),
                    Pos2::new(b.max.x, b.max.y),
                    Pos2::new(b.min.x, b.max.y),
                ],
                fill,
                Stroke::NONE,
            ));
        }
        LabelGlyph::TriangleDown | LabelGlyph::ArrowDown => {
            painter.add(Shape::convex_polygon(
                vec![
                    Pos2::new(b.center().x, b.max.y),
                    Pos2::new(b.max.x, b.min.y),
                    Pos2::new(b.min.x, b.min.y),
                ],
                fill,
                Stroke::NONE,
            ));
        }
        LabelGlyph::Flag => {
            painter.add(Shape::line(
                vec![
                    Pos2::new(b.min.x, b.max.y),
                    Pos2::new(b.min.x, b.min.y),
                    Pos2::new(b.max.x, b.min.y + b.height() / 3.0),
                    Pos2::new(b.min.x, b.center().y),
                ],
                stroke,
            ));
        }
        LabelGlyph::Cross => {
            painter.line_segment(
                [
                    Pos2::new(b.center().x, b.min.y),
                    Pos2::new(b.center().x, b.max.y),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(b.min.x, b.center().y),
                    Pos2::new(b.max.x, b.center().y),
                ],
                stroke,
            );
        }
        LabelGlyph::Xcross => {
            painter.line_segment([b.left_top(), b.right_bottom()], stroke);
            painter.line_segment([b.right_top(), b.left_bottom()], stroke);
        }
    }
}

fn draw_table(
    painter: &Painter,
    table: &TableOutput,
    layout: &geometry::TableLayout,
    origin: Pos2,
) {
    let frame = Rect::from_min_size(origin, layout.size());
    if let Some(background) = table.background_color {
        painter.rect_filled(frame, 0.0, rgba(background));
    }
    for cell in &table.cells {
        if cell.column >= table.columns || cell.row >= table.rows {
            continue;
        }
        let rect = layout.rect_of(cell, origin);
        if let Some(background) = cell.background_color {
            painter.rect_filled(rect, 0.0, rgba(background));
        }
        let (point, anchor) = box_text_placement(
            rect,
            cell.text_horizontal_align,
            cell.text_vertical_align,
            geometry::cell_padding(block_font_size(cell.text_size)).x / 2.0,
        );
        text_at(
            painter,
            &cell.text,
            font_id(block_font_size(cell.text_size), cell.text_font_family),
            rgba(cell.text_color),
            point,
            anchor,
        );
    }
    if let Some(border) = table.border_color
        && table.border_width > 0
    {
        for segment in geometry::grid_lines(table, layout, frame) {
            painter.line_segment(
                segment,
                Stroke::new(table.border_width as f32, rgba(border)),
            );
        }
    }
    if let Some(frame_color) = table.frame_color
        && table.frame_width > 0
    {
        painter.rect_stroke(
            frame,
            0.0,
            Stroke::new(table.frame_width as f32, rgba(frame_color)),
            egui::StrokeKind::Middle,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_pine::outputs::{
        BoxOutput, ColorOutput, FillOutput, HorizontalLine, LabelOutput, LabelStyle, LineExtend,
        LineOutput, LineStyle, LinefillOutput, MarkerKind, MarkerOutput, PlotLineStyle, Size,
        TableCell, TablePosition, TextAlign, YLocation,
    };

    fn candles(count: usize) -> Vec<Kline> {
        (0..count)
            .map(|i| Kline {
                open_time: i as i64 * 60_000,
                close_time: i as i64 * 60_000 + 59_999,
                open: 100.0 + i as f64,
                high: 105.0 + i as f64,
                low: 95.0 + i as f64,
                close: 102.0 + i as f64,
                volume: 1.0,
            })
            .collect()
    }

    fn plot_output(values: Vec<Option<f64>>, style: PlotStyle) -> PlotOutput {
        PlotOutput {
            ahead: Default::default(),
            id: 0,
            title: None,
            values,
            color: 0xFF00_00FF,
            line_width: 2,
            style,
            line_style: PlotLineStyle::default(),
            colors: Vec::new(),
            display: DISPLAY_PANE,
            hist_base: 100.0,
            offset: 0,
            show_last: None,
            force_overlay: false,
            editable: true,
            drawn_from: 0,
        }
    }

    /// Runs `paint` on a headless egui frame and returns what it drew.
    fn shapes_of(paint: impl FnOnce(&Painter)) -> Vec<Shape> {
        let ctx = egui::Context::default();
        let mut paint = Some(paint);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            if let Some(paint) = paint.take() {
                paint(ui.painter());
            }
        });
        // The frame's texture uploads go unused here; egui insists they are dropped on purpose.
        output.textures_delta.clear();
        output
            .shapes
            .into_iter()
            .map(|clipped| clipped.shape)
            .collect()
    }

    fn shapes_drawn(paint: impl FnOnce(&Painter)) -> usize {
        shapes_of(paint).len()
    }

    fn layer<'a>(
        pine: &'a VisualOutput,
        candles: &'a [Kline],
        x: &'a dyn Fn(i64) -> f32,
        y: &'a dyn Fn(f64) -> f32,
    ) -> PineLayer<'a> {
        PineLayer {
            pine,
            candles,
            tail: 0,
            in_pane: false,
            plot: Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(200.0, 100.0)),
            margins: egui::Rangef::new(0.0, 100.0),
            slot_width: 20.0,
            x_for_index: x,
            width_for: &|_| 20.0,
            y_for: y,
            price_y: y,
            inverted: false,
        }
    }

    fn x_of(index: i64) -> f32 {
        index as f32 * 20.0 + 10.0
    }

    fn y_of(price: f64) -> f32 {
        (200.0 - price) as f32
    }

    fn empty() -> VisualOutput {
        VisualOutput {
            overlay: true,
            bar_count: 5,
            ..VisualOutput::default()
        }
    }

    #[test]
    fn what_hangs_off_a_bar_keeps_its_side_of_the_price_when_the_scale_is_inverted() {
        let output = empty();
        let candles = candles(1);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let mut layer = layer(&output, &candles, &x, &y);
        let (high, low) = (y(candles[0].high), y(candles[0].low));
        // Upright, `belowbar` is under the low on the screen and `abovebar` over the high.
        assert_eq!(
            layer.off_candle(&candles[0], true, 6.0),
            y(candles[0].low) + 6.0
        );
        assert_eq!(layer.off_candle(&candles[0], false, 6.0), high - 6.0);
        assert!(layer.text_under(MarkerLocation::BelowBar));
        assert!(!layer.text_under(MarkerLocation::AboveBar));
        // The scale growing downward moves each to the other side of the screen, still past the
        // same price; the edges of the pane stay where they are.
        layer.inverted = true;
        assert_eq!(layer.off_candle(&candles[0], true, 6.0), low - 6.0);
        assert_eq!(layer.off_candle(&candles[0], false, 6.0), high + 6.0);
        assert!(!layer.text_under(MarkerLocation::BelowBar));
        assert!(layer.text_under(MarkerLocation::AboveBar));
        assert!(layer.text_under(MarkerLocation::Top));
        assert!(!layer.text_under(MarkerLocation::Bottom));
    }

    #[test]
    fn nothing_to_draw_draws_nothing() {
        let output = empty();
        let candles = candles(5);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let layer = layer(&output, &candles, &x, &y);
        assert_eq!(shapes_drawn(|painter| layer.draw_foreground(painter)), 0);
        assert_eq!(shapes_drawn(|painter| layer.draw_background(painter)), 0);
        assert_eq!(
            shapes_drawn(|painter| assert!(layer.draw_tables(painter).is_empty())),
            0
        );
        assert!(layer.bar_color(0).is_none());
    }

    #[test]
    fn a_gap_splits_a_line_plot_into_two_segments() {
        let mut output = empty();
        output.plots.push(plot_output(
            vec![Some(100.0), Some(101.0), None, Some(103.0), Some(104.0)],
            PlotStyle::Line,
        ));
        let candles = candles(5);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let layer = layer(&output, &candles, &x, &y);
        assert_eq!(
            shapes_drawn(|painter| layer.draw_plots(painter)),
            2,
            "one stroke per run"
        );
        let mut single = output.clone();
        single.plots[0].values = vec![Some(1.0); 5];
        let layer = self::layer(&single, &candles, &x, &y);
        assert_eq!(shapes_drawn(|painter| layer.draw_plots(painter)), 1);
        let mut hidden = single.clone();
        hidden.plots[0].display = 0;
        let layer = self::layer(&hidden, &candles, &x, &y);
        assert_eq!(
            shapes_drawn(|painter| layer.draw_plots(painter)),
            0,
            "display.none is not drawn"
        );
    }

    #[test]
    fn dashes_run_on_over_a_change_of_colour() {
        let candles = candles(40);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let dashes = |colors: Vec<Option<u32>>| {
            let mut output = empty();
            let mut plot = plot_output(vec![Some(110.0); 40], PlotStyle::Line);
            plot.line_style = PlotLineStyle::Dashed;
            plot.colors = colors;
            output.plots.push(plot);
            let layer = layer(&output, &candles, &x, &y);
            // What is inked, as distances along the level line, with touching pieces joined: a
            // dash that changes colour is two shapes.
            let mut spans: Vec<(f32, f32)> = Vec::new();
            for shape in shapes_of(|painter| layer.draw_plots(painter)) {
                let Shape::Path(path) = shape else { continue };
                let (from, to) = (path.points[0].x, path.points[path.points.len() - 1].x);
                match spans.last_mut() {
                    Some(last) if from <= last.1 + 0.01 => last.1 = last.1.max(to),
                    _ => spans.push((from, to)),
                }
            }
            spans
                .iter()
                .map(|(from, to)| (from.round(), to.round()))
                .collect::<Vec<_>>()
        };
        let one = dashes(vec![Some(0xFF00_00FF); 40]);
        let alternating = (0..40)
            .map(|bar| {
                Some(if bar % 2 == 0 {
                    0xFF00_00FF
                } else {
                    0x00FF_00FF
                })
            })
            .collect();
        assert!(one.len() > 5, "{one:?}");
        assert_eq!(dashes(alternating), one);
    }

    #[test]
    fn dashes_end_whole_at_the_newest_bar() {
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        for (bars, style) in [
            (37, PlotStyle::Line),
            (40, PlotStyle::Line),
            (41, PlotStyle::Stepline),
        ] {
            let candles = candles(bars);
            let mut output = empty();
            let mut plot = plot_output(vec![Some(110.0); bars], style);
            plot.line_style = PlotLineStyle::Dashed;
            plot.line_width = 2;
            output.plots.push(plot);
            let layer = layer(&output, &candles, &x, &y);
            let last = shapes_of(|painter| layer.draw_plots(painter))
                .into_iter()
                .filter_map(|shape| match shape {
                    Shape::Path(path) => Some(path.points),
                    _ => None,
                })
                .next_back()
                .expect("a dash");
            let (from, to) = (last[0].x, last[last.len() - 1].x);
            assert!((to - x_of(bars as i64 - 1)).abs() < 0.01, "{bars}: {to}");
            assert!((to - from - 10.0).abs() < 0.01, "{bars}: {from}..{to}");
        }
    }

    #[test]
    fn every_plot_style_paints_something() {
        let candles = candles(5);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        for style in [
            PlotStyle::Line,
            PlotStyle::Stepline,
            PlotStyle::Histogram,
            PlotStyle::Columns,
            PlotStyle::Area,
            PlotStyle::Circles,
            PlotStyle::Cross,
        ] {
            let mut output = empty();
            output.plots.push(plot_output(vec![Some(110.0); 5], style));
            let layer = layer(&output, &candles, &x, &y);
            assert!(
                shapes_drawn(|painter| layer.draw_plots(painter)) > 0,
                "{style:?}"
            );
        }
    }

    #[test]
    fn a_colour_change_ends_a_line_run_and_a_clear_colour_hides_it() {
        let candles = candles(4);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let mut output = VisualOutput {
            bar_count: 4,
            ..empty()
        };
        let mut plot = plot_output(vec![Some(100.0); 4], PlotStyle::Line);
        plot.colors = vec![
            Some(0xFF00_00FF),
            Some(0xFF00_00FF),
            Some(0x00FF_00FF),
            Some(0x00FF_00FF),
        ];
        output.plots.push(plot);
        let layer = layer(&output, &candles, &x, &y);
        assert_eq!(shapes_drawn(|painter| layer.draw_plots(painter)), 2);
        output.plots[0].colors = vec![Some(0); 4];
        let layer = self::layer(&output, &candles, &x, &y);
        assert_eq!(
            shapes_drawn(|painter| layer.draw_plots(painter)),
            0,
            "alpha 0 is invisible"
        );
    }

    #[test]
    fn drawings_paint_and_incomplete_ones_are_skipped() {
        let candles = candles(5);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let mut output = empty();
        output.lines.push(LineOutput {
            id: 1,
            x1: 0,
            y1: 100.0,
            x2: 4,
            y2: 110.0,
            color: 0x00FF_00FF,
            width: 2,
            style: LineStyle::ArrowBoth,
            extend: LineExtend::Right,
            time_anchored: false,
            force_overlay: false,
        });
        output.lines.push(LineOutput {
            id: 2,
            x1: degenview_pine::outputs::MISSING_INDEX,
            y1: 100.0,
            x2: 4,
            y2: 110.0,
            color: 0x00FF_00FF,
            width: 1,
            style: LineStyle::Solid,
            extend: LineExtend::None,
            time_anchored: false,
            force_overlay: false,
        });
        output.boxes.push(BoxOutput {
            id: 1,
            left: 1,
            top: 120.0,
            right: 3,
            bottom: 105.0,
            border_color: Some(0xFFFF_00FF),
            border_width: 1,
            background_color: Some(0x0000_FF40),
            border_style: LineStyle::Dashed,
            extend: LineExtend::None,
            text: "zone".into(),
            text_color: 0xFFFF_FFFF,
            text_size: Size::Small,
            text_font_family: FontFamily::Default,
            text_horizontal_align: TextAlign::Left,
            text_vertical_align: TextAlign::Top,
            time_anchored: false,
            force_overlay: false,
        });
        output.labels.push(LabelOutput {
            id: 1,
            x: 2,
            y: 108.0,
            text: "hi".into(),
            color: Some(0xFF00_00FF),
            text_color: 0xFFFF_FFFF,
            style: LabelStyle::LabelDown,
            size: Size::Normal,
            font_family: FontFamily::Default,
            tooltip: None,
            text_align: TextAlign::Center,
            yloc: YLocation::Price,
            time_anchored: false,
            force_overlay: false,
        });
        let layer = layer(&output, &candles, &x, &y);
        assert!(
            shapes_drawn(|painter| layer.draw_lines(painter)) >= 2,
            "the line and its heads"
        );
        assert!(
            shapes_drawn(|painter| layer.draw_boxes(painter, true)) >= 3,
            "fill, dashed border, text"
        );
        assert!(
            shapes_drawn(|painter| layer.draw_labels(painter)) >= 2,
            "bubble, pointer, text"
        );
        let mut incomplete = empty();
        incomplete.lines.push(output.lines[1].clone());
        let layer = self::layer(&incomplete, &candles, &x, &y);
        assert_eq!(shapes_drawn(|painter| layer.draw_lines(painter)), 0);
    }

    #[test]
    fn a_linefill_runs_on_only_where_both_its_lines_do() {
        let candles = candles(5);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        // Both lines run from x 50 to 90 on a plot spanning 0..200, so an extended end of the fill
        // lies at -200 or 400.
        let line = |id, price, extend| LineOutput {
            id,
            x1: 2,
            y1: price,
            x2: 4,
            y2: price,
            color: 0,
            width: 1,
            style: LineStyle::Solid,
            extend,
            time_anchored: false,
            force_overlay: false,
        };
        for (first, second, reach) in [
            (LineExtend::None, LineExtend::None, (50.0, 90.0)),
            (LineExtend::Right, LineExtend::None, (50.0, 90.0)),
            (LineExtend::Left, LineExtend::Right, (50.0, 90.0)),
            (LineExtend::Right, LineExtend::Right, (50.0, 400.0)),
            (LineExtend::Left, LineExtend::Both, (-200.0, 90.0)),
            (LineExtend::Both, LineExtend::Both, (-200.0, 400.0)),
        ] {
            let mut output = empty();
            output.lines = vec![line(1, 150.0, first), line(2, 130.0, second)];
            output.linefills.push(LinefillOutput {
                id: 3,
                line1: 1,
                line2: 2,
                color: 0x0000_FFFF,
            });
            let layer = layer(&output, &candles, &x, &y);
            let shapes = shapes_of(|painter| layer.draw_linefills(painter));
            let [Shape::Mesh(mesh)] = shapes.as_slice() else {
                panic!("one mesh, not {shapes:?}");
            };
            let bounds = mesh.calc_bounds();
            assert_eq!(
                (bounds.left(), bounds.right()),
                reach,
                "{first:?} with {second:?}"
            );
        }
    }

    #[test]
    fn a_linefill_between_lines_running_opposite_ways_matches_tradingview() {
        let candles = candles(5);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        // Two level lines 20 apart on screen (y 50 and 70), both `extend.right`: one written left
        // to right runs right, the other, written right to left, runs left.
        let line = |id, x1, x2, price| LineOutput {
            id,
            x1,
            y1: price,
            x2,
            y2: price,
            color: 0,
            width: 1,
            style: LineStyle::Solid,
            extend: LineExtend::Right,
            time_anchored: false,
            force_overlay: false,
        };
        let mut output = empty();
        output.lines = vec![line(1, 2, 4, 150.0), line(2, 4, 2, 130.0)];
        output.linefills.push(LinefillOutput {
            id: 3,
            line1: 1,
            line2: 2,
            color: 0x0000_FFFF,
        });
        let layer = layer(&output, &candles, &x, &y);
        let shapes = shapes_of(|painter| layer.draw_linefills(painter));
        let [Shape::Mesh(mesh)] = shapes.as_slice() else {
            panic!("one mesh, not {shapes:?}");
        };
        // The painted span of the column of pixels at `at`.
        let span = |at: f32| {
            let heights = mesh.indices.chunks(3).flat_map(|triangle| {
                (0..3).filter_map(move |side| {
                    let a = mesh.vertices[triangle[side] as usize].pos;
                    let b = mesh.vertices[triangle[(side + 1) % 3] as usize].pos;
                    ((a.x - at) * (b.x - at) < 0.0)
                        .then(|| a.y + (b.y - a.y) * (at - a.x) / (b.x - a.x))
                })
            });
            heights.fold((f32::MAX, f32::MIN), |(low, high), y| {
                (low.min(y), high.max(y))
            })
        };
        // As measured: a third of the gap along the upper line at the right edge, and a third
        // along the lower line at the left edge.
        let third = 20.0 / 3.0;
        for (at, expected) in [(199.9, (50.0, 50.0 + third)), (0.1, (70.0 - third, 70.0))] {
            let (low, high) = span(at);
            assert!(
                (low - expected.0).abs() < 0.1 && (high - expected.1).abs() < 0.1,
                "at x {at}: {low}..{high}, not {expected:?}"
            );
        }
    }

    #[test]
    fn an_extended_box_reaches_the_edge_and_keeps_its_text_by_its_coordinates() {
        let candles = candles(5);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        // The plot is x 0..200; each box lies several plot widths to one side of it.
        for (left, right, extend) in [(-60, -50, LineExtend::Right), (60, 70, LineExtend::Left)] {
            let mut output = empty();
            output.boxes.push(BoxOutput {
                id: 1,
                left,
                top: 150.0,
                right,
                bottom: 130.0,
                border_color: None,
                border_width: 0,
                background_color: Some(0x0000_FFFF),
                border_style: LineStyle::Solid,
                extend,
                text: "zone".into(),
                text_color: 0xFFFF_FFFF,
                text_size: Size::Small,
                text_font_family: FontFamily::Default,
                text_horizontal_align: TextAlign::Center,
                text_vertical_align: TextAlign::Center,
                time_anchored: false,
                force_overlay: false,
            });
            let layer = layer(&output, &candles, &x, &y);
            let shapes = shapes_of(|painter| layer.draw_boxes(painter, true));
            let fill = shapes
                .iter()
                .find_map(|shape| match shape {
                    Shape::Rect(rect) => Some(rect.rect),
                    _ => None,
                })
                .expect("the box's fill");
            let (reaches, anchored_side) = match extend {
                LineExtend::Right => (
                    fill.right() >= layer.plot.right(),
                    fill.left() == x_of(left),
                ),
                _ => (
                    fill.left() <= layer.plot.left(),
                    fill.right() == x_of(right),
                ),
            };
            assert!(reaches && anchored_side, "{extend:?}: {fill:?}");
            let text = shapes
                .iter()
                .find_map(|shape| match shape {
                    Shape::Text(text) => Some(text.visual_bounding_rect()),
                    _ => None,
                })
                .expect("the box's text");
            let middle = (x_of(left) + x_of(right)) / 2.0;
            assert!(
                (text.center().x - middle).abs() < 2.0,
                "{extend:?}: text at {text:?}, not around {middle}"
            );
        }
    }

    #[test]
    fn a_boxs_text_runs_past_its_sides_but_not_its_top_or_bottom() {
        let candles = candles(4);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let mut output = empty();
        output.boxes.push(BoxOutput {
            id: 1,
            left: 1,
            top: 120.0,
            right: 2,
            bottom: 100.0,
            border_color: None,
            border_width: 0,
            background_color: Some(0x0000_FFFF),
            border_style: LineStyle::Solid,
            extend: LineExtend::None,
            text: "0123456789".into(),
            text_color: 0xFFFF_FFFF,
            text_size: Size::Huge,
            text_font_family: FontFamily::Default,
            text_horizontal_align: TextAlign::Center,
            text_vertical_align: TextAlign::Center,
            time_anchored: false,
            force_overlay: false,
        });
        let layer = layer(&output, &candles, &x, &y);
        let ctx = egui::Context::default();
        let mut run = ctx.run_ui(egui::RawInput::default(), |ui| {
            layer.draw_boxes(ui.painter(), true)
        });
        run.textures_delta.clear();
        let text = run
            .shapes
            .iter()
            .find(|clipped| matches!(clipped.shape, Shape::Text(_)))
            .expect("the box's text");
        let rect = Rect::from_min_max(
            Pos2::new(x_of(1), y_of(120.0)),
            Pos2::new(x_of(2), y_of(100.0)),
        );
        assert_eq!(
            text.clip_rect.y_range(),
            rect.y_range(),
            "held top and bottom"
        );
        assert!(
            text.clip_rect.left() < rect.left() && text.clip_rect.right() > rect.right(),
            "free at the sides: {:?} against {rect:?}",
            text.clip_rect
        );
    }

    #[test]
    fn arrows_draw_for_non_zero_values_with_a_visible_color() {
        use degenview_pine::outputs::{ArrowOutput, DISPLAY_ALL};
        let candles = candles(4);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let mut output = VisualOutput {
            bar_count: 4,
            ..empty()
        };
        let arrow = |values: Vec<Option<f64>>, up: u32| ArrowOutput {
            ahead: Default::default(),
            id: 0,
            title: None,
            up_colors: vec![Some(up); values.len()],
            down_colors: vec![Some(0xFF00_00FF); values.len()],
            values,
            offset: 0,
            show_last: None,
            min_height: 5.0,
            max_height: 100.0,
            display: DISPLAY_ALL,
            force_overlay: false,
        };
        // A long up arrow (head and shaft), a short down arrow (head only), `na` and zero (nothing).
        output.arrows.push(arrow(
            vec![Some(50.0), Some(-1.0), None, Some(0.0)],
            0x2196_F3FF,
        ));
        let layer = layer(&output, &candles, &x, &y);
        assert_eq!(shapes_drawn(|painter| layer.draw_arrows(painter)), 3);
        // A fully transparent colour draws nothing.
        let mut clear = VisualOutput {
            bar_count: 4,
            ..empty()
        };
        clear
            .arrows
            .push(arrow(vec![Some(50.0), None, None, None], 0x2196_F300));
        let layer = self::layer(&clear, &candles, &x, &y);
        assert_eq!(shapes_drawn(|painter| layer.draw_arrows(painter)), 0);
    }

    #[test]
    fn the_diamond_step_line_marks_each_change_of_value() {
        let candles = candles(4);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let values = vec![Some(100.0), Some(100.0), Some(110.0), Some(110.0)];
        let drawn = |style| {
            let mut output = VisualOutput {
                bar_count: 4,
                ..empty()
            };
            output.plots.push(plot_output(values.clone(), style));
            let layer = layer(&output, &candles, &x, &y);
            shapes_drawn(|painter| layer.draw_plots(painter))
        };
        let plain = drawn(PlotStyle::Stepline);
        // The first bar and the one where the value moves to 110: two diamonds more.
        assert_eq!(drawn(PlotStyle::SteplineDiamond), plain + 2);
    }

    #[test]
    fn a_label_above_or_below_its_bar_sits_at_the_bars_high_or_low() {
        let candles = candles(3);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let mut output = VisualOutput {
            bar_count: 3,
            ..empty()
        };
        let label = |yloc, price| LabelOutput {
            id: 1,
            x: 1,
            y: price,
            text: "go".into(),
            color: Some(0xFF00_00FF),
            text_color: 0xFFFF_FFFF,
            style: LabelStyle::LabelDown,
            size: Size::Normal,
            font_family: FontFamily::Default,
            tooltip: None,
            text_align: TextAlign::Center,
            yloc,
            time_anchored: false,
            force_overlay: false,
        };
        // The price is ignored (here it is `na`) once the label hangs off its bar.
        output.labels.push(label(YLocation::AboveBar, f64::NAN));
        output.labels.push(label(YLocation::BelowBar, f64::NAN));
        output.labels.push(label(YLocation::Price, 120.0));
        let layer = layer(&output, &candles, &x, &y);
        let high = y_of(candles[1].high);
        let low = y_of(candles[1].low);
        // 2.5 times the 12 points of a normal label's text.
        assert_eq!(layer.label_y(&output.labels[0]), Some(high - 30.0));
        assert_eq!(layer.label_y(&output.labels[1]), Some(low + 30.0));
        assert_eq!(layer.label_y(&output.labels[2]), Some(y_of(120.0)));
        assert!(
            shapes_drawn(|painter| layer.draw_labels(painter)) >= 6,
            "all three labels draw: bubble, pointer and text each"
        );
        // A bar that is not on screen has no high to hang from.
        let mut offscreen = output.labels[0].clone();
        offscreen.x = 40;
        assert_eq!(layer.label_y(&offscreen), None);
        // A script pane reads the same high and low on its own scale.
        let mut pane = self::layer(&output, &candles, &x, &y);
        pane.in_pane = true;
        assert_eq!(
            pane.label_y(&output.labels[0]),
            layer.label_y(&output.labels[0])
        );
        assert_eq!(
            pane.label_y(&output.labels[1]),
            layer.label_y(&output.labels[1])
        );
    }

    /// The first thing `draw_markers` paints for one marker on the second bar.
    fn first_painted(
        location: MarkerLocation,
        style: MarkerShape,
        size: Size,
        character: Option<&str>,
        margins: egui::Rangef,
    ) -> Rect {
        let candles = candles(3);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let mut output = VisualOutput {
            bar_count: 3,
            ..empty()
        };
        output.markers.push(MarkerOutput {
            ahead: Default::default(),
            id: 0,
            kind: if character.is_some() {
                MarkerKind::Character
            } else {
                MarkerKind::Shape
            },
            title: None,
            values: vec![false, true, false],
            character: character.map(str::to_owned),
            color: 0xFF00_00FF,
            location,
            style,
            prices: Vec::new(),
            colors: Vec::new(),
            size,
            texts: Vec::new(),
            text_colors: Vec::new(),
            offset: 0,
            offset_px: 0.0,
            show_last: None,
            display: DISPLAY_PANE,
            force_overlay: false,
            editable: true,
        });
        let mut layer = layer(&output, &candles, &x, &y);
        layer.margins = margins;
        let shapes = shapes_of(|painter| layer.draw_markers(painter));
        match &shapes[0] {
            // A glyph's ink, not its line box.
            Shape::Text(text) => text.galley.mesh_bounds.translate(text.pos.to_vec2()),
            shape => shape.visual_bounding_rect(),
        }
    }

    #[test]
    fn marker_shapes_fill_the_box_of_their_size() {
        use MarkerShape::*;
        let margins = egui::Rangef::new(0.0, 100.0);
        let size_of = |style, size| {
            first_painted(MarkerLocation::BelowBar, style, size, None, margins).size()
        };
        for (size, side) in [(Size::Tiny, 8.5), (Size::Huge, 51.0)] {
            for style in [Circle, Square, Diamond, TriangleUp] {
                let drawn = size_of(style, size);
                // A pixel or so of the edge's feathering.
                assert!((drawn.x - side).abs() < 1.6, "{style:?} {size:?} {drawn}");
            }
        }
    }

    #[test]
    fn plotchar_capitals_grow_with_size() {
        let margins = egui::Rangef::new(0.0, 100.0);
        let high = y_of(candles(3)[1].high);
        // Capital heights and how far their centres stand over the bar, as measured.
        for (size, cap, stand) in [
            (Size::Tiny, 10.5, 14.75),
            (Size::Normal, 35.0, 51.5),
            (Size::Huge, 71.0, 103.25),
        ] {
            let ink = first_painted(
                MarkerLocation::AboveBar,
                MarkerShape::Xcross,
                size,
                Some("H"),
                margins,
            );
            assert!(
                (ink.height() - cap).abs() < cap * 0.06 + 1.0,
                "{size:?} {ink:?}"
            );
            assert!(
                (high - ink.center().y - stand).abs() < 2.0,
                "{size:?} {ink:?}"
            );
        }
    }

    #[test]
    fn top_and_bottom_markers_stand_from_the_margin_lines() {
        let margins = egui::Rangef::new(30.0, 80.0);
        for (location, centre) in [
            (MarkerLocation::Top, 30.0 + 11.0),
            (MarkerLocation::Bottom, 80.0 - 11.0),
        ] {
            let drawn = first_painted(location, MarkerShape::Square, Size::Tiny, None, margins);
            assert!((drawn.center().y - centre).abs() < 0.5, "{drawn:?}");
        }
    }

    #[test]
    fn a_label_shape_without_text_has_no_line_of_height_for_it() {
        let margins = egui::Rangef::new(0.0, 100.0);
        // The bubble alone: its pointer is painted after it.
        for (size, bubble) in [
            (Size::Tiny, egui::vec2(6.0, 7.08)),
            (Size::Huge, egui::vec2(34.0, 41.52)),
        ] {
            let drawn = first_painted(
                MarkerLocation::AboveBar,
                MarkerShape::LabelDown,
                size,
                None,
                margins,
            );
            assert!((drawn.size() - bubble).length() < 0.1, "{size:?} {drawn:?}");
        }
    }

    /// What `draw_markers` paints for one marker of `style` on two bars, with no text among it.
    fn marker_shapes(style: MarkerShape) -> Vec<Shape> {
        let candles = candles(3);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let mut output = VisualOutput {
            bar_count: 3,
            ..empty()
        };
        output.markers.push(MarkerOutput {
            ahead: Default::default(),
            id: 0,
            kind: MarkerKind::Shape,
            title: None,
            values: vec![true, false, true],
            character: None,
            color: 0xFF00_00FF,
            location: MarkerLocation::BelowBar,
            style,
            prices: Vec::new(),
            colors: Vec::new(),
            size: Size::Small,
            texts: Vec::new(),
            text_colors: Vec::new(),
            offset: 0,
            offset_px: 0.0,
            show_last: None,
            display: DISPLAY_PANE,
            force_overlay: false,
            editable: true,
        });
        let layer = layer(&output, &candles, &x, &y);
        let ctx = egui::Context::default();
        let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
            layer.draw_markers(ui.painter());
        });
        frame.textures_delta.clear();
        frame
            .shapes
            .into_iter()
            .map(|clipped| clipped.shape)
            .collect()
    }

    #[test]
    fn every_marker_shape_is_drawn_as_itself_and_none_as_text() {
        use MarkerShape::*;
        // Shapes painted for each of the two bars.
        for (style, per_bar) in [
            (Xcross, 2),
            (Cross, 2),
            (Circle, 1),
            (TriangleUp, 1),
            (TriangleDown, 1),
            (Flag, 3),
            (ArrowUp, 3),
            (ArrowDown, 3),
            (LabelUp, 2),
            (LabelDown, 2),
            (Square, 1),
            (Diamond, 1),
        ] {
            let shapes = marker_shapes(style);
            assert_eq!(shapes.len(), per_bar * 2, "{style:?}: {shapes:?}");
            assert!(
                shapes.iter().all(|shape| !matches!(shape, Shape::Text(_))),
                "{style:?} was typeset"
            );
        }
        let kinds = |style| -> Vec<&'static str> {
            marker_shapes(style)
                .iter()
                .take(2)
                .map(|shape| match shape {
                    Shape::Circle(_) => "circle",
                    Shape::Rect(_) => "rect",
                    Shape::LineSegment { .. } => "segment",
                    Shape::Path(path) if path.points.len() == 3 => "triangle",
                    Shape::Path(path) if path.points.len() == 4 => "quad",
                    Shape::Path(_) => "path",
                    _ => "other",
                })
                .collect()
        };
        assert_eq!(kinds(Square), ["rect", "rect"]);
        assert_eq!(kinds(Diamond)[0], "quad");
        assert_eq!(kinds(Circle)[0], "circle");
        assert_eq!(kinds(Cross), ["segment", "segment"]);
        assert_eq!(kinds(Xcross), ["segment", "segment"]);
        // An arrow is a shaft, a head and a foot; a label a body and its pointer.
        assert_eq!(kinds(ArrowUp), ["segment", "triangle"]);
        assert_eq!(kinds(LabelUp), ["rect", "path"]);
        // Up and down differ: the arrow's head leads, the label's body follows its pointer.
        assert_ne!(marker_shapes(ArrowUp), marker_shapes(ArrowDown));
        assert_ne!(marker_shapes(LabelUp), marker_shapes(LabelDown));
        assert_ne!(marker_shapes(Square), marker_shapes(TriangleUp));
    }

    /// The text and the marker `draw_markers` paints on the first bar of a marker with `text`
    /// there, at `location`: the text's rectangle and colour, and the shape's rectangle.
    fn marker_with_text(location: MarkerLocation) -> (Rect, Color32, Rect) {
        let (text, color, marker) = painted_marker(location, Size::Small, "buy", false);
        (text.visual_bounding_rect(), color, marker)
    }

    /// The same for a marker of `size` with `word` as its text, in a script pane when `in_pane`:
    /// the text as painted, its colour and the shape's rectangle. The chart's candles and plot are
    /// those of [`layer`].
    fn painted_marker(
        location: MarkerLocation,
        size: Size,
        word: &str,
        in_pane: bool,
    ) -> (egui::epaint::TextShape, Color32, Rect) {
        let candles = candles(3);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let mut output = VisualOutput {
            bar_count: 3,
            ..empty()
        };
        output.markers.push(MarkerOutput {
            ahead: Default::default(),
            id: 0,
            kind: MarkerKind::Shape,
            title: None,
            values: vec![true, true, false],
            character: None,
            color: 0xFF00_00FF,
            location,
            style: MarkerShape::TriangleUp,
            prices: Vec::new(),
            colors: Vec::new(),
            size,
            // Only the first bar has text: the second has a marker and nothing beside it.
            texts: vec![Some(word.to_owned()), None, None],
            text_colors: vec![Some(0x00FF_00FF); 3],
            offset: 0,
            offset_px: 0.0,
            show_last: None,
            display: DISPLAY_PANE,
            force_overlay: false,
            editable: true,
        });
        let mut layer = layer(&output, &candles, &x, &y);
        layer.in_pane = in_pane;
        let ctx = egui::Context::default();
        let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
            layer.draw_markers(ui.painter());
        });
        frame.textures_delta.clear();
        let shapes: Vec<_> = frame.shapes.iter().map(|clipped| &clipped.shape).collect();
        let texts: Vec<_> = shapes
            .iter()
            .filter_map(|shape| match shape {
                Shape::Text(text) => Some(text),
                _ => None,
            })
            .collect();
        assert_eq!(texts.len(), 1, "one bar has text: {shapes:?}");
        let triangles = shapes
            .iter()
            .filter(|shape| matches!(shape, Shape::Path(_)))
            .count();
        assert_eq!(triangles, 2, "both bars keep their marker");
        let first = shapes
            .iter()
            .find(|shape| matches!(shape, Shape::Path(_)))
            .expect("a marker");
        (
            texts[0].clone(),
            texts[0].fallback_color,
            first.visual_bounding_rect(),
        )
    }

    #[test]
    fn marker_text_sits_past_the_marker_away_from_the_bar_in_its_own_colour() {
        let (text, color, marker) = marker_with_text(MarkerLocation::BelowBar);
        assert!(text.min.y >= marker.max.y, "{text:?} is under {marker:?}");
        assert_eq!(color, rgba(0x00FF_00FF));
        // The ink of a word sits a point or so off the middle of its advances.
        assert!((text.center().x - marker.center().x).abs() < 1.5, "centred");
        let (text, _, marker) = marker_with_text(MarkerLocation::AboveBar);
        assert!(text.max.y <= marker.min.y, "{text:?} is over {marker:?}");
    }

    /// TradingView draws a marker's `text` at one size whatever the shape's `size`, and stands
    /// both further from the bar the larger the shape is.
    #[test]
    fn marker_text_keeps_its_size_and_the_marker_stands_as_tradingview_does() {
        let high = y_of(candles(3)[0].high);
        let mut heights = Vec::new();
        // The helper's `triangleup` over a bar points away from it, so it stands further out
        // than the other shapes' 11 and 75.
        for (size, shape, text) in [(Size::Tiny, 12.5, 25.5), (Size::Huge, 83.0, 131.5)] {
            let (word, _, marker) = painted_marker(MarkerLocation::AboveBar, size, "Sell", false);
            let word = word.visual_bounding_rect();
            assert!((high - marker.center().y - shape).abs() < 1.0, "{marker:?}");
            assert!((high - word.center().y - text).abs() < 2.0, "{word:?}");
            heights.push(word.height());
        }
        assert!((heights[0] - heights[1]).abs() < 0.1, "{heights:?}");
    }

    /// An arrow from `plotshape` with its word from a bare `label.new` on the same bar, the way
    /// signal indicators write "Buy" and "Sell": the word clears the arrow.
    #[test]
    fn a_bare_label_off_a_bar_clears_the_arrow_on_that_bar() {
        let candles = candles(3);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        for (location, yloc, style) in [
            (
                MarkerLocation::AboveBar,
                YLocation::AboveBar,
                MarkerShape::TriangleDown,
            ),
            (
                MarkerLocation::BelowBar,
                YLocation::BelowBar,
                MarkerShape::TriangleUp,
            ),
        ] {
            let mut output = VisualOutput {
                bar_count: 3,
                ..empty()
            };
            output.markers.push(MarkerOutput {
                ahead: Default::default(),
                id: 0,
                kind: MarkerKind::Shape,
                title: None,
                values: vec![false, true, false],
                character: None,
                color: 0xFF00_00FF,
                location,
                style,
                prices: Vec::new(),
                colors: Vec::new(),
                size: Size::Tiny,
                texts: Vec::new(),
                text_colors: Vec::new(),
                offset: 0,
                offset_px: 0.0,
                show_last: None,
                display: DISPLAY_PANE,
                force_overlay: false,
                editable: true,
            });
            output.labels.push(LabelOutput {
                id: 1,
                x: 1,
                y: f64::NAN,
                text: "Sell".into(),
                color: None,
                text_color: 0xFF00_00FF,
                style: LabelStyle::None,
                size: Size::Small,
                font_family: FontFamily::Default,
                tooltip: None,
                text_align: TextAlign::Center,
                yloc,
                time_anchored: false,
                force_overlay: false,
            });
            let layer = layer(&output, &candles, &x, &y);
            let drawn = shapes_of(|painter| {
                layer.draw_markers(painter);
                layer.draw_labels(painter);
            });
            let arrow = drawn
                .iter()
                .find_map(|shape| match shape {
                    Shape::Path(path) => Some(path.visual_bounding_rect()),
                    _ => None,
                })
                .expect("the arrow");
            let word = drawn
                .iter()
                .find_map(|shape| match shape {
                    Shape::Text(text) => Some(text.visual_bounding_rect()),
                    _ => None,
                })
                .expect("the word");
            assert!(!word.intersects(arrow), "{location:?}: {word:?} {arrow:?}");
        }
    }

    #[test]
    fn marker_text_at_a_margin_line_goes_inwards() {
        let (word, _, marker) = painted_marker(MarkerLocation::Top, Size::Tiny, "Sell", false);
        assert!(word.visual_bounding_rect().min.y >= marker.max.y);
        let (word, _, marker) = painted_marker(MarkerLocation::Bottom, Size::Tiny, "Sell", false);
        assert!(word.visual_bounding_rect().max.y <= marker.min.y);
    }

    /// In a script pane a marker and its text stand off the bar's price as on the chart.
    #[test]
    fn a_pane_hangs_markers_off_the_bar_as_the_chart_does() {
        for location in [MarkerLocation::AboveBar, MarkerLocation::BelowBar] {
            for size in [Size::Tiny, Size::Huge] {
                let (word, _, marker) = painted_marker(location, size, "Sell", false);
                let (in_word, _, in_marker) = painted_marker(location, size, "Sell", true);
                assert_eq!(marker, in_marker, "{location:?} {size:?}");
                assert_eq!(word.pos, in_word.pos, "{location:?} {size:?}");
            }
        }
    }

    #[test]
    fn the_lines_of_a_markers_text_are_centred_and_run_away_from_the_bar() {
        for location in [MarkerLocation::AboveBar, MarkerLocation::BelowBar] {
            let (one, _, _) = painted_marker(location, Size::Tiny, "Sell", false);
            let (two, _, marker) = painted_marker(location, Size::Tiny, "Sell\nl", false);
            let centres: Vec<f32> = two
                .galley
                .rows
                .iter()
                .map(|row| two.pos.x + row.rect().center().x)
                .collect();
            assert_eq!(centres.len(), 2);
            for centre in centres {
                assert!((centre - marker.center().x).abs() < 1.0, "{centre}");
            }
            let (one, two) = (one.visual_bounding_rect(), two.visual_bounding_rect());
            if location == MarkerLocation::AboveBar {
                assert!(two.min.y < one.min.y && (two.max.y - one.max.y).abs() < 3.0);
            } else {
                assert!(two.max.y > one.max.y && (two.min.y - one.min.y).abs() < 3.0);
            }
        }
    }

    #[test]
    #[ignore = "writes images for a person to look at"]
    fn gallery_of_the_marker_shapes() {
        use crate::ui::render_tests::{Screen, gallery_dir};
        use MarkerShape::*;
        if gallery_dir().is_none() {
            return;
        }
        let shapes = [
            Xcross,
            Cross,
            Circle,
            TriangleUp,
            TriangleDown,
            Flag,
            ArrowUp,
            ArrowDown,
            Square,
            Diamond,
        ];
        let mut screen = Screen::new(egui::vec2(10.0 * 64.0 + 20.0, 3.0 * 64.0 + 230.0));
        let mut last = None;
        for _ in 0..2 {
            last = Some(screen.run(Vec::new(), |ui| {
                let painter = ui.painter();
                for (column, size) in [
                    Size::Tiny,
                    Size::Small,
                    Size::Normal,
                    Size::Large,
                    Size::Huge,
                ]
                .into_iter()
                .enumerate()
                {
                    let at = Pos2::new(60.0 + column as f32 * 110.0, 320.0);
                    let font = geometry::char_font_size(size, 6.0);
                    draw_char(painter, "H", font, at, Color32::from_rgb(38, 166, 154));
                }
                for (row, size) in [Size::Small, Size::Normal, Size::Huge]
                    .into_iter()
                    .enumerate()
                {
                    for (column, style) in shapes.into_iter().enumerate() {
                        let centre =
                            Pos2::new(42.0 + column as f32 * 64.0, 48.0 + row as f32 * 64.0);
                        let color = if column % 2 == 0 {
                            Color32::from_rgb(38, 166, 154)
                        } else {
                            Color32::from_rgb(239, 83, 80)
                        };
                        draw_marker_shape(
                            painter,
                            style,
                            centre,
                            geometry::marker_size(size, 6.0),
                            color,
                        );
                    }
                }
            }));
        }
        screen.save("pine-marker-shapes", last.expect("a frame"));
    }

    #[test]
    fn an_hline_is_drawn_in_the_colour_the_script_gave_it() {
        // `color.new(color.yellow, 70)`: already faint, so the painter must not fade it again.
        let candles = candles(3);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let mut output = VisualOutput {
            bar_count: 3,
            ..empty()
        };
        let given = 0xFFEB_3B4D;
        output.hlines.push(HorizontalLine {
            id: 0,
            value: 100.0,
            color: given,
            title: None,
            style: LineStyle::Dashed,
            width: 1,
            display: DISPLAY_PANE,
            editable: true,
        });
        let layer = layer(&output, &candles, &x, &y);
        let shapes = shapes_of(|painter| layer.draw_horizontal_lines(painter));
        assert!(!shapes.is_empty());
        for shape in shapes {
            let Shape::Path(dash) = shape else {
                panic!("a dash is a path");
            };
            let expected = egui::epaint::ColorMode::Solid(rgba(given));
            assert_eq!(dash.stroke.color, expected, "no extra fade");
        }
    }

    #[test]
    fn markers_hlines_backgrounds_and_barcolors() {
        let candles = candles(3);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let mut output = VisualOutput {
            bar_count: 3,
            ..empty()
        };
        output.markers.push(MarkerOutput {
            ahead: Default::default(),
            id: 0,
            kind: MarkerKind::Shape,
            title: None,
            values: vec![false, true, true],
            character: None,
            color: 0xFF00_00FF,
            location: MarkerLocation::BelowBar,
            style: MarkerShape::Circle,
            prices: Vec::new(),
            colors: Vec::new(),
            size: Size::Small,
            texts: Vec::new(),
            text_colors: Vec::new(),
            offset: 0,
            offset_px: 0.0,
            show_last: None,
            display: DISPLAY_PANE,
            force_overlay: false,
            editable: true,
        });
        output.hlines.push(HorizontalLine {
            id: 0,
            value: 100.0,
            color: 0x8080_80FF,
            title: None,
            style: LineStyle::Dashed,
            width: 1,
            display: DISPLAY_PANE,
            editable: true,
        });
        output.backgrounds.push(ColorOutput {
            ahead: Default::default(),
            id: 0,
            title: None,
            colors: vec![None, Some(0xFF00_0030), None],
            offset: 0,
            show_last: None,
            editable: true,
        });
        output.bar_colors.push(ColorOutput {
            ahead: Default::default(),
            id: 0,
            title: None,
            colors: vec![None, None, Some(0x00FF_00FF)],
            offset: 0,
            show_last: None,
            editable: true,
        });
        let layer = layer(&output, &candles, &x, &y);
        assert_eq!(
            shapes_drawn(|painter| layer.draw_markers(painter)),
            2,
            "two true bars"
        );
        assert!(shapes_drawn(|painter| layer.draw_horizontal_lines(painter)) > 0);
        assert_eq!(
            shapes_drawn(|painter| layer.draw_background(painter)),
            1,
            "one band mesh"
        );
        assert_eq!(layer.bar_color(2), Some(rgba(0x00FF_00FF)));
        assert_eq!(layer.bar_color(0), None);
        // Absolute markers sit at their price (series are right-aligned: one value is the last bar's); bar markers hang off the candle.
        assert_eq!(
            layer.marker_y(MarkerLocation::Absolute, Some(150.0), 2, 25.0),
            y_of(150.0)
        );
        assert_eq!(
            layer.marker_y(MarkerLocation::BelowBar, None, 1, 9.5),
            y_of(96.0) + 9.5
        );
        assert_eq!(
            layer.marker_y(MarkerLocation::AboveBar, None, 1, 9.5),
            y_of(106.0) - 9.5
        );
        // `location.top` and `bottom` are the margin lines, with or without candles.
        let mut in_pane = self::layer(&output, &candles, &x, &y);
        in_pane.in_pane = true;
        for layer in [&layer, &in_pane] {
            assert_eq!(layer.marker_y(MarkerLocation::Top, None, 1, 9.5), 9.5);
            assert_eq!(layer.marker_y(MarkerLocation::Bottom, None, 1, 9.5), 90.5);
        }
        for location in [MarkerLocation::AboveBar, MarkerLocation::BelowBar] {
            assert_eq!(
                in_pane.marker_y(location, None, 1, 9.5),
                layer.marker_y(location, None, 1, 9.5)
            );
        }
    }

    #[test]
    fn fills_between_plots_need_both_plots_and_a_colour() {
        let candles = candles(4);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let mut output = VisualOutput {
            bar_count: 4,
            ..empty()
        };
        let mut a = plot_output(vec![Some(110.0); 4], PlotStyle::Line);
        a.id = 1;
        let mut b = plot_output(
            vec![Some(100.0), Some(100.0), None, Some(100.0)],
            PlotStyle::Line,
        );
        b.id = 2;
        output.plots.extend([a, b]);
        output.fills.push(FillOutput {
            ahead: Default::default(),
            id: 0,
            anchors: FillAnchors::Plots(1, 2),
            constant: true,
            colors: vec![Some(0x00FF_0040); 4],
            title: None,
            gradients: Vec::new(),
            fill_gaps: false,
            gap_index: None,
            editable: true,
            show_last: None,
            drawn_from: 0,
        });
        let layer = layer(&output, &candles, &x, &y);
        // Bars 0-1 form a run; bar 2 has no second plot; bar 3 alone is too short to fill.
        assert_eq!(shapes_drawn(|painter| layer.draw_fills(painter)), 1);
        output.fills[0].anchors = FillAnchors::Plots(1, 99);
        let layer = self::layer(&output, &candles, &x, &y);
        assert_eq!(
            shapes_drawn(|painter| layer.draw_fills(painter)),
            0,
            "unknown plot"
        );
    }

    #[test]
    fn show_last_leaves_older_bars_of_plots_and_fills_undrawn() {
        let candles = candles(5);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let mut output = VisualOutput {
            bar_count: 5,
            ..empty()
        };
        let mut a = plot_output(vec![Some(110.0); 5], PlotStyle::Circles);
        a.id = 1;
        a.drawn_from = 3;
        let mut b = plot_output(vec![Some(100.0); 5], PlotStyle::Circles);
        b.id = 2;
        output.plots.extend([a, b]);
        output.fills.push(FillOutput {
            id: 0,
            anchors: FillAnchors::Plots(1, 2),
            constant: true,
            colors: vec![Some(0x00FF_0040); 5],
            title: None,
            gradients: Vec::new(),
            fill_gaps: false,
            gap_index: None,
            show_last: None,
            drawn_from: 2,
            ahead: Default::default(),
            editable: true,
        });
        for fill_gaps in [false, true] {
            output.fills[0].fill_gaps = fill_gaps;
            let layer = layer(&output, &candles, &x, &y);
            // Two circles of the first plot and five of the second.
            assert_eq!(shapes_drawn(|painter| layer.draw_plots(painter)), 7);
            let bounds = shapes_of(|painter| layer.draw_fills(painter))
                .iter()
                .map(|shape| shape.visual_bounding_rect())
                .reduce(Rect::union)
                .expect("filled");
            assert_eq!((bounds.min.x, bounds.max.x), (x_of(2), x_of(4)));
        }
    }

    #[test]
    fn fillgaps_fills_the_bars_a_plot_has_no_value_on() {
        let candles = candles(5);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let mut output = VisualOutput {
            bar_count: 5,
            ..empty()
        };
        let mut a = plot_output(
            vec![Some(110.0), None, None, None, Some(110.0)],
            PlotStyle::Line,
        );
        a.id = 1;
        let mut b = plot_output(vec![Some(100.0); 5], PlotStyle::Line);
        b.id = 2;
        output.plots.extend([a, b]);
        output.fills.push(FillOutput {
            ahead: Default::default(),
            id: 0,
            anchors: FillAnchors::Plots(1, 2),
            constant: true,
            colors: vec![Some(0x00FF_0040); 5],
            title: None,
            gradients: Vec::new(),
            fill_gaps: false,
            gap_index: None,
            editable: true,
            show_last: None,
            drawn_from: 0,
        });
        let span = |output: &VisualOutput| {
            let layer = layer(output, &candles, &x, &y);
            shapes_of(|painter| layer.draw_fills(painter))
                .iter()
                .map(|shape| match shape {
                    Shape::Mesh(mesh) => mesh.calc_bounds(),
                    other => panic!("a mesh, got {other:?}"),
                })
                .reduce(Rect::union)
        };
        assert_eq!(
            span(&output),
            None,
            "no segment has both plots at both ends"
        );
        output.fills[0].fill_gaps = true;
        let bounds = span(&output).expect("bridged");
        assert_eq!((bounds.min.x, bounds.max.x), (x_of(0), x_of(4)));
        assert_eq!((bounds.min.y, bounds.max.y), (y_of(110.0), y_of(100.0)));
    }

    #[test]
    fn fillgaps_bridges_to_a_value_before_the_view_and_closes_at_its_edge() {
        // Three candles in view of a six-bar series: the top had a value before the view and has
        // none since, so the fill runs from it to the other plot on the last bar in view.
        let candles = candles(3);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let mut output = VisualOutput {
            bar_count: 6,
            ..empty()
        };
        let mut a = plot_output(
            vec![Some(130.0), None, None, None, None, None],
            PlotStyle::Line,
        );
        a.id = 1;
        let mut b = plot_output(vec![Some(100.0); 6], PlotStyle::Line);
        b.id = 2;
        output.plots.extend([a, b]);
        output.fills.push(FillOutput {
            ahead: Default::default(),
            id: 0,
            anchors: FillAnchors::Plots(1, 2),
            constant: true,
            colors: vec![Some(0x00FF_0040); 6],
            title: None,
            gradients: Vec::new(),
            fill_gaps: true,
            gap_index: None,
            editable: true,
            show_last: None,
            drawn_from: 0,
        });
        let layer = layer(&output, &candles, &x, &y);
        let bounds = shapes_of(|painter| layer.draw_fills(painter))
            .iter()
            .map(|shape| match shape {
                Shape::Mesh(mesh) => mesh.calc_bounds(),
                other => panic!("a mesh, got {other:?}"),
            })
            .reduce(Rect::union)
            .expect("drawn");
        // Bar 3 of the series is the first in view: 130 at bar 0, 100 at bar 5, so 112 there.
        assert_eq!((bounds.min.x, bounds.max.x), (x_of(0), x_of(2)));
        assert!((bounds.min.y - y_of(112.0)).abs() < 1e-3, "{bounds:?}");
        assert_eq!(bounds.max.y, y_of(100.0));
    }

    #[test]
    fn a_gradient_fill_is_bridged_as_a_flat_one_and_a_gradient_of_na_leaves_the_gap() {
        // TradingView, probe_gradient.pine: the top is missing on bars 1-3.
        let candles = candles(5);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let mut output = VisualOutput {
            bar_count: 5,
            ..empty()
        };
        let mut a = plot_output(
            vec![Some(110.0), None, None, None, Some(110.0)],
            PlotStyle::Line,
        );
        a.id = 1;
        let mut b = plot_output(vec![Some(100.0); 5], PlotStyle::Line);
        b.id = 2;
        output.plots.extend([a, b]);
        let gradient = Some(FillGradient {
            top: 110.0,
            bottom: 100.0,
            top_color: 0xFF00_00FF,
            bottom_color: 0x0000_FFFF,
        });
        output.fills.push(FillOutput {
            ahead: Default::default(),
            id: 0,
            anchors: FillAnchors::Plots(1, 2),
            constant: false,
            colors: vec![None; 5],
            title: None,
            gradients: vec![gradient; 5],
            fill_gaps: true,
            gap_index: None,
            editable: true,
            show_last: None,
            drawn_from: 0,
        });
        let span = |output: &VisualOutput| {
            let layer = layer(output, &candles, &x, &y);
            shapes_of(|painter| layer.draw_fills(painter))
                .iter()
                .map(|shape| match shape {
                    Shape::Mesh(mesh) => mesh.calc_bounds(),
                    other => panic!("a mesh, got {other:?}"),
                })
                .reduce(Rect::union)
        };
        let bounds = span(&output).expect("bridged");
        assert_eq!((bounds.min.x, bounds.max.x), (x_of(0), x_of(4)));
        // Without `fillgaps` no segment has both plots at both ends.
        output.fills[0].fill_gaps = false;
        assert_eq!(span(&output), None);
        // A gradient of `na` on the bars of the gap is out of any run: the bridge is not drawn.
        // What is left is the last segment, which opens from the other plot over one bar (the
        // slanted edge of TradingView's probe B).
        output.fills[0].fill_gaps = true;
        output.fills[0].gradients[1..4].fill(None);
        let bounds = span(&output).expect("the last segment");
        assert_eq!((bounds.min.x, bounds.max.x), (x_of(3), x_of(4)));
    }

    #[test]
    fn fillgaps_edges_are_straight_on_the_screen_of_a_logarithmic_scale() {
        // 100 on the first bar and 10 000 on the last, nothing between: on a logarithmic axis the
        // middle of the edge is 1 000 (halfway up the screen), not 5 050.
        fn y_log(price: f64) -> f32 {
            (200.0 - 40.0 * price.log10()) as f32
        }
        let candles = candles(5);
        let (x, y) = (x_of as fn(i64) -> f32, y_log as fn(f64) -> f32);
        let mut output = VisualOutput {
            bar_count: 5,
            ..empty()
        };
        let mut a = plot_output(
            vec![Some(100.0), None, None, None, Some(10_000.0)],
            PlotStyle::Line,
        );
        a.id = 1;
        let mut b = plot_output(vec![Some(1.0); 5], PlotStyle::Line);
        b.id = 2;
        output.plots.extend([a, b]);
        output.fills.push(FillOutput {
            ahead: Default::default(),
            id: 0,
            anchors: FillAnchors::Plots(1, 2),
            constant: true,
            colors: vec![Some(0x00FF_0040); 5],
            title: None,
            gradients: Vec::new(),
            fill_gaps: true,
            gap_index: None,
            editable: true,
            show_last: None,
            drawn_from: 0,
        });
        let layer = layer(&output, &candles, &x, &y);
        let middle = x_of(2);
        let top = shapes_of(|painter| layer.draw_fills(painter))
            .iter()
            .flat_map(|shape| match shape {
                Shape::Mesh(mesh) => mesh.vertices.clone(),
                other => panic!("a mesh, got {other:?}"),
            })
            .filter(|vertex| vertex.pos.x == middle)
            .map(|vertex| vertex.pos.y)
            .reduce(f32::min)
            .expect("a vertex on the middle bar");
        assert!((top - y_log(1_000.0)).abs() < 1e-3, "{top}");
    }

    /// Pictures of `fillgaps = true` fills made by running scripts: the same scripts were put on
    /// TradingView, whose screenshots the rules in `fill_gaps` come from. Run by hand:
    /// `DEGENVIEW_GALLERY_DIR=<folder> cargo test -p degenview --lib gallery_fillgaps -- --ignored`.
    #[test]
    #[ignore = "writes pictures only when DEGENVIEW_GALLERY_DIR is set"]
    fn gallery_fillgaps() {
        use crate::ui::render_tests::{Screen, gallery_dir};
        use degenview_pine::compiler::program::SymbolInfo;
        use degenview_pine::compiler::{self, NoLibraries};
        use degenview_pine::runtime::session::Session;
        use degenview_pine::syntax::token::Limits;
        if gallery_dir().is_none() {
            return;
        }
        let scripts: [(&str, &str, usize, f64); 4] = [
            (
                "fillgaps-interior",
                "k = bar_index % 30\n\
                 gap = k >= 10 and k < 20\n\
                 t1 = gap ? na : (k < 10 ? 10.0 : 40.0)\n\
                 p1 = plot(t1)\np2 = plot(0.0)\n\
                 fill(p1, p2, color.new(color.green, 60), fillgaps = true)\n\
                 p3 = plot(160.0)\n\
                 p4 = plot(gap ? na : 100.0 + (k < 10 ? 10.0 : 40.0))\n\
                 fill(p3, p4, color.new(color.orange, 60), fillgaps = true)\n\
                 p5 = plot(gap ? na : 200.0 + (k < 10 ? 30.0 : 40.0))\n\
                 p6 = plot(gap ? na : 200.0 + (k < 10 ? 0.0 : 10.0))\n\
                 fill(p5, p6, color.new(color.blue, 60), fillgaps = true)\n\
                 ga = k >= 5 and k < 15\n\
                 gb = k >= 10 and k < 20\n\
                 p7 = plot(ga ? na : 300.0 + (k < 5 ? 30.0 : 40.0))\n\
                 p8 = plot(gb ? na : 300.0 + (k < 10 ? 0.0 : 10.0))\n\
                 fill(p7, p8, color.new(color.purple, 60), fillgaps = true)",
                90,
                1.0,
            ),
            (
                "fillgaps-edges",
                "k = bar_index % 30\n\
                 gap = k >= 10 and k < 20\n\
                 tail = last_bar_index - bar_index < 6\n\
                 a1 = plot(tail ? na : 30.0)\na2 = plot(0.0)\n\
                 fill(a1, a2, color.new(color.green, 60), fillgaps = true)\n\
                 c1 = plot(230.0)\nc2 = plot(200.0)\n\
                 fill(c1, c2, gap ? na : color.new(color.blue, 60), fillgaps = true)\n\
                 e1 = plot(gap ? na : 430.0)\ne2 = plot(400.0)\n\
                 fill(e1, e2, k < 15 ? color.new(color.green, 60) : color.new(color.red, 60), fillgaps = true)",
                90,
                0.85,
            ),
            (
                "fillgaps-sloping",
                "k = bar_index % 20\n\
                 tail = last_bar_index - bar_index < 6\n\
                 a1 = plot(tail ? na : k + 10.0)\na2 = plot(k + 0.0)\n\
                 fill(a1, a2, color.new(color.green, 60), fillgaps = true)\n\
                 gap = k >= 8 and k < 14\n\
                 b1 = plot(gap ? na : 60.0 + k + 10.0)\nb2 = plot(60.0 + k)\n\
                 fill(b1, b2, k < 11 ? color.new(color.orange, 40) : color.new(color.blue, 40), fillgaps = true)",
                60,
                4.0,
            ),
            (
                "fillgaps-gradient-positional",
                "k = bar_index % 30\n\
                 gap = k >= 10 and k < 20\n\
                 c1 = color.new(color.green, 20)\nc2 = color.new(color.red, 20)\n\
                 p1 = plot(gap ? na : (k < 10 ? 10.0 : 40.0))\np2 = plot(0.0)\n\
                 fill(p1, p2, 40.0, 0.0, c1, c2, fillgaps = true)\n\
                 q1 = plot(gap ? na : 100.0 + (k < 10 ? 10.0 : 40.0))\nq2 = plot(100.0)\n\
                 fill(q1, q2, gap ? na : 140.0, 100.0, c1, c2, fillgaps = true)\n\
                 r1 = plot(gap ? na : 200.0 + (k < 10 ? 10.0 : 40.0))\nr2 = plot(200.0)\n\
                 fill(r1, r2, 240.0, 200.0, c1, c2, fillgaps = false)\n\
                 s1 = plot(gap ? na : 300.0 + (k < 10 ? 10.0 : 40.0))\ns2 = plot(300.0)\n\
                 fill(s1, s2, color.new(color.blue, 50), \"Band\", true, 100, true)\n\
                 u1 = plot(gap ? na : 400.0 + (k < 10 ? 10.0 : 40.0))\nu2 = plot(400.0)\n\
                 fill(u1, u2, 440.0, 400.0, c1, c2, \"Grad\", display.all, true)\n\
                 v1 = plot(gap ? na : 500.0 + (k < 10 ? 10.0 : 40.0))\nv2 = plot(500.0)\n\
                 fill(v1, v2, color.new(color.orange, 50), \"NoGaps\", true, 100)",
                90,
                0.65,
            ),
        ];
        for (name, body, count, scale) in scripts {
            let source = format!("//@version=6\nindicator(\"G\")\n{body}");
            let program = compiler::compile(&source, Limits::default(), &NoLibraries);
            assert!(program.is_valid(), "{name}: {:?}", program.diagnostics);
            let klines = candles(count);
            let mut session = Session::new(
                program,
                std::collections::HashMap::new(),
                Limits::default(),
                None,
                SymbolInfo::default(),
                None,
                None,
            );
            session.evaluate(&klines).expect("runs");
            let output = session.output();
            let x = |i: i64| 12.0 + i as f32 * (760.0 / count as f32);
            let y = move |v: f64| 390.0 - (v * scale) as f32;
            let layer = PineLayer {
                plot: Rect::from_min_max(Pos2::ZERO, Pos2::new(800.0, 400.0)),
                margins: egui::Rangef::new(0.0, 400.0),
                slot_width: 760.0 / count as f32,
                width_for: &|_| 8.0,
                ..self::layer(&output, &klines, &x, &y)
            };
            let mut screen = Screen::new(egui::Vec2::new(800.0, 400.0));
            let frame = screen.run(Vec::new(), |ui| {
                ui.painter()
                    .rect_filled(ui.max_rect(), 0.0, Color32::from_gray(18));
                layer.draw_fills(ui.painter());
            });
            screen.save(name, frame);
        }
    }

    #[test]
    fn a_band_between_hlines_spans_the_plot_only_with_a_const_colour() {
        let candles = candles(3);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let mut output = VisualOutput {
            bar_count: 3,
            ..empty()
        };
        for (id, value) in [(1, 80.0), (2, 20.0)] {
            output.hlines.push(HorizontalLine {
                id,
                value,
                color: 0x8080_80FF,
                title: None,
                style: LineStyle::Dashed,
                width: 1,
                // A hidden level still bounds its band.
                display: 0,
                editable: true,
            });
        }
        output.fills.push(FillOutput {
            ahead: Default::default(),
            id: 3,
            anchors: FillAnchors::Hlines(1, 2),
            constant: true,
            colors: vec![Some(0x00FF_0040); 3],
            title: None,
            gradients: Vec::new(),
            fill_gaps: false,
            gap_index: None,
            editable: true,
            show_last: None,
            drawn_from: 0,
        });
        let width = |output: &VisualOutput| {
            let layer = layer(output, &candles, &x, &y);
            let shapes = shapes_of(|painter| layer.draw_fills(painter));
            let bounds = shapes
                .iter()
                .map(|shape| match shape {
                    Shape::Mesh(mesh) => mesh.calc_bounds(),
                    other => panic!("a mesh, got {other:?}"),
                })
                .reduce(Rect::union)
                .expect("a band");
            assert_eq!((bounds.min.y, bounds.max.y), (y_of(80.0), y_of(20.0)));
            (bounds.min.x, bounds.max.x)
        };
        assert_eq!(width(&output), (0.0, 200.0), "the whole plot");
        // The same colour on every bar, but not a `const` one.
        output.fills[0].constant = false;
        assert_eq!(width(&output), (x_of(0), x_of(2)), "over the bars");
        // `hline(na)` leaves no level, and no band.
        output.hlines.pop();
        let layer = layer(&output, &candles, &x, &y);
        assert_eq!(shapes_drawn(|painter| layer.draw_fills(painter)), 0);
    }

    #[test]
    fn tables_pin_inside_the_plot_and_draw_cells() {
        let candles = candles(3);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let mut output = VisualOutput {
            bar_count: 3,
            ..empty()
        };
        output.tables.push(TableOutput {
            id: 0,
            position: TablePosition::TopRight,
            columns: 2,
            rows: 1,
            background_color: Some(0x1020_30FF),
            border_color: Some(0xFFFF_FFFF),
            border_width: 1,
            frame_color: Some(0xFFFF_FFFF),
            frame_width: 1,
            cells: vec![
                TableCell {
                    column: 0,
                    row: 0,
                    text: "RSI".into(),
                    text_color: 0xFFFF_FFFF,
                    background_color: None,
                    text_size: Size::Normal,
                    text_font_family: FontFamily::Default,
                    column_span: 1,
                    row_span: 1,
                    text_horizontal_align: TextAlign::Center,
                    text_vertical_align: TextAlign::Center,
                    width: 0.0,
                    height: 0.0,
                    tooltip: None,
                },
                TableCell {
                    column: 1,
                    text: "55".into(),
                    ..TableCell {
                        column: 1,
                        row: 0,
                        text: String::new(),
                        text_color: 0xFFFF_FFFF,
                        background_color: Some(0x0000_00FF),
                        text_size: Size::Normal,
                        text_font_family: FontFamily::Default,
                        column_span: 1,
                        row_span: 1,
                        text_horizontal_align: TextAlign::Center,
                        text_vertical_align: TextAlign::Center,
                        width: 0.0,
                        height: 0.0,
                        tooltip: None,
                    }
                },
            ],
            force_overlay: false,
        });
        let layer = layer(&output, &candles, &x, &y);
        let mut taken = Vec::new();
        let shapes = shapes_of(|painter| taken = layer.draw_tables(painter));
        // Background, a cell background, two texts, one separator, the frame.
        assert!(shapes.len() >= 5);
        // The rect handed back is where the table stands: pinned at the corner, holding all of it.
        let [table] = taken[..] else {
            panic!("one rect per table, got {taken:?}");
        };
        let area = layer.plot.shrink(geometry::TABLE_MARGIN);
        assert_eq!(table.right(), area.right());
        assert_eq!(table.top(), area.top());
        for shape in &shapes {
            assert!(
                table
                    .expand(1.0)
                    .contains_rect(shape.visual_bounding_rect()),
                "{shape:?} drawn outside {table:?}"
            );
        }
    }

    #[test]
    fn strategy_trades_draw_connectors_arrows_and_dots() {
        use degenview_pine::strategy::{OpenTrade, StrategyReport, StrategySettings, Trade};
        let candles = candles(5);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let mut output = empty();
        output.strategy = Some(StrategyReport {
            settings: StrategySettings::default(),
            trades: vec![Trade {
                id: 1,
                entry_id: "L".into(),
                exit_id: "X".into(),
                is_long: true,
                quantity: 1.0,
                entry_bar: 1,
                entry_time: 0,
                entry_price: 100.0,
                exit_bar: 3,
                exit_time: 0,
                exit_price: 110.0,
                commission: 0.0,
                profit: 10.0,
                ..Trade::default()
            }],
            open_trades: vec![OpenTrade {
                entry_id: "S".into(),
                is_long: false,
                quantity: 1.0,
                entry_bar: 4,
                entry_time: 0,
                entry_price: 108.0,
                entry_commission: 0.0,
                ..OpenTrade::default()
            }],
            equity: Vec::new(),
            open_profit: 0.0,
            sharpe_ratio: None,
            buy_and_hold_return: None,
            chart: crate::model::ChartKind::Standard,
        });
        let layer = layer(&output, &candles, &x, &y);
        // A dashed connector (several dashes), the entry arrow, the exit dot and the open trade's arrow.
        assert!(shapes_drawn(|painter| layer.draw_strategy_trades(painter)) >= 4);
        let mut pane = self::layer(&output, &candles, &x, &y);
        pane.in_pane = true;
        assert_eq!(
            shapes_drawn(|painter| pane.draw_strategy_trades(painter)),
            0,
            "chart-only"
        );
    }

    /// The script's own scale, far from the chart's prices (a 0-100 oscillator on a 60,000
    /// chart).
    fn own_y(value: f64) -> f32 {
        (400.0 - value * 3.0) as f32
    }

    #[test]
    fn what_hangs_off_a_candle_follows_the_price_axis_and_the_scripts_own_values_its_own_scale() {
        use degenview_pine::strategy::{StrategyReport, StrategySettings, Trade};
        let candles = candles(3);
        let (x, price) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let own = own_y as fn(f64) -> f32;
        let mut output = VisualOutput {
            bar_count: 3,
            ..empty()
        };
        let label = |yloc, value| LabelOutput {
            id: 1,
            x: 1,
            y: value,
            text: "go".into(),
            color: Some(0xFF00_00FF),
            text_color: 0xFFFF_FFFF,
            style: LabelStyle::LabelDown,
            size: Size::Normal,
            tooltip: None,
            text_align: TextAlign::Center,
            yloc,
            font_family: FontFamily::Default,
            time_anchored: false,
            force_overlay: false,
        };
        output.labels.push(label(YLocation::AboveBar, f64::NAN));
        output.labels.push(label(YLocation::BelowBar, f64::NAN));
        output.labels.push(label(YLocation::Price, 40.0));
        output.markers.push(MarkerOutput {
            ahead: Default::default(),
            id: 0,
            kind: MarkerKind::Shape,
            title: None,
            values: vec![true, true, true],
            character: None,
            color: 0xFF00_00FF,
            location: MarkerLocation::BelowBar,
            style: MarkerShape::Circle,
            prices: Vec::new(),
            colors: Vec::new(),
            size: Size::Small,
            texts: Vec::new(),
            text_colors: Vec::new(),
            offset: 0,
            offset_px: 0.0,
            show_last: None,
            display: DISPLAY_PANE,
            force_overlay: false,
            editable: true,
        });
        output.strategy = Some(StrategyReport {
            settings: StrategySettings::default(),
            trades: vec![Trade {
                id: 1,
                is_long: true,
                quantity: 1.0,
                entry_bar: 0,
                entry_price: 100.0,
                exit_bar: 2,
                exit_price: 110.0,
                profit: 10.0,
                ..Trade::default()
            }],
            open_trades: Vec::new(),
            equity: Vec::new(),
            open_profit: 0.0,
            sharpe_ratio: None,
            buy_and_hold_return: None,
            chart: crate::model::ChartKind::Standard,
        });
        let mut layer = layer(&output, &candles, &x, &own);
        layer.price_y = &price;
        // Above and below a bar hang off the candle, which is on the price axis.
        assert_eq!(
            layer.label_y(&output.labels[0]),
            Some(price(candles[1].high) - 30.0)
        );
        assert_eq!(
            layer.label_y(&output.labels[1]),
            Some(price(candles[1].low) + 30.0)
        );
        // A price the script wrote is a value of the script's own.
        assert_eq!(layer.label_y(&output.labels[2]), Some(own(40.0)));
        let below = layer.marker_y(MarkerLocation::BelowBar, None, 1, MARKER_OFFSET);
        assert_eq!(below, price(candles[1].low) + MARKER_OFFSET);
        assert_eq!(
            layer.marker_y(MarkerLocation::Absolute, Some(55.0), 1, 0.0),
            own(55.0)
        );
        // A trade filled at a price of the chart.
        let dots: Vec<Pos2> = shapes_of(|painter| layer.draw_strategy_trades(painter))
            .into_iter()
            .filter_map(|shape| match shape {
                Shape::Circle(circle) => Some(circle.center),
                _ => None,
            })
            .collect();
        assert_eq!(dots, [Pos2::new(x_of(2), price(110.0))]);
    }

    fn one_candle_output(bar_style: bool, color: Option<u32>, border: Option<u32>) -> VisualOutput {
        use degenview_pine::outputs::{CandleBar, CandleOutput, DISPLAY_ALL};
        let mut output = VisualOutput {
            bar_count: 1,
            ..empty()
        };
        output.candles.push(CandleOutput {
            id: 0,
            title: None,
            bars: vec![Some(CandleBar {
                open: 101.0,
                high: 98.0,
                low: 104.0,
                close: 103.0,
                color,
                wick_color: color,
                border_color: border,
            })],
            display: DISPLAY_ALL,
            bar_style,
            editable: true,
            show_last: None,
            force_overlay: false,
        });
        output
    }

    #[test]
    fn plotbar_draws_a_stem_and_two_ticks_and_plotcandle_a_wick_and_a_body() {
        let candles = candles(1);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let bar = one_candle_output(true, Some(0x00FF_00FF), Some(0xFF00_00FF));
        let bar_layer = layer(&bar, &candles, &x, &y);
        assert_eq!(shapes_drawn(|painter| bar_layer.draw_candles(painter)), 3);
        // A candle with no border of its own: a wick and a body.
        let candle = one_candle_output(false, Some(0x00FF_00FF), None);
        let candle_layer = layer(&candle, &candles, &x, &y);
        assert_eq!(
            shapes_drawn(|painter| candle_layer.draw_candles(painter)),
            2
        );
        // A bar with no colour draws nothing; so does a bar the script left `na`.
        let invisible = one_candle_output(true, None, None);
        let invisible_layer = layer(&invisible, &candles, &x, &y);
        assert_eq!(
            shapes_drawn(|painter| invisible_layer.draw_candles(painter)),
            0
        );
    }

    #[test]
    fn a_plotcandle_doji_keeps_a_pixel_of_body_and_its_rows_sit_on_the_grid() {
        let mut output = one_candle_output(false, Some(0x00FF_00FF), None);
        if let Some(bar) = output.candles[0].bars[0].as_mut() {
            (bar.open, bar.close) = (101.3, 101.3);
        }
        let candles = candles(1);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let layer = layer(&output, &candles, &x, &y);
        let drawn = shapes_of(|painter| layer.draw_candles(painter));
        let [Shape::Rect(wick), Shape::Rect(body)] = &drawn[..] else {
            panic!("a wick and a body, got {drawn:?}");
        };
        assert_eq!(body.rect.height(), 1.0);
        assert!(body.rect.min.y >= wick.rect.min.y && body.rect.max.y <= wick.rect.max.y);
        for edge in [
            wick.rect.min.y,
            wick.rect.max.y,
            body.rect.min.y,
            body.rect.max.y,
        ] {
            assert_eq!(edge, edge.round());
        }
    }

    #[test]
    fn a_script_may_colour_a_bar_more_than_once_and_the_last_colour_wins() {
        let mut output = empty();
        for colors in [
            vec![Some(0xFF00_00FF), Some(0xFF00_00FF), None, None, None],
            vec![None, Some(0x00FF_00FF), None, None, Some(0x0000_FFFF)],
        ] {
            output.bar_colors.push(ColorOutput {
                ahead: Default::default(),
                id: output.bar_colors.len(),
                title: None,
                colors,
                offset: 0,
                show_last: None,
                editable: true,
            });
        }
        let red = rgba(0xFF00_00FF);
        let green = rgba(0x00FF_00FF);
        assert_eq!(bar_color_at(&output, 5, 0, 0), Some(red));
        assert_eq!(
            bar_color_at(&output, 5, 0, 1),
            Some(green),
            "the later call wins"
        );
        assert_eq!(
            bar_color_at(&output, 5, 0, 2),
            None,
            "na on every call: the default"
        );
        assert_eq!(bar_color_at(&output, 5, 0, 4), Some(rgba(0x0000_FFFF)));
    }

    #[test]
    fn a_scrolled_back_window_reads_the_colours_of_its_own_bars() {
        let mut output = empty();
        output.bar_colors.push(ColorOutput {
            ahead: Default::default(),
            id: 0,
            title: None,
            colors: vec![Some(0xFF00_00FF), None, None, None, Some(0x00FF_00FF)],
            offset: 0,
            show_last: None,
            editable: true,
        });
        // Three bars in view, the two newest off screen to the right: bars 0..3.
        assert_eq!(bar_color_at(&output, 3, 2, 0), Some(rgba(0xFF00_00FF)));
        // Showing the newest three: bars 2..5.
        assert_eq!(bar_color_at(&output, 3, 0, 2), Some(rgba(0x00FF_00FF)));
        let candles = candles(3);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let mut scrolled = layer(&output, &candles, &x, &y);
        scrolled.tail = 2;
        assert_eq!(scrolled.bar_color(0), Some(rgba(0xFF00_00FF)));
    }

    // MARK: Tooltips

    /// Runs `f` on a headless egui frame and returns what it gave back.
    fn with_painter<T>(f: impl FnOnce(&Painter) -> T) -> T {
        let ctx = egui::Context::default();
        let mut f = Some(f);
        let mut result = None;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            if let Some(f) = f.take() {
                result = Some(f(ui.painter()));
            }
        });
        output.textures_delta.clear();
        result.expect("the frame ran")
    }

    fn tip_label(x: i64, price: f64, text: &str, tooltip: Option<&str>) -> LabelOutput {
        LabelOutput {
            id: x as usize,
            x,
            y: price,
            text: text.into(),
            color: Some(0xFF00_00FF),
            text_color: 0xFFFF_FFFF,
            style: LabelStyle::LabelDown,
            size: Size::Normal,
            font_family: FontFamily::Default,
            tooltip: tooltip.map(str::to_owned),
            text_align: TextAlign::Center,
            yloc: YLocation::Price,
            time_anchored: false,
            force_overlay: false,
        }
    }

    fn tip_cell(column: usize, text: &str, tooltip: Option<&str>) -> TableCell {
        TableCell {
            column,
            row: 0,
            text: text.into(),
            text_color: 0xFFFF_FFFF,
            background_color: None,
            text_size: Size::Normal,
            text_font_family: FontFamily::Default,
            column_span: 1,
            row_span: 1,
            text_horizontal_align: TextAlign::Center,
            text_vertical_align: TextAlign::Center,
            width: 0.0,
            height: 0.0,
            tooltip: tooltip.map(str::to_owned),
        }
    }

    fn tip_table(cells: Vec<TableCell>) -> TableOutput {
        TableOutput {
            id: 0,
            position: TablePosition::TopRight,
            columns: 2,
            rows: 1,
            background_color: None,
            border_color: None,
            border_width: 0,
            frame_color: None,
            frame_width: 0,
            cells,
            force_overlay: false,
        }
    }

    #[test]
    fn hover_targets_are_the_labels_and_cells_that_have_a_tooltip() {
        let candles = candles(5);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let mut output = empty();
        output
            .labels
            .push(tip_label(2, 150.0, "a", Some("first\nsecond")));
        output.labels.push(tip_label(3, 150.0, "b", None));
        output.labels.push(tip_label(4, 150.0, "c", Some("")));
        // Below the plot (y of 150 is 50; y of 50 is 150, past its bottom of 100).
        output
            .labels
            .push(tip_label(1, 50.0, "d", Some("off screen")));
        output.tables.push(tip_table(vec![
            tip_cell(0, "x", None),
            tip_cell(1, "y", Some("cell tip")),
        ]));
        let layer = layer(&output, &candles, &x, &y);
        assert!(layer.has_tooltips());
        let (targets, placed) = with_painter(|painter| {
            let placed: Vec<Rect> = layer
                .table_placements(painter)
                .iter()
                .map(|(table, layout, origin)| layout.rect_of(&table.cells[1], *origin))
                .collect();
            (layer.hover_targets(painter), placed)
        });
        let texts: Vec<&str> = targets.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(texts, ["first\nsecond", "cell tip"], "in drawing order");
        assert_eq!(
            targets[1].rect, placed[0],
            "a cell's target is the cell drawn"
        );
        assert!(targets[0].rect.contains(Pos2::new(x_of(2), 50.0 - 12.0)));
        assert!(layer.plot.contains_rect(targets[0].rect));
    }

    #[test]
    fn nothing_without_a_tooltip_is_measured() {
        let candles = candles(5);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let mut output = empty();
        output.labels.push(tip_label(2, 150.0, "a", None));
        output.tables.push(tip_table(vec![tip_cell(0, "x", None)]));
        let layer = layer(&output, &candles, &x, &y);
        assert!(!layer.has_tooltips());
        assert!(with_painter(|painter| layer.hover_targets(painter)).is_empty());
    }

    #[test]
    fn the_pointer_finds_the_target_drawn_on_top() {
        let tip = |min: (f32, f32), max: (f32, f32), text: &str| HoverTarget {
            rect: Rect::from_min_max(Pos2::new(min.0, min.1), Pos2::new(max.0, max.1)),
            text: text.into(),
        };
        let targets = [
            tip((0.0, 0.0), (50.0, 50.0), "label"),
            tip((40.0, 40.0), (90.0, 90.0), "cell"),
        ];
        let at = |x: f32, y: f32| target_at(&targets, Pos2::new(x, y)).map(|t| t.text.as_str());
        assert_eq!(at(10.0, 10.0), Some("label"));
        assert_eq!(at(45.0, 45.0), Some("cell"), "the later one is on top");
        assert_eq!(at(80.0, 80.0), Some("cell"));
        assert_eq!(at(95.0, 95.0), None);
    }

    #[test]
    fn a_table_of_an_earlier_script_is_hovered_over_a_label_of_a_later_one() {
        let candles = candles(5);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        // Script A has the table, script B a label that sits on its cell.
        let mut a = empty();
        a.tables.push(tip_table(vec![
            tip_cell(0, "x", None),
            tip_cell(1, "y", Some("cell of A")),
        ]));
        let a_layer = layer(&a, &candles, &x, &y);
        let cell = with_painter(|painter| a_layer.table_targets(painter))[0].rect;
        let mut b = empty();
        let mut label = tip_label(9, 200.0 - cell.center().y as f64, "L", Some("label of B"));
        label.style = LabelStyle::LabelCenter;
        b.labels.push(label);
        // The cell's centre, under the bubble of the label at the last bar.
        let over = cell.center();
        assert!(
            (over.x - x_of(9)).abs() < 12.0,
            "the label is over the cell: {cell:?}"
        );
        let hovered = |layers: &[&PineLayer]| {
            with_painter(|painter| {
                target_at(&hover_targets_in_order(layers, painter), over).map(|t| t.text.clone())
            })
        };
        let (a_layer, b_layer) = (layer(&a, &candles, &x, &y), layer(&b, &candles, &x, &y));
        // The frame paints every label, then every table: A's table is on top of B's label.
        assert_eq!(hovered(&[&a_layer, &b_layer]).as_deref(), Some("cell of A"));
        assert_eq!(
            hovered(&[&b_layer, &a_layer]).as_deref(),
            Some("cell of A"),
            "whichever order the scripts are in"
        );
        // Between labels, the one painted later is on top.
        let mut c = empty();
        let mut under = tip_label(9, 200.0 - cell.center().y as f64, "U", Some("label under"));
        under.style = LabelStyle::LabelCenter;
        c.labels.push(under);
        let c_layer = layer(&c, &candles, &x, &y);
        assert_eq!(
            hovered(&[&c_layer, &b_layer]).as_deref(),
            Some("label of B")
        );
        assert_eq!(
            hovered(&[&b_layer, &c_layer]).as_deref(),
            Some("label under")
        );
    }

    #[test]
    fn the_pointer_of_a_filled_bubble_is_hovered_and_an_unfilled_one_has_none() {
        let candles = candles(5);
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        let mut output = empty();
        output.labels.push(tip_label(2, 150.0, "a", Some("tip")));
        let down = layer(&output, &candles, &x, &y);
        let anchor = Pos2::new(x_of(2), y_of(150.0));
        let near_the_tip = anchor + Vec2::new(0.0, -1.0);
        let on_the_stem = |layer: &PineLayer| {
            with_painter(|painter| target_at(&layer.hover_targets(painter), near_the_tip).is_some())
        };
        assert!(
            on_the_stem(&down),
            "the stem just above the anchor is part of the label"
        );
        // No fill: only the text is drawn, so only the text is hovered.
        output.labels[0].color = None;
        let text_only = layer(&output, &candles, &x, &y);
        assert!(!on_the_stem(&text_only));
        let body = with_painter(|painter| text_only.hover_targets(painter))[0].rect;
        assert!(
            body.max.y < anchor.y - 1.0,
            "the body ends above the pointer: {body:?}"
        );
    }
    #[test]
    fn screen_labels_place_text_in_pixels_from_the_plot_corners() {
        let mut output = empty();
        output.screen_labels = vec![
            ScreenLabelOutput {
                id: 0,
                text: "top left".into(),
                corner: ScreenCorner::LeftUpper,
                x: 10.0,
                y: 20.0,
                anchor_x: 0.0,
                anchor_y: 0.0,
                text_color: 0xFFFF_FFFF,
                size: Size::Normal,
                font_family: FontFamily::Default,
                tooltip: Some("tip".into()),
                force_overlay: true,
            },
            ScreenLabelOutput {
                id: 1,
                text: "bottom right".into(),
                corner: ScreenCorner::RightLower,
                x: 12.0,
                y: 14.0,
                anchor_x: 1.0,
                anchor_y: 1.0,
                text_color: 0xFFFF_FFFF,
                size: Size::Normal,
                font_family: FontFamily::Default,
                tooltip: None,
                force_overlay: true,
            },
        ];
        let candles = candles(5);
        let ctx = egui::Context::default();
        let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
            let (x, y) = (|i| i as f32 * 20.0 + 10.0, |p| (200.0 - p) as f32);
            let layer = layer(&output, &candles, &x, &y);
            let first = layer.screen_label_rect(ui.painter(), &output.screen_labels[0]);
            let second = layer.screen_label_rect(ui.painter(), &output.screen_labels[1]);
            assert!((first.min.x - 10.0).abs() < 0.01, "{first:?}");
            assert!(
                (first.min.y - SCREEN_LABEL_HEADER).abs() < 0.01,
                "{first:?}"
            );
            assert!((second.max.x - 188.0).abs() < 0.01, "{second:?}");
            assert!((second.max.y - 86.0).abs() < 0.01, "{second:?}");
            layer.draw_screen_labels(ui.painter());
        });
        frame.textures_delta.clear();
        assert!(!frame.shapes.is_empty(), "screen labels draw text");
        let targets = {
            let mut target_count = 0;
            let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
                let (x, y) = (|i| i as f32 * 20.0 + 10.0, |p| (200.0 - p) as f32);
                let layer = layer(&output, &candles, &x, &y);
                target_count = layer.label_targets(ui.painter()).len();
            });
            frame.textures_delta.clear();
            target_count
        };
        assert_eq!(targets, 1);
    }

    #[test]
    fn what_offset_pushes_past_the_last_bar_is_drawn_there() {
        use degenview_pine::compiler::program::SymbolInfo;
        use degenview_pine::compiler::{self, NoLibraries};
        use degenview_pine::runtime::session::Session;
        use degenview_pine::syntax::token::Limits;
        let source = "//@version=6\nindicator(\"A\", overlay = true)\n\
             a = plot(close, offset = 3)\nb = plot(close + 5, offset = 3)\n\
             fill(a, b, color.blue)\nfill(a, b, color.red, fillgaps = true)\n\
             plotshape(true, offset = 3, location = location.abovebar)\n\
             plotshape(true, offset = 3, location = location.belowbar, style = shape.labelup, text = \"x\")\n\
             plotchar(true, offset = 3, location = location.absolute)\n\
             plotarrow(close - open + 1, offset = 3)\nbgcolor(color.green, offset = 3)";
        let program = compiler::compile(source, Limits::default(), &NoLibraries);
        assert!(program.is_valid(), "{:?}", program.diagnostics);
        let klines = candles(5);
        let mut session = Session::new(
            program,
            std::collections::HashMap::new(),
            Limits::default(),
            None,
            SymbolInfo::default(),
            None,
            None,
        );
        session.evaluate(&klines).expect("runs");
        let output = session.output();
        let (x, y) = (x_of as fn(i64) -> f32, y_of as fn(f64) -> f32);
        type Paint = fn(&PineLayer, &Painter);
        let layers: [(&str, Paint); 5] = [
            ("plots", |layer, painter| layer.draw_plots(painter)),
            ("fills", |layer, painter| layer.draw_fills(painter)),
            ("markers", |layer, painter| layer.draw_markers(painter)),
            ("arrows", |layer, painter| layer.draw_arrows(painter)),
            ("bgcolor", |layer, painter| layer.draw_background(painter)),
        ];
        // The rightmost point anything of a layer reaches; the last candle sits at `x_of(4)`.
        let reach = |output: &VisualOutput, paint: Paint, tail: usize| {
            let layer = PineLayer {
                tail,
                plot: Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(400.0, 200.0)),
                ..self::layer(output, &klines, &x, &y)
            };
            shapes_of(|painter| paint(&layer, painter))
                .iter()
                .map(|shape| shape.visual_bounding_rect().max.x)
                .fold(0.0, f32::max)
        };
        for (name, paint) in layers {
            let at_rest = reach(&output, paint, 0);
            assert!(at_rest > x_of(6), "{name} stops at {at_rest}");
            // Scrolled back, the slots after the last candle shown are later bars.
            let back = reach(&output, paint, 4);
            assert!(back < x_of(6), "{name} reaches {back} when scrolled back");
        }
    }
}
