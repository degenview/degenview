//! Paints the chart canvas: resolves a chart's [`ChartCanvas`] against the app theme once per
//! frame ([`CanvasStyle`]) and draws the background, grid, separators, crosshair lines,
//! watermark and scale lines from it. The one place a canvas colour is decided, so no painter
//! module resolves a theme colour of its own.
//!
//! Everything here is presentation: it reads no market data and holds no state, so a change of
//! canvas repaints without reaching the constructed bars, the indicators or Pine. The one exception
//! is a script that reads the background ([`Fill::script_theme`]): another one runs it again.

use crate::model::ChartCanvas;
use crate::model::app_theme::AppColor;
use crate::model::chart::canvas::{
    BackgroundMode, ButtonVisibility, LineAppearance, PriceMarkStyle,
};
use crate::model::chart::kind::{LineDash, Rgba};
use crate::model::editor_theme::{Rgba as AppRgba, contrast::contrast_ratio};
use crate::ui::theme;
use degenview_pine::compiler::program::ChartTheme;
use eframe::egui::{Color32, FontId, Mesh, Painter, Pos2, Rangef, Rect, Shape, Stroke};

/// How the chart's backdrop is filled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fill {
    Solid(Color32),
    /// Vertical, `top` to `bottom`.
    Gradient {
        top: Color32,
        bottom: Color32,
    },
}

impl Fill {
    /// The one colour that stands for the whole backdrop on `surface`, what the chart lies on: a
    /// gradient's is its middle, and a translucent colour is what it makes of the surface.
    pub fn middle(self, surface: Color32) -> Color32 {
        self.at(surface, 0.5)
    }

    /// The colour the backdrop on `surface` shows `down` of the way from its top (0) to its
    /// bottom (1).
    fn at(self, surface: Color32, down: f32) -> Color32 {
        mix(
            surface.blend(self.head()),
            surface.blend(self.foot()),
            down.clamp(0.0, 1.0),
        )
    }

    /// What `chart.bg_color` and `chart.fg_color` give a script on this backdrop, as TradingView
    /// has them: the background, a gradient's middle, and the text that reads best on it.
    pub fn script_theme(self, surface: Color32) -> ChartTheme {
        let background = self.middle(surface);
        let packed = u32::from_be_bytes(background.to_array());
        let contrast = |theme: &ChartTheme| {
            let [r, g, b, a] = theme.foreground.to_be_bytes();
            contrast_ratio(
                AppRgba::new(r, g, b, a),
                AppRgba::new(background.r(), background.g(), background.b(), u8::MAX),
            )
        };
        let light = contrast(&ChartTheme::LIGHT) > contrast(&ChartTheme::DARK);
        let foreground = if light {
            ChartTheme::LIGHT.foreground
        } else {
            ChartTheme::DARK.foreground
        };
        ChartTheme {
            foreground,
            background: packed,
        }
    }

    /// The colour at the foot of the plot.
    pub fn head(self) -> Color32 {
        match self {
            Self::Solid(color) => color,
            Self::Gradient { top, .. } => top,
        }
    }

    pub fn foot(self) -> Color32 {
        match self {
            Self::Solid(color) => color,
            Self::Gradient { bottom, .. } => bottom,
        }
    }
}

/// The backdrop where it is painted, for a mark that has to match what lies under it.
#[derive(Clone, Copy, Debug)]
pub struct Backdrop {
    fill: Fill,
    surface: Color32,
    /// The heights a gradient runs between: the chart's top and bottom.
    span: Rangef,
}

impl Backdrop {
    pub fn new(fill: Fill, surface: Color32, span: Rangef) -> Self {
        Self {
            fill,
            surface,
            span,
        }
    }

    /// One colour from top to bottom.
    pub fn flat(color: Color32) -> Self {
        Self::new(Fill::Solid(color), color, Rangef::new(0.0, 0.0))
    }

    /// The colour under a mark at height `y`.
    pub fn at(self, y: f32) -> Color32 {
        let down = if self.span.span() > 0.0 {
            (y - self.span.min) / self.span.span()
        } else {
            0.0
        };
        self.fill.at(self.surface, down)
    }
}

/// One kind of line, resolved: its stroke and how it is broken up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineStyle {
    pub stroke: Stroke,
    pub dash: LineDash,
}

/// A chart's canvas against the active theme. Cheap to build (a handful of colours), so it is
/// made each frame rather than cached: a theme switch is picked up at once, and an explicit
/// colour is never replaced by a theme one.
#[derive(Clone, Copy, Debug)]
pub struct CanvasStyle {
    pub fill: Fill,
    /// `None` when the line is switched off.
    pub vertical_grid: Option<LineStyle>,
    pub horizontal_grid: Option<LineStyle>,
    pub separator: Option<LineStyle>,
    pub crosshair: LineStyle,
    pub watermark: Color32,
    /// Whether the DegenView mark stands in the corner of the lowest pane.
    pub brand_mark: bool,
    pub text_color: Color32,
    /// The price axis' size in points; the time axis reads one smaller.
    pub price_size: f32,
    pub time_size: f32,
    /// The lines beside the scales: see-through, so not drawn, unless the chart or the theme has a
    /// colour for them.
    pub scale_line: Color32,
    /// The faint line between two parts of the chart, or two charts of one picture, where no colour
    /// was picked: the same step off the backdrop whether that is the theme's or the chart's own.
    pub hairline: Color32,
    pub navigation: ButtonVisibility,
    pub pane_buttons: ButtonVisibility,
    /// Whether the crosshair carries its box of values.
    pub ohlc_readout: bool,
    /// Whether the last price's tag carries the time the forming bar has left.
    pub bar_countdown: bool,
    /// Whether the last price has its tag on the axis and its line across the plot.
    pub last_price_label: bool,
    pub last_price_line: bool,
    pub last_price_style: PriceMarkStyle,
    /// The same for the highest and lowest prices in view.
    pub high_low_label: bool,
    pub high_low_line: bool,
    pub high_low_style: PriceMarkStyle,
}

/// What a picture of the chart changes in its canvas without touching the chart's settings.
/// `Default` changes nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Restyle {
    /// Draw neither grid.
    pub hide_grid: bool,
    pub hide_watermark: bool,
    /// Leave out the DegenView mark in the pane's corner (a picture that carries its own).
    pub hide_brand_mark: bool,
    /// How much larger the axis text is drawn (the axes grow with it); `1.0` is the settings'.
    pub text_scale: f32,
}

impl Default for Restyle {
    fn default() -> Self {
        Self {
            hide_grid: false,
            hide_watermark: false,
            hide_brand_mark: false,
            text_scale: 1.0,
        }
    }
}

/// An `Rgba` as the straight-alpha colour egui paints.
pub fn rgba(color: Rgba) -> Color32 {
    Color32::from_rgba_unmultiplied(color[0], color[1], color[2], color[3])
}

fn line(appearance: &LineAppearance, theme_color: Color32) -> Option<LineStyle> {
    appearance.visible.then(|| LineStyle {
        stroke: Stroke::new(
            f32::from(appearance.width),
            appearance.color.map_or(theme_color, rgba),
        ),
        dash: appearance.dash,
    })
}

/// A one-point solid line in `color`.
pub fn solid(color: Color32) -> LineStyle {
    LineStyle {
        stroke: Stroke::new(1.0, color),
        dash: LineDash::Solid,
    }
}

/// `a` moved `t` of the way to `b`.
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let channel = |from: u8, to: u8| {
        (f32::from(from) + (f32::from(to) - f32::from(from)) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color32::from_rgb(
        channel(a.r(), b.r()),
        channel(a.g(), b.g()),
        channel(a.b(), b.b()),
    )
}

/// How far a [`CanvasStyle::hairline`] stands out from the backdrop, on the way to the ink that
/// reads on it.
const HAIRLINE: f32 = 0.18;

/// The theme colours a canvas leaves to the theme.
#[derive(Clone, Copy, Debug)]
pub struct ThemeColors {
    pub surface: Color32,
    pub grid: Color32,
    pub text: Color32,
    pub scale_line: Color32,
    pub watermark: Color32,
    pub crosshair: Color32,
    /// What the bottom of a gradient background leans towards.
    pub gradient: Color32,
    /// How far the default gradient's bottom leans towards the accent.
    pub gradient_tint: f32,
}

impl ThemeColors {
    pub fn current() -> Self {
        Self {
            surface: theme::chart_surface(),
            grid: theme::color(AppColor::ChartGrid),
            text: theme::color(AppColor::ChartText),
            scale_line: theme::color(AppColor::ChartScaleLine),
            watermark: theme::color(AppColor::ChartWatermark),
            crosshair: theme::color(AppColor::ChartCrosshair),
            gradient: theme::color(AppColor::ChartGradient),
            gradient_tint: theme::pick_value(0.16, 0.10),
        }
    }
}

impl CanvasStyle {
    pub fn resolve(canvas: &ChartCanvas) -> Self {
        Self::resolve_with(canvas, ThemeColors::current())
    }

    pub fn resolve_with(canvas: &ChartCanvas, colors: ThemeColors) -> Self {
        let background = &canvas.background;
        let surface = colors.surface;
        let fill = match background.mode {
            BackgroundMode::Solid => Fill::Solid(background.solid.map_or(surface, rgba)),
            BackgroundMode::Gradient => Fill::Gradient {
                top: background.top.map_or(surface, rgba),
                // The surface leaning towards the theme's gradient colour: a visible but quiet gradient.
                bottom: background
                    .bottom
                    .map_or_else(|| mix(surface, colors.gradient, colors.gradient_tint), rgba),
            },
        };
        let grid = colors.grid;
        let behind = fill.middle(surface);
        let hairline = mix(behind, theme::text_on(behind), HAIRLINE);
        let size = canvas.scales.text_size;
        Self {
            fill,
            vertical_grid: line(&canvas.vertical_grid, grid.gamma_multiply(0.65)),
            horizontal_grid: line(&canvas.horizontal_grid, grid),
            separator: line(&canvas.pane_separator, hairline),
            crosshair: line(
                &LineAppearance {
                    visible: true,
                    ..canvas.crosshair
                },
                colors.crosshair,
            )
            .expect("a crosshair is always drawn"),
            watermark: canvas.watermark.color.map_or(colors.watermark, rgba),
            brand_mark: true,
            text_color: canvas.scales.text_color.map_or(colors.text, rgba),
            price_size: size.points(),
            time_size: size.time_points(),
            scale_line: canvas.scales.line_color.map_or(colors.scale_line, rgba),
            hairline,
            navigation: canvas.buttons.navigation,
            pane_buttons: canvas.buttons.pane,
            ohlc_readout: canvas.ohlc_readout,
            bar_countdown: canvas.bar_countdown,
            last_price_label: canvas.last_price_label,
            last_price_line: canvas.last_price_line,
            last_price_style: canvas.last_price_style,
            high_low_label: canvas.high_low_label,
            high_low_line: canvas.high_low_line,
            high_low_style: canvas.high_low_style,
        }
    }

    /// This canvas with `restyle` applied.
    pub fn restyled(mut self, restyle: Restyle) -> Self {
        if restyle.hide_grid {
            self.vertical_grid = None;
            self.horizontal_grid = None;
        }
        if restyle.hide_watermark {
            self.watermark = Color32::TRANSPARENT;
        }
        if restyle.hide_brand_mark {
            self.brand_mark = false;
        }
        if restyle.text_scale.is_finite() && restyle.text_scale > 0.0 {
            self.price_size *= restyle.text_scale;
            self.time_size *= restyle.text_scale;
        }
        self
    }

    /// The price axis, the tags on it and the countdown: the app's own font.
    pub fn price_font(&self) -> FontId {
        FontId::proportional(self.price_size)
    }

    /// How far the countdown's row is from the price's: the distance between their centres, 12
    /// points at the default size. TradingView sets both in one size, a line apart.
    pub fn countdown_pitch(&self) -> f32 {
        (self.price_size * 1.2).round()
    }

    /// The time axis and the tags on it: the app's own font.
    pub fn time_font(&self) -> FontId {
        FontId::proportional(self.time_size)
    }

    /// Half the height of a price tag on the axis: the label with a margin, 9 points at the
    /// default size.
    pub fn tag_half_height(&self) -> f32 {
        (self.price_size + 8.0) / 2.0
    }

    /// The time axis: the label with room around it, 24 points at the default size.
    pub fn time_axis_height(&self) -> f32 {
        (self.time_size * 2.0 + 6.0).max(24.0)
    }

    /// The least the price axis is wide, before the labels it holds ask for more.
    pub fn min_axis_width(&self, base: f32) -> f32 {
        base * (self.price_size / 10.0).max(1.0)
    }

    /// The least distance between two price labels, which the horizontal grid and the price axis
    /// share: two and a half font sizes, as TradingView keeps them.
    pub fn price_label_gap(&self) -> f32 {
        degenview_chart_core::axis::price::min_gap(self.price_size)
    }
}

// MARK: Geometry helpers

/// `coordinate` moved to the pixel centre a `width`-point line needs to stay one crisp,
/// full-intensity row or column of pixels at `pixels_per_point`.
pub fn crisp(coordinate: f32, width: f32, pixels_per_point: f32) -> f32 {
    let scale = pixels_per_point.max(0.5);
    let pixels = coordinate * scale;
    let thick = (width * scale).round().max(1.0);
    let snapped = if thick as u32 % 2 == 1 {
        pixels.floor() + 0.5
    } else {
        pixels.round()
    };
    snapped / scale
}

/// The dash and gap of a style in points, `None` for a solid line. Lengths are logical points,
/// so a line looks the same on every display.
pub fn dash_pattern(dash: LineDash, width: f32) -> Option<(f32, f32)> {
    match dash {
        LineDash::Solid => None,
        LineDash::Dashed => Some((6.0 + width, 4.0)),
        LineDash::Dotted => Some((width.max(1.0), 2.0 + width)),
    }
}

/// `path` broken into dashes, as far as `clip` shows them. Each one is a path of its own, not
/// egui's `LineSegment`: egui snaps a level or upright segment to pixel centres after pulling its
/// ends in, which shrinks a dash of one physical pixel (a dot on a 1× display) to nothing.
///
/// Only what lies within a dash and a gap of `clip` is broken up. A line may run far from the
/// plot (a script's line at a price the scale does not fit, see "Scale price chart only"), and
/// dashing its whole length would make a shape for every dash of it: millions, and gigabytes.
/// Each piece is started on a whole period of the pattern, so the dashes that are shown are the
/// ones the unclipped line would have, and panning does not move them.
pub fn dashed(
    path: &[Pos2],
    clip: Rect,
    stroke: Stroke,
    dash: f32,
    gap: f32,
) -> impl Iterator<Item = Shape> {
    dashed_from(path, clip, stroke, dash, gap, 0.0)
}

/// [`dashed`] for a path that carries on a line `phase` points long already, so one line drawn as
/// several paths (a colour each) keeps one run of dashes.
pub fn dashed_from(
    path: &[Pos2],
    clip: Rect,
    stroke: Stroke,
    dash: f32,
    gap: f32,
    phase: f32,
) -> impl Iterator<Item = Shape> {
    let period = dash + gap;
    let region = clip.expand(stroke.width + period);
    let mut shapes = Vec::new();
    if path.len() >= 2
        && period > 0.0
        && path.iter().all(|point| point.is_finite())
        && region.is_finite()
    {
        let mut along = Vec::with_capacity(path.len());
        // Distances along the whole line, of which this path starts within the first period.
        let start = phase.rem_euclid(period);
        along.push(start);
        for pair in path.windows(2) {
            along.push(along[along.len() - 1] + (pair[1] - pair[0]).length());
        }
        for (from, to) in shown_runs(path, &along, region) {
            // From the start of the pattern period the run begins in, so its dashes are the line's.
            let mut at = (from / period).floor() * period;
            while at < to {
                let (on, off) = (at.max(start), (at + dash).min(to));
                if off > on {
                    shapes.push(Shape::line(path_between(path, &along, on, off), stroke));
                }
                at += period;
            }
        }
    }
    shapes.into_iter()
}

/// The stretches of `path`, as distances along it, that lie within `region`. `along` holds the
/// distance of each vertex.
fn shown_runs(path: &[Pos2], along: &[f32], region: Rect) -> Vec<(f32, f32)> {
    let mut runs: Vec<(f32, f32)> = Vec::new();
    // Whether the last stretch ran to the end of its segment, so the next one can join it.
    let mut open = false;
    for (index, pair) in path.windows(2).enumerate() {
        let Some((enter, leave)) = clip_segment(pair[0], pair[1], region) else {
            open = false;
            continue;
        };
        let length = along[index + 1] - along[index];
        let (start, end) = (along[index] + enter * length, along[index] + leave * length);
        match runs.last_mut() {
            Some(last) if open && enter == 0.0 => last.1 = end,
            _ => runs.push((start, end)),
        }
        open = leave == 1.0;
    }
    runs
}

/// The share of `from → to`, from `enter` to `leave` (each 0 to 1), that is inside `rect`
/// (Liang–Barsky), or `None` when none of it is.
fn clip_segment(from: Pos2, to: Pos2, rect: Rect) -> Option<(f32, f32)> {
    let (mut enter, mut leave) = (0.0_f32, 1.0_f32);
    let delta = to - from;
    for (direction, distance) in [
        (-delta.x, from.x - rect.min.x),
        (delta.x, rect.max.x - from.x),
        (-delta.y, from.y - rect.min.y),
        (delta.y, rect.max.y - from.y),
    ] {
        if direction == 0.0 {
            if distance < 0.0 {
                return None;
            }
            continue;
        }
        let share = distance / direction;
        if direction < 0.0 {
            enter = enter.max(share);
        } else {
            leave = leave.min(share);
        }
        if enter > leave {
            return None;
        }
    }
    Some((enter, leave))
}

/// The part of `path` between the distances `from` and `to` along it.
fn path_between(path: &[Pos2], along: &[f32], from: f32, to: f32) -> Vec<Pos2> {
    let at = |distance: f32| {
        let index = along
            .partition_point(|&reached| reached <= distance)
            .clamp(1, path.len() - 1);
        let span = along[index] - along[index - 1];
        if span <= 0.0 {
            path[index]
        } else {
            let share = ((distance - along[index - 1]) / span).clamp(0.0, 1.0);
            path[index - 1] + (path[index] - path[index - 1]) * share
        }
    };
    let mut piece = vec![at(from)];
    piece.extend(
        path.iter()
            .zip(along)
            .filter(|&(_, &reached)| reached > from && reached < to)
            .map(|(point, _)| *point),
    );
    piece.push(at(to));
    piece
}

/// Draws `from → to` in `style`: nothing for a see-through one.
pub fn stroke_segment(painter: &Painter, from: Pos2, to: Pos2, style: LineStyle) {
    if style.stroke.is_empty() || !(from.is_finite() && to.is_finite()) {
        return;
    }
    match dash_pattern(style.dash, style.stroke.width) {
        None => {
            painter.line_segment([from, to], style.stroke);
        }
        Some((dash, gap)) => {
            painter.extend(dashed(
                &[from, to],
                painter.clip_rect(),
                style.stroke,
                dash,
                gap,
            ));
        }
    }
}

/// A horizontal line across `x_range` at `y`, pixel-aligned.
pub fn horizontal(painter: &Painter, x_range: (f32, f32), y: f32, style: LineStyle) {
    let y = crisp(y, style.stroke.width, painter.ctx().pixels_per_point());
    stroke_segment(
        painter,
        Pos2::new(x_range.0, y),
        Pos2::new(x_range.1, y),
        style,
    );
}

/// A vertical line down `y_range` at `x`, pixel-aligned.
pub fn vertical(painter: &Painter, x: f32, y_range: (f32, f32), style: LineStyle) {
    let x = crisp(x, style.stroke.width, painter.ctx().pixels_per_point());
    stroke_segment(
        painter,
        Pos2::new(x, y_range.0),
        Pos2::new(x, y_range.1),
        style,
    );
}

// MARK: Painters

/// Fills `rect` with the chart's backdrop. A gradient is one four-vertex mesh the GPU
/// interpolates, so it costs the same at any size, has no texture to recreate and follows every
/// resize and display scale exactly.
pub fn paint_background(painter: &Painter, rect: Rect, fill: Fill) {
    if !(rect.is_finite() && rect.width() > 0.0 && rect.height() > 0.0) {
        return;
    }
    match fill {
        Fill::Solid(color) => {
            painter.rect_filled(rect, 0.0, color);
        }
        Fill::Gradient { top, bottom } => {
            let mut mesh = Mesh::default();
            mesh.colored_vertex(rect.left_top(), top);
            mesh.colored_vertex(rect.right_top(), top);
            mesh.colored_vertex(rect.right_bottom(), bottom);
            mesh.colored_vertex(rect.left_bottom(), bottom);
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            painter.add(Shape::mesh(mesh));
        }
    }
}

/// The lines that bound the scales: the price axis' left edge, down to `bottom`, and the time
/// axis' top edge, out to `right`.
pub fn paint_scale_lines(painter: &Painter, plot: Rect, right: f32, bottom: f32, color: Color32) {
    let style = solid(color);
    vertical(painter, plot.right(), (plot.top(), bottom), style);
    horizontal(painter, (plot.left(), right), plot.bottom(), style);
}

/// The most space a watermark may take of the plot, as a share of its width and height.
const WATERMARK_WIDTH_SHARE: f32 = 0.7;
const WATERMARK_HEIGHT_SHARE: f32 = 0.24;
/// A watermark smaller than this reads as noise: it is left out.
const WATERMARK_MIN_SIZE: f32 = 16.0;
const WATERMARK_MAX_SIZE: f32 = 72.0;

/// The font size of a watermark title that is `width_at_max × height_at_max` points at the
/// largest size, fitted into a `plot_width × plot_height` plot; `None` when it would not be
/// legible.
pub fn watermark_size(
    plot_width: f32,
    plot_height: f32,
    width_at_max: f32,
    height_at_max: f32,
) -> Option<f32> {
    if ![plot_width, plot_height, width_at_max, height_at_max]
        .iter()
        .all(|value| value.is_finite() && *value > 0.0)
    {
        return None;
    }
    let fit = (plot_width * WATERMARK_WIDTH_SHARE / width_at_max)
        .min(plot_height * WATERMARK_HEIGHT_SHARE / height_at_max)
        .min(1.0);
    let size = WATERMARK_MAX_SIZE * fit;
    (size >= WATERMARK_MIN_SIZE).then_some(size)
}

/// A faint title and subtitle centred in `plot`, behind everything the chart draws.
pub fn paint_watermark(painter: &Painter, plot: Rect, title: &str, subtitle: &str, color: Color32) {
    if color.a() == 0 || title.is_empty() {
        return;
    }
    let reference = painter.layout_no_wrap(
        title.to_owned(),
        FontId::proportional(WATERMARK_MAX_SIZE),
        color,
    );
    let Some(size) = watermark_size(
        plot.width(),
        plot.height(),
        reference.size().x,
        reference.size().y,
    ) else {
        return;
    };
    let title = painter.layout_no_wrap(title.to_owned(), FontId::proportional(size), color);
    let subtitle = (!subtitle.is_empty()).then(|| {
        painter.layout_no_wrap(
            subtitle.to_owned(),
            FontId::proportional((size * 0.38).max(11.0)),
            color,
        )
    });
    let gap = size * 0.08;
    let block = title.size().y + subtitle.as_ref().map_or(0.0, |text| gap + text.size().y);
    let top = plot.center().y - block / 2.0;
    let title_pos = Pos2::new(plot.center().x - title.size().x / 2.0, top);
    let below = title.size().y + gap;
    painter.galley(title_pos, title, color);
    if let Some(subtitle) = subtitle {
        let at = Pos2::new(plot.center().x - subtitle.size().x / 2.0, top + below);
        painter.galley(at, subtitle, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use eframe::egui::{self, Vec2};

    fn ctx_with<R>(run: impl FnOnce(&Painter) -> R) -> (R, Vec<egui::epaint::ClippedShape>) {
        let ctx = egui::Context::default();
        let mut result = None;
        let mut run = Some(run);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter().clone();
            if let Some(run) = run.take() {
                result = Some(run(&painter));
            }
        });
        output.textures_delta.clear();
        (result.expect("ran"), std::mem::take(&mut output.shapes))
    }

    fn dark() -> ThemeColors {
        ThemeColors {
            surface: Color32::from_rgb(20, 26, 28),
            grid: Color32::from_rgb(36, 44, 48),
            text: Color32::from_rgb(152, 152, 157),
            scale_line: Color32::from_rgb(44, 53, 57),
            watermark: Color32::from_white_alpha(22),
            crosshair: Color32::from_gray(135).gamma_multiply(0.6),
            gradient: theme::SYSTEM_ACCENT,
            gradient_tint: 0.16,
        }
    }

    fn light() -> ThemeColors {
        ThemeColors {
            surface: Color32::WHITE,
            grid: Color32::from_rgb(236, 237, 240),
            text: Color32::from_rgb(110, 110, 115),
            scale_line: Color32::from_rgb(208, 209, 213),
            watermark: Color32::from_black_alpha(22),
            crosshair: Color32::from_gray(135).gamma_multiply(0.6),
            gradient: theme::SYSTEM_ACCENT,
            gradient_tint: 0.10,
        }
    }

    #[test]
    fn the_default_canvas_resolves_to_the_theme() {
        for colors in [dark(), light()] {
            let style = CanvasStyle::resolve_with(&ChartCanvas::default(), colors);
            assert_eq!(style.fill, Fill::Solid(colors.surface));
            assert_eq!(style.horizontal_grid.expect("on").stroke.color, colors.grid);
            assert_eq!(
                style.vertical_grid.expect("on").stroke.color,
                colors.grid.gamma_multiply(0.65)
            );
            assert_eq!(style.text_color, colors.text);
            assert_eq!(style.scale_line, colors.scale_line);
            assert_eq!(style.watermark, colors.watermark);
            assert_eq!(style.price_size, 12.0);
            assert_eq!(style.time_size, 11.0);
            assert_eq!(style.crosshair.dash, LineDash::Dashed);
        }
    }

    #[test]
    fn explicit_colours_win_over_the_theme_and_survive_a_switch() {
        let mut canvas = ChartCanvas::default();
        canvas.background.solid = Some([10, 20, 30, 255]);
        canvas.horizontal_grid.color = Some([200, 0, 0, 80]);
        canvas.scales.text_color = Some([1, 2, 3, 255]);
        let before = CanvasStyle::resolve_with(&canvas, dark());
        let after = CanvasStyle::resolve_with(&canvas, light());
        for style in [before, after] {
            assert_eq!(style.fill, Fill::Solid(Color32::from_rgb(10, 20, 30)));
            assert_eq!(
                style.horizontal_grid.expect("on").stroke.color,
                Color32::from_rgba_unmultiplied(200, 0, 0, 80)
            );
            assert_eq!(style.text_color, Color32::from_rgb(1, 2, 3));
        }
        // The colours left to the theme did follow it.
        assert_ne!(before.scale_line, after.scale_line);
        assert_ne!(before.vertical_grid, after.vertical_grid);
    }

    #[test]
    fn a_gradient_resolves_both_stops_and_keeps_the_solid_colour_aside() {
        let mut canvas = ChartCanvas::default();
        canvas.background.mode = BackgroundMode::Gradient;
        canvas.background.solid = Some([9, 9, 9, 255]);
        canvas.background.top = Some([1, 1, 1, 255]);
        canvas.background.bottom = Some([2, 2, 2, 255]);
        let style = CanvasStyle::resolve(&canvas);
        assert_eq!(
            style.fill,
            Fill::Gradient {
                top: Color32::from_rgb(1, 1, 1),
                bottom: Color32::from_rgb(2, 2, 2)
            }
        );
        canvas.background.mode = BackgroundMode::Solid;
        assert_eq!(
            CanvasStyle::resolve(&canvas).fill,
            Fill::Solid(Color32::from_rgb(9, 9, 9))
        );
        // Unset stops default to the surface and a tint of it.
        canvas.background = crate::model::chart::canvas::BackgroundAppearance {
            mode: BackgroundMode::Gradient,
            ..Default::default()
        };
        let Fill::Gradient { top, bottom } = CanvasStyle::resolve(&canvas).fill else {
            panic!("a gradient");
        };
        assert_eq!(top, theme::chart_surface());
        assert_ne!(bottom, top);
    }

    #[test]
    fn a_script_reads_the_backdrop_and_the_text_that_reads_on_it() {
        let surface = Color32::from_rgb(20, 26, 28);
        let solid = |r, g, b| Fill::Solid(Color32::from_rgb(r, g, b)).script_theme(surface);
        // The colours a script had on TradingView's own backgrounds are the same.
        assert_eq!(solid(0x13, 0x17, 0x22), ChartTheme::DARK);
        assert_eq!(solid(0xff, 0xff, 0xff), ChartTheme::LIGHT);
        // Nord, and Solarized's light: any other background is itself.
        let nord = solid(0x2e, 0x34, 0x40);
        assert_eq!(nord.background, 0x2e34_40ff);
        assert_eq!(nord.foreground, ChartTheme::DARK.foreground);
        let solarized = solid(0xfd, 0xf6, 0xe3);
        assert_eq!(solarized.background, 0xfdf6_e3ff);
        assert_eq!(solarized.foreground, ChartTheme::LIGHT.foreground);
        // TradingView: "the middle point of the gradient is returned".
        let gradient = Fill::Gradient {
            top: Color32::from_rgb(0, 100, 200),
            bottom: Color32::from_rgb(100, 200, 0),
        };
        assert_eq!(gradient.script_theme(surface).background, 0x3296_64ff);
        // A see-through colour is what it shows on what lies under it, never see-through itself.
        assert_eq!(
            Fill::Solid(Color32::TRANSPARENT)
                .script_theme(surface)
                .background,
            0x141a_1cff
        );
        let half = Fill::Solid(rgba([255, 255, 255, 128])).script_theme(surface);
        assert_eq!(half.background & 0xff, 0xff);
        assert_eq!(half.foreground, ChartTheme::LIGHT.foreground);
    }

    #[test]
    fn a_switched_off_line_resolves_to_nothing_but_the_crosshair_stays() {
        let mut canvas = ChartCanvas::default();
        canvas.vertical_grid.visible = false;
        canvas.horizontal_grid.visible = false;
        canvas.pane_separator.visible = false;
        canvas.crosshair.visible = false;
        let style = CanvasStyle::resolve(&canvas);
        assert!(style.vertical_grid.is_none());
        assert!(style.horizontal_grid.is_none());
        assert!(style.separator.is_none());
        assert_eq!(style.crosshair.stroke.width, 1.0);
    }

    #[test]
    fn the_scale_size_grows_the_axis_geometry() {
        let mut canvas = ChartCanvas::default();
        let base = CanvasStyle::resolve(&canvas);
        assert_eq!(base.tag_half_height(), 10.0);
        assert_eq!(base.time_axis_height(), 28.0);
        assert!((base.min_axis_width(82.0) - 98.4).abs() < 1e-3);
        canvas.scales.text_size = crate::model::chart::canvas::ScaleTextSize::Pt18;
        let large = CanvasStyle::resolve(&canvas);
        assert!(large.tag_half_height() > base.tag_half_height());
        assert!(large.time_axis_height() > base.time_axis_height());
        assert!(large.min_axis_width(82.0) > base.min_axis_width(82.0));
        assert!(large.price_label_gap() > base.price_label_gap());
    }

    #[test]
    fn crisp_lines_land_on_pixel_centres_at_every_scale() {
        // One point is one pixel at 1×: the centre of the pixel.
        assert_eq!(crisp(10.2, 1.0, 1.0), 10.5);
        assert_eq!(crisp(10.9, 1.0, 1.0), 10.5);
        // At 2× a one-point line is two pixels wide: on a pixel boundary.
        assert_eq!(crisp(10.2, 1.0, 2.0), 10.0);
        assert_eq!(crisp(10.3, 1.0, 2.0), 10.5);
        // A three-pixel line wants a pixel centre again.
        assert_eq!(crisp(10.2, 3.0, 1.0), 10.5);
        assert!(crisp(0.0, 1.0, 0.0).is_finite());
    }

    #[test]
    fn dashes_are_logical_lengths_and_solid_has_none() {
        assert_eq!(dash_pattern(LineDash::Solid, 1.0), None);
        let (dash, gap) = dash_pattern(LineDash::Dashed, 1.0).expect("dashed");
        assert!(dash > gap && gap > 0.0);
        let (dot, space) = dash_pattern(LineDash::Dotted, 1.0).expect("dotted");
        assert!(dot <= 1.0 && space > dot);
        // A thicker dotted line keeps round dots.
        let (thick_dot, _) = dash_pattern(LineDash::Dotted, 3.0).expect("dotted");
        assert_eq!(thick_dot, 3.0);
    }

    #[test]
    fn a_gradient_is_one_mesh_covering_its_rectangle() {
        let rect = Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(300.0, 200.0));
        let top = Color32::from_rgb(10, 0, 0);
        let bottom = Color32::from_rgb(0, 0, 10);
        let (_, shapes) = ctx_with(|painter| {
            paint_background(painter, rect, Fill::Gradient { top, bottom });
        });
        let meshes: Vec<&Mesh> = shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                Shape::Mesh(mesh) => Some(&**mesh),
                _ => None,
            })
            .collect();
        assert_eq!(meshes.len(), 1);
        let mesh = meshes[0];
        assert_eq!(mesh.vertices.len(), 4);
        let bounds = mesh.vertices.iter().fold(Rect::NOTHING, |bounds, vertex| {
            bounds.union(Rect::from_min_max(vertex.pos, vertex.pos))
        });
        assert_eq!(bounds, rect);
        for vertex in &mesh.vertices {
            let expected = if vertex.pos.y == rect.top() {
                top
            } else {
                bottom
            };
            assert_eq!(vertex.color, expected);
        }
    }

    #[test]
    fn an_empty_or_unbounded_rectangle_paints_nothing() {
        let (_, shapes) = ctx_with(|painter| {
            paint_background(
                painter,
                Rect::from_min_size(Pos2::ZERO, Vec2::ZERO),
                Fill::Solid(Color32::RED),
            );
            paint_background(painter, Rect::EVERYTHING, Fill::Solid(Color32::RED));
            paint_background(painter, Rect::NOTHING, Fill::Solid(Color32::RED));
        });
        assert!(shapes.is_empty());
    }

    #[test]
    fn horizontal_and_vertical_lines_are_pixel_aligned_segments() {
        let style = LineStyle {
            stroke: Stroke::new(1.0, Color32::WHITE),
            dash: LineDash::Solid,
        };
        let (_, shapes) = ctx_with(|painter| {
            horizontal(painter, (0.0, 100.0), 33.2, style);
            vertical(painter, 12.7, (5.0, 50.0), style);
        });
        let segments: Vec<[Pos2; 2]> = shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                Shape::LineSegment { points, .. } => Some(*points),
                _ => None,
            })
            .collect();
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0][0].y, segments[0][1].y);
        assert_eq!(segments[0][0].y, 33.5);
        assert_eq!(segments[1][0].x, 12.5);
        assert_eq!((segments[1][0].y, segments[1][1].y), (5.0, 50.0));
    }

    fn dash_ends(shapes: impl Iterator<Item = Shape>) -> Vec<[Pos2; 2]> {
        shapes
            .map(|shape| match shape {
                Shape::Path(path) => [path.points[0], path.points[1]],
                other => panic!("a dash is a path, not {other:?}"),
            })
            .collect()
    }

    #[test]
    fn a_dashed_line_far_off_the_plot_makes_only_the_dashes_that_could_show() {
        let clip = Rect::from_min_size(Pos2::ZERO, Vec2::new(500.0, 300.0));
        let stroke = Stroke::new(1.0, Color32::WHITE);
        // A script's line at a price the scale does not fit: ten million points up, crossing the
        // plot on its way. Dashing all of it would be a million shapes.
        let tall = [Pos2::new(250.0, 1.0e7), Pos2::new(250.0, -1.0e7)];
        let shapes: Vec<_> = dashed(&tall, clip, stroke, 7.0, 4.0).collect();
        assert!(shapes.len() < 100, "{} dashes", shapes.len());
        // One entirely beside the plot makes none.
        let beside = [Pos2::new(5_000.0, 1.0e7), Pos2::new(5_000.0, -1.0e7)];
        assert_eq!(dashed(&beside, clip, stroke, 7.0, 4.0).count(), 0);
        // A line that is not finite makes none either, and does not hang.
        let broken = [Pos2::new(0.0, f32::NAN), Pos2::new(1.0, 1.0)];
        assert_eq!(dashed(&broken, clip, stroke, 7.0, 4.0).count(), 0);
    }

    #[test]
    fn clipping_leaves_the_dashes_where_the_whole_line_has_them() {
        let clip = Rect::from_min_max(Pos2::new(2_000.0, -10.0), Pos2::new(2_100.0, 10.0));
        let stroke = Stroke::new(1.0, Color32::WHITE);
        // Bent twice, so the pattern has to run on round the corners: the line goes out of the
        // clip and back in.
        let path = [
            Pos2::new(0.0, 0.0),
            Pos2::new(2_050.0, 0.0),
            Pos2::new(2_050.0, 300.0),
            Pos2::new(2_300.0, 300.0),
            Pos2::new(2_300.0, 0.0),
            Pos2::new(4_000.0, 0.0),
        ];
        let everything = Rect::from_min_max(
            Pos2::new(-50_000.0, -50_000.0),
            Pos2::new(50_000.0, 50_000.0),
        );
        let whole = dash_ends(dashed(&path, everything, stroke, 7.0, 4.0));
        let near = |a: Pos2, b: Pos2| (a - b).length() < 0.01;
        let shown = |dash: &[Pos2; 2]| clip.intersects(Rect::from_two_pos(dash[0], dash[1]));
        let clipped = dash_ends(dashed(&path, clip, stroke, 7.0, 4.0));
        let expected: Vec<_> = whole.iter().filter(|dash| shown(dash)).collect();
        let got: Vec<_> = clipped.iter().filter(|dash| shown(dash)).collect();
        assert!(!expected.is_empty());
        assert_eq!(expected.len(), got.len());
        for (a, b) in expected.iter().zip(&got) {
            assert!(near(a[0], b[0]) && near(a[1], b[1]), "{a:?} against {b:?}");
        }
        assert!(clipped.len() < whole.len());
    }

    #[test]
    fn clipped_dashes_match_the_whole_line_for_random_paths() {
        // A fixed-seed generator, so a failure repeats.
        let mut state = 0x2545_F491_4F6C_DD1D_u64;
        let mut next = move |low: f32, high: f32| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            low + (state >> 40) as f32 / (1u64 << 24) as f32 * (high - low)
        };
        let everything = Rect::from_min_max(Pos2::new(-1.0e6, -1.0e6), Pos2::new(1.0e6, 1.0e6));
        let stroke = Stroke::new(1.0, Color32::WHITE);
        for case in 0..300 {
            let points = 2 + (next(0.0, 6.0) as usize);
            let path: Vec<Pos2> = (0..points)
                .map(|_| Pos2::new(next(-3_000.0, 3_000.0), next(-3_000.0, 3_000.0)))
                .collect();
            let (dash, gap) = (next(1.0, 12.0), next(1.0, 8.0));
            let left = next(-1_000.0, 500.0);
            let top = next(-1_000.0, 500.0);
            let clip = Rect::from_min_size(
                Pos2::new(left, top),
                Vec2::new(next(20.0, 800.0), next(20.0, 600.0)),
            );
            let whole = dash_ends(dashed(&path, everything, stroke, dash, gap));
            let clipped = dash_ends(dashed(&path, clip, stroke, dash, gap));
            // Every dash that touches the clip must be the whole line's, and none may be missing.
            // egui adds the dash lengths up in f32 along the whole line, so far from its start it
            // drifts by a tenth of a pixel: that is the tolerance.
            let inside = clip.shrink(1.0);
            let touches = |d: &[Pos2; 2]| inside.intersects(Rect::from_two_pos(d[0], d[1]));
            let same = |a: &[Pos2; 2], b: &[Pos2; 2]| {
                (a[0] - b[0]).length() < 0.5 && (a[1] - b[1]).length() < 0.5
            };
            for dash in whole.iter().filter(|d| touches(d)) {
                assert!(
                    clipped.iter().any(|d| same(d, dash)),
                    "case {case}: the line has {dash:?} but the clipped one lacks it: {path:?} {dash:?} {clip:?}"
                );
            }
            for dash in clipped.iter().filter(|d| touches(d)) {
                assert!(
                    whole.iter().any(|d| same(d, dash)),
                    "case {case}: the clipped line has {dash:?} but the whole one lacks it"
                );
            }
        }
    }

    #[test]
    fn dashed_lines_break_into_several_pieces_within_their_extent() {
        let style = LineStyle {
            stroke: Stroke::new(1.0, Color32::WHITE),
            dash: LineDash::Dashed,
        };
        let (_, shapes) = ctx_with(|painter| {
            horizontal(painter, (0.0, 100.0), 20.0, style);
        });
        let pieces: Vec<Vec<Pos2>> = shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                Shape::Path(path) => Some(path.points.clone()),
                _ => None,
            })
            .collect();
        assert!(pieces.len() > 5, "{} pieces", pieces.len());
        for piece in pieces {
            assert!(piece.iter().all(|point| (0.0..=100.001).contains(&point.x)));
        }
    }

    /// Whether the shape puts any area on screen once egui has tessellated it.
    fn leaves_ink(shape: Shape, pixels_per_point: f32) -> bool {
        let mut tessellator = egui::epaint::Tessellator::new(
            pixels_per_point,
            Default::default(),
            [1, 1],
            Vec::new(),
        );
        let mut mesh = Mesh::default();
        tessellator.tessellate_shape(shape, &mut mesh);
        mesh.indices.as_chunks::<3>().0.iter().any(|triangle| {
            let [a, b, c] = triangle.map(|index| mesh.vertices[index as usize].pos);
            let (ab, ac) = (b - a, c - a);
            (ab.x * ac.y - ab.y * ac.x).abs() > 1e-3
        })
    }

    /// The last price is a one-point dotted line: on a 1× display each dot is a single pixel,
    /// and every one of them has to reach the screen wherever the plot happens to start.
    #[test]
    fn every_dot_of_a_dotted_line_shows_at_every_scale() {
        let style = LineStyle {
            stroke: Stroke::new(1.0, Color32::WHITE),
            dash: LineDash::Dotted,
        };
        for pixels_per_point in [1.0, 1.5, 2.0] {
            for start in [0.0, 0.25, 0.5, 0.75] {
                let (_, shapes) = ctx_with(|painter| {
                    horizontal(painter, (start, start + 40.0), 20.0, style);
                    vertical(painter, 20.0, (start, start + 40.0), style);
                });
                assert!(shapes.len() >= 20, "{} dots", shapes.len());
                let lost = shapes
                    .into_iter()
                    .filter(|clipped| !leaves_ink(clipped.shape.clone(), pixels_per_point))
                    .count();
                assert_eq!(lost, 0, "at {pixels_per_point}×, starting at {start}");
            }
        }
    }

    #[test]
    fn non_finite_lines_are_not_drawn() {
        let style = LineStyle {
            stroke: Stroke::new(1.0, Color32::WHITE),
            dash: LineDash::Dashed,
        };
        let (_, shapes) = ctx_with(|painter| {
            stroke_segment(
                painter,
                Pos2::new(f32::NAN, 0.0),
                Pos2::new(1.0, 1.0),
                style,
            );
            horizontal(
                painter,
                (0.0, f32::INFINITY),
                5.0,
                LineStyle {
                    dash: LineDash::Solid,
                    ..style
                },
            );
        });
        assert!(shapes.is_empty());
    }

    #[test]
    fn the_brand_mark_is_on_until_a_picture_that_carries_its_own_leaves_it_out() {
        let style = CanvasStyle::resolve_with(&ChartCanvas::default(), dark());
        assert!(style.brand_mark);
        assert!(style.restyled(Restyle::default()).brand_mark);
        let hidden = style.restyled(Restyle {
            hide_brand_mark: true,
            ..Restyle::default()
        });
        assert!(!hidden.brand_mark);
        // Only the mark: the grid and the watermark stay as the settings have them.
        assert_eq!(hidden.watermark, style.watermark);
        assert_eq!(hidden.horizontal_grid, style.horizontal_grid);
    }

    #[test]
    fn the_watermark_fits_the_plot_and_vanishes_when_unreadable() {
        // A title 400 wide and 80 tall at the largest size, in a roomy plot: the largest size.
        assert_eq!(watermark_size(2000.0, 1000.0, 400.0, 80.0), Some(72.0));
        // A narrow plot shrinks it to fit the width share.
        let narrow = watermark_size(300.0, 1000.0, 400.0, 80.0).expect("fits");
        assert!((narrow - 72.0 * 300.0 * 0.7 / 400.0).abs() < 1e-3);
        // A short plot shrinks it to the height share.
        let short = watermark_size(2000.0, 150.0, 400.0, 80.0).expect("fits");
        assert!((short - 72.0 * 150.0 * 0.24 / 80.0).abs() < 1e-3);
        // Too small to read, and nonsense input, draw nothing.
        assert_eq!(watermark_size(100.0, 60.0, 400.0, 80.0), None);
        assert_eq!(watermark_size(0.0, 100.0, 400.0, 80.0), None);
        assert_eq!(watermark_size(f32::NAN, 100.0, 400.0, 80.0), None);
        assert_eq!(watermark_size(100.0, 100.0, 0.0, 80.0), None);
    }

    #[test]
    fn the_watermark_is_centred_in_the_plot() {
        let plot = Rect::from_min_size(Pos2::new(40.0, 10.0), Vec2::new(800.0, 500.0));
        let (_, shapes) = ctx_with(|painter| {
            paint_watermark(
                painter,
                plot,
                "BTCUSDT",
                "1H · Binance",
                Color32::from_white_alpha(30),
            );
        });
        let texts: Vec<Rect> = shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                Shape::Text(text) => Some(text.visual_bounding_rect()),
                _ => None,
            })
            .collect();
        assert_eq!(texts.len(), 2, "a title and a subtitle");
        let block = texts[0].union(texts[1]);
        assert!(plot.contains_rect(block));
        assert!(
            // Glyph side bearings shift the ink a few points off the layout box.
            (block.center().x - plot.center().x).abs() < 6.0,
            "{block:?} in {plot:?}"
        );
        assert!((block.center().y - plot.center().y).abs() < block.height() * 0.2);
        assert!(texts[0].width() > texts[1].width());
    }

    #[test]
    fn a_transparent_or_empty_watermark_draws_nothing() {
        let plot = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 500.0));
        let (_, shapes) = ctx_with(|painter| {
            paint_watermark(painter, plot, "BTC", "1H", Color32::TRANSPARENT);
            paint_watermark(painter, plot, "", "1H", Color32::WHITE);
            paint_watermark(
                painter,
                Rect::from_min_size(Pos2::ZERO, Vec2::new(60.0, 40.0)),
                "BTC",
                "",
                Color32::WHITE,
            );
        });
        assert!(shapes.is_empty());
    }
}
