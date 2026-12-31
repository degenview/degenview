//! Painting a drawing's screen shape: fill, middle line, strokes, glyphs, text, statistics and
//! handles. Colours come from the drawing's own style; nothing here reads the theme except the
//! neutral plates behind labels and the handle faces.

use super::Projection;
use super::edit::Part;
use super::shape::{LabelLook, LabelPlace, PivotLabel, Screen, TextPlace};
use crate::i18n::tr;
use crate::model::Drawing;
use crate::model::chart::kind::LineDash;
use crate::model::drawings::style::{
    DrawingStyle, HorizontalAlign, TextOrientation, TextStyle, VerticalAlign,
};
use crate::ui::chart::canvas::{Backdrop, CanvasStyle};
use crate::ui::chart::canvas::{dash_pattern, dashed};
use crate::ui::chart::price_text;
use crate::ui::drawing::geometry as geo;
use crate::ui::drawing::geometry::line as lines;
use crate::ui::drawing::render::{self, ArrowReadout, HandleGlyph};
use crate::ui::kit::fit::keep_within;
use crate::ui::{chart::series, theme};
use eframe::egui::{
    self, Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2,
    epaint::TextShape, pos2, vec2,
};
use std::f32::consts::FRAC_PI_2;

/// How a drawing is emphasized this frame.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Emphasis {
    /// Hovered or selected.
    pub emphasized: bool,
    /// Selected: handles and construction lines.
    pub selected: bool,
    /// What the drawing's text place shows.
    pub text: TextMode,
    /// The drawing's note is open (a pin's).
    pub open: bool,
    /// The selected cell of a table, as `(row, column)`.
    pub cell: Option<(usize, usize)>,
    /// The row or column border of a table the pointer is on.
    pub divider: Option<Part>,
}

/// What a drawing's text place shows this frame.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum TextMode {
    /// The drawing's text, if it has any.
    #[default]
    Text,
    /// The text, or a faint "Add text" where there is none: the drawing is selected and can
    /// take text, so the place to click is shown.
    Invite,
    /// Nothing: the text is being edited in place.
    Editing,
}

/// A polyline or closed loop in `stroke`, dashed per `dash`.
fn stroke_path(painter: &Painter, points: &[Pos2], closed: bool, stroke: Stroke, dash: LineDash) {
    if points.len() < 2 {
        return;
    }
    match dash_pattern(dash, stroke.width) {
        None => {
            painter.add(if closed {
                Shape::closed_line(points.to_vec(), stroke)
            } else {
                Shape::line(points.to_vec(), stroke)
            });
        }
        Some((dash, gap)) => {
            let mut path = points.to_vec();
            if closed {
                path.push(points[0]);
            }
            painter.extend(dashed(&path, painter.clip_rect(), stroke, dash, gap));
        }
    }
}

/// The shortest piece of a line that is stroked once the text on it has cut it (px).
const MIN_PIECE: f32 = 3.0;

/// `points` as [`stroke_path`] draws them, but not through any of `rooms` (the text sitting on
/// the line): each piece left is stroked on its own, so a dashed line starts its pattern afresh
/// after the gap.
fn stroke_around(
    painter: &Painter,
    points: &[Pos2],
    stroke: Stroke,
    dash: LineDash,
    rooms: &[lines::Turned],
) {
    if rooms.is_empty() {
        return stroke_path(painter, points, false, stroke, dash);
    }
    for piece in lines::cut_out(points, rooms) {
        // What is left between a line's end and the text beside it, a few pixels, reads as a stray
        // dot, not as a line.
        let length: f32 = piece
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).length())
            .sum();
        if length >= MIN_PIECE {
            stroke_path(painter, &piece, false, stroke, dash);
        }
    }
}

fn text_galley(
    painter: &Painter,
    text: &str,
    style: &TextStyle,
    wrap: f32,
) -> std::sync::Arc<eframe::egui::Galley> {
    painter.layout_job(super::text::layout_job(text, style, wrap))
}

/// Where a drawing's text was last laid out: its unrotated size, its centre and the angle it is
/// turned by. The layer keeps it so a click can find the text, which only the painter can size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct TextBox {
    pub center: Pos2,
    pub size: egui::Vec2,
    /// Radians clockwise.
    pub angle: f32,
}

impl TextBox {
    /// Whether `point` is within `slack` of the text's (turned) box.
    pub(super) fn contains(&self, point: Pos2, slack: f32) -> bool {
        let (sin, cos) = self.angle.sin_cos();
        let from_center = point - self.center;
        // Into the box's own frame: undo the turn.
        let local = vec2(
            from_center.x * cos + from_center.y * sin,
            -from_center.x * sin + from_center.y * cos,
        );
        local.x.abs() <= self.size.x / 2.0 + slack && local.y.abs() <= self.size.y / 2.0 + slack
    }

    /// The room the text takes, `margin` px larger on every side: what a line is not stroked
    /// through.
    fn room(&self, margin: f32) -> lines::Turned {
        lines::Turned {
            center: self.center,
            half: self.size / 2.0,
            angle: self.angle,
        }
        .grown(margin)
    }
}

/// Where the text of a vertical line sits, in the column `top` to `bottom` along the line at `x`:
/// read up the line or across it, and on the line, left of it or right of it.
fn column_text_box(size: Vec2, x: f32, top: f32, bottom: f32, style: &TextStyle) -> TextBox {
    let turned = style.orientation != TextOrientation::Horizontal;
    // The text's extent down the line and across it.
    let (down, across) = if turned {
        (size.x, size.y)
    } else {
        (size.y, size.x)
    };
    let y = match style.valign {
        VerticalAlign::Top => top + TEXT_PAD + down / 2.0,
        VerticalAlign::Middle => (top + bottom) / 2.0,
        VerticalAlign::Bottom => bottom - TEXT_PAD - down / 2.0,
    };
    let center_x = match style.align {
        HorizontalAlign::Left => x - TEXT_GAP - across / 2.0,
        HorizontalAlign::Center => x,
        HorizontalAlign::Right => x + TEXT_GAP + across / 2.0,
    };
    TextBox {
        center: pos2(center_x, y),
        size,
        angle: if turned { -FRAC_PI_2 } else { 0.0 },
    }
}

/// Where the text of a line sits, whatever the text: `size` is its laid-out size, `from` and `to`
/// the stretch of line it reads along. Painting the text and keeping the line out of its way both
/// ask this, so they cannot disagree.
fn line_text_box(size: Vec2, from: Pos2, to: Pos2, style: &TextStyle) -> TextBox {
    // Read from the left end; a vertical line from the bottom.
    let (left, right) = if from.x < to.x || (from.x == to.x && from.y > to.y) {
        (from, to)
    } else {
        (to, from)
    };
    let length = (right - left).length();
    let direction = if length > 1e-3 {
        (right - left) / length
    } else {
        vec2(1.0, 0.0)
    };
    let angle = match style.orientation {
        TextOrientation::Along => lines::text_angle(left, right).unwrap_or(0.0),
        TextOrientation::Horizontal => 0.0,
        TextOrientation::Vertical => -FRAC_PI_2,
    };
    let normal = vec2(-angle.sin(), angle.cos());
    let along = if length < size.x + TEXT_PAD * 2.0 {
        length / 2.0
    } else {
        match style.align {
            HorizontalAlign::Left => TEXT_PAD + size.x / 2.0,
            HorizontalAlign::Center => length / 2.0,
            HorizontalAlign::Right => length - TEXT_PAD - size.x / 2.0,
        }
    };
    let on_line = left + direction * along;
    let lift = size.y / 2.0 + TEXT_GAP;
    let center = match style.valign {
        VerticalAlign::Top => on_line - normal * lift,
        VerticalAlign::Middle => on_line,
        VerticalAlign::Bottom => on_line + normal * lift,
    };
    TextBox {
        center,
        size,
        angle,
    }
}

/// Space (px) between text and the line or edge it sits against.
pub(super) const TEXT_GAP: f32 = 4.0;

/// Space (px) left clear on each side of text set on a line, where the line is not stroked.
/// TradingView leaves about 7 px from the glyphs (measured 2026-12-15 on a trend line and on a
/// Fibonacci level, 14 and 12 px type); the laid-out box has about a pixel of bearing each side.
pub(super) const CUT_MARGIN: f32 = 6.0;
/// Space (px) kept between text and the end of the line it sits on.
pub(super) const TEXT_PAD: f32 = 5.0;

/// Paints `galley` with the top-left corner of its text at `at`, whatever its alignment: egui
/// anchors a galley at its alignment point (the middle of a centred one), so the position it is
/// painted at is moved back by where its rectangle starts.
fn paint_galley_at(
    painter: &Painter,
    at: Pos2,
    galley: std::sync::Arc<egui::Galley>,
    color: Color32,
) {
    let origin = at - galley.rect.min.to_vec2();
    painter.galley(origin, galley, color);
}

/// Paints `galley` centred on `center` and turned by `angle` (radians, clockwise), pixel-snapped
/// at the pivot so a level label stays as sharp as any other text.
fn paint_turned(
    painter: &Painter,
    galley: std::sync::Arc<egui::Galley>,
    center: Pos2,
    angle: f32,
    color: Color32,
) -> TextBox {
    let size = galley.size();
    let ppp = painter.ctx().pixels_per_point();
    let snap = |value: f32| (value * ppp).round() / ppp;
    let center = if angle == 0.0 {
        pos2(snap(center.x), snap(center.y))
    } else {
        center
    };
    // The rotation anchor is the galley rectangle's centre, which an aligned galley keeps off
    // `size / 2` (a right-aligned one starts at `-width`): put that centre on `center`.
    let shape = TextShape::new(center - galley.rect.center().to_vec2(), galley, color)
        .with_angle_and_anchor(angle, Align2::CENTER_CENTER);
    painter.add(shape);
    TextBox {
        center,
        size,
        angle,
    }
}

/// A drawing's own text, placed where its shape says.
/// `clear_middle` lifts centred text off a middle line drawn through the same spot.
fn draw_text(
    painter: &Painter,
    place: TextPlace,
    text: &str,
    style: &TextStyle,
    clear_middle: bool,
) -> Option<TextBox> {
    if text.trim().is_empty() {
        return None;
    }
    let color = series::color(style.color);
    match place {
        TextPlace::Inside(rect) | TextPlace::Label(rect) => {
            let mut wrap = rect.width() - TEXT_PAD * 2.0;
            if matches!(place, TextPlace::Label(_)) {
                wrap =
                    wrap.max(super::text::TextMeasure::new(painter.ctx()).widest_word(text, style));
            }
            let galley = text_galley(painter, text, style, wrap);
            let size = galley.size();
            let x = match style.align {
                HorizontalAlign::Left => rect.left() + TEXT_PAD,
                HorizontalAlign::Center => rect.center().x - size.x / 2.0,
                HorizontalAlign::Right => rect.right() - TEXT_PAD - size.x,
            };
            let y = match style.valign {
                VerticalAlign::Top => rect.top() + TEXT_PAD,
                VerticalAlign::Middle if clear_middle => rect.center().y - size.y - 2.0,
                VerticalAlign::Middle => rect.center().y - size.y / 2.0,
                VerticalAlign::Bottom => rect.bottom() - TEXT_PAD - size.y,
            };
            let at = Pos2::new(x, y);
            paint_galley_at(painter, at, galley, color);
            Some(TextBox {
                center: at + size / 2.0,
                size,
                angle: 0.0,
            })
        }
        TextPlace::At { point, above } => {
            let galley = text_galley(painter, text, style, 320.0);
            let size = galley.size();
            let y = if above {
                point.y - 6.0 - size.y
            } else {
                point.y + 6.0
            };
            let at = Pos2::new(point.x - size.x / 2.0, y);
            paint_galley_at(painter, at, galley, color);
            Some(TextBox {
                center: at + size / 2.0,
                size,
                angle: 0.0,
            })
        }
        TextPlace::Line { from, to } => {
            let galley = text_galley(painter, text, style, 320.0);
            let at = line_text_box(galley.size(), from, to, style);
            Some(paint_turned(painter, galley, at.center, at.angle, color))
        }
        TextPlace::Column { x, top, bottom } => {
            let galley = text_galley(painter, text, style, 320.0);
            let at = column_text_box(galley.size(), x, top, bottom, style);
            Some(paint_turned(painter, galley, at.center, at.angle, color))
        }
    }
}

/// A small plate with lines of text, anchored by `align` at `at`. Returns where it was painted.
fn label_card(
    painter: &Painter,
    at: Pos2,
    align: Align2,
    lines: &[String],
    accent: Color32,
) -> Option<Rect> {
    if lines.is_empty() {
        return None;
    }
    let font = FontId::monospace(10.0);
    let galleys: Vec<_> = lines
        .iter()
        .map(|line| painter.layout_no_wrap(line.clone(), font.clone(), theme::text_primary()))
        .collect();
    let width = galleys.iter().map(|g| g.size().x).fold(0.0, f32::max) + 12.0;
    let height: f32 = galleys.iter().map(|g| g.size().y).sum::<f32>() + 8.0;
    let rect = align.anchor_size(at, vec2(width, height));
    painter.rect(
        rect,
        4.0,
        theme::chrome().gamma_multiply(0.92),
        Stroke::new(1.0, accent),
        StrokeKind::Inside,
    );
    let mut y = rect.top() + 4.0;
    for galley in galleys {
        let line_height = galley.size().y;
        painter.galley(Pos2::new(rect.left() + 6.0, y), galley, accent);
        y += line_height;
    }
    Some(rect)
}

/// The arrow's statistics and price labels.
fn draw_arrow_extras(
    painter: &Painter,
    screen: &Screen,
    drawing: &Drawing,
    style: &DrawingStyle,
    proj: &Projection,
    selected: bool,
    plates: &mut Vec<Rect>,
) {
    let Some((start, end)) = screen.arrow else {
        return;
    };
    let accent = series::color(style.stroke.color);
    let anchors = drawing.anchors();
    let [first, second] = [anchors[0], anchors[1]];
    if style.price_labels {
        for (point, other, anchor) in [(start, end, first), (end, start, second)] {
            let away = (point - other).normalized();
            let direction = if away.x.is_finite() {
                away
            } else {
                vec2(1.0, 0.0)
            };
            let at = point + direction * 8.0;
            let align = if direction.x >= 0.0 {
                Align2::LEFT_CENTER
            } else {
                Align2::RIGHT_CENTER
            };
            plates.extend(label_card(
                painter,
                at,
                align,
                &[proj.format.format(anchor.price)],
                accent,
            ));
        }
    }
    if style.stats.any() && (selected || style.stats.always_show) {
        let bars = proj.times.bars_between(first.time_ms, second.time_ms);
        let periods =
            (proj.times.index_of(second.time_ms) - proj.times.index_of(first.time_ms)) as i64;
        let readout = ArrowReadout::new(
            first.price,
            second.price,
            bars,
            periods,
            (second.time_ms - first.time_ms) / 1000,
            start,
            end,
        );
        let lines = readout.lines(&style.stats, proj.format);
        let at = match style.stats.position {
            crate::model::drawings::style::StatsPosition::Left => start,
            crate::model::drawings::style::StatsPosition::Center => start.lerp(end, 0.5),
            crate::model::drawings::style::StatsPosition::Right => end,
        };
        // Beside the line, on the side away from the text, so the two never collide.
        let offset = if end.y <= start.y {
            vec2(0.0, 14.0)
        } else {
            vec2(0.0, -14.0)
        };
        let align = if end.y <= start.y {
            Align2::CENTER_TOP
        } else {
            Align2::CENTER_BOTTOM
        };
        plates.extend(label_card(painter, at + offset, align, &lines, accent));
    }
}

/// The textures of the pictures being painted, kept between frames so a picture is uploaded once
/// however often the chart is panned, and dropped when nothing shows it any more.
#[derive(Default)]
pub(super) struct Textures {
    held: std::collections::HashMap<String, egui::TextureHandle>,
    used: std::collections::HashSet<String>,
}

impl Textures {
    #[cfg(test)]
    pub(super) fn holds(&self, asset: &str) -> bool {
        self.held.contains_key(asset)
    }

    /// The texture of a picture, to tell a reused one from a new upload.
    #[cfg(test)]
    pub(super) fn id_of(&self, asset: &str) -> Option<egui::TextureId> {
        self.held.get(asset).map(egui::TextureHandle::id)
    }

    /// Starts a frame: nothing is in use yet.
    pub(super) fn begin(&mut self) {
        self.used.clear();
    }

    /// Ends it: the pictures nothing painted are let go.
    pub(super) fn end(&mut self) {
        let used = std::mem::take(&mut self.used);
        self.held.retain(|asset, _| used.contains(asset));
    }

    fn get(&mut self, painter: &Painter, asset: &str) -> Option<egui::TextureId> {
        self.used.insert(asset.to_owned());
        if let Some(texture) = self.held.get(asset) {
            return Some(texture.id());
        }
        let crate::service::annotation::asset_host::AssetImage::Ready(pixels) =
            crate::service::annotation::asset_host::lookup(painter.ctx(), asset)
        else {
            return None;
        };
        let texture = painter.ctx().load_texture(
            format!("drawing-picture-{asset}"),
            (*pixels).clone(),
            egui::TextureOptions::LINEAR,
        );
        let id = texture.id();
        self.held.insert(asset.to_owned(), texture);
        Some(id)
    }
}

/// What a picture that cannot be shown says, and in what state it is.
fn picture_status(painter: &Painter, asset: &str) -> &'static str {
    use crate::service::annotation::asset_host::{AssetImage, lookup};
    match lookup(painter.ctx(), asset) {
        AssetImage::Loading => tr!("Loading image…"),
        AssetImage::Missing => tr!("Image unavailable (waiting to sync)"),
        AssetImage::Corrupt => tr!("This image could not be read"),
        AssetImage::Ready(_) => "",
    }
}

/// Paints a picture in `rect`, or a placeholder that says why it is not there.
pub(super) fn draw_picture(
    painter: &Painter,
    textures: &mut Textures,
    rect: Rect,
    asset: &str,
    name: &str,
    opacity: f32,
) {
    if let Some(texture) = textures.get(painter, asset) {
        painter.image(
            texture,
            rect,
            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
            Color32::WHITE.gamma_multiply(opacity),
        );
        return;
    }
    painter.rect_filled(rect, 4.0, theme::with_alpha_byte(theme::surface(), 200));
    stroke_path(
        painter,
        &[
            rect.left_top(),
            rect.right_top(),
            rect.right_bottom(),
            rect.left_bottom(),
        ],
        true,
        Stroke::new(1.0, theme::text_tertiary()),
        LineDash::Dashed,
    );
    let status = picture_status(painter, asset);
    let label = if name.is_empty() {
        status.to_owned()
    } else {
        format!("{status}\n{name}")
    };
    let galley = painter.layout(
        label,
        FontId::proportional(12.0),
        theme::text_secondary(),
        (rect.width() - 12.0).max(20.0),
    );
    let at = rect.center() - galley.size() / 2.0;
    painter
        .with_clip_rect(rect)
        .galley(at, galley, theme::text_secondary());
}

/// Paints one projected drawing. `painter` is already clipped to the plot.
pub(super) fn paint(
    painter: &Painter,
    screen: &Screen,
    drawing: &Drawing,
    proj: &Projection,
    emphasis: Emphasis,
    textures: &mut Textures,
    plates: &mut Vec<Rect>,
) -> Option<TextBox> {
    let style = drawing.style()?;
    let color = series::color(style.stroke.color);
    let width = style.stroke.width;

    if let Some(picture) = &screen.picture {
        draw_picture(
            painter,
            textures,
            picture.rect,
            &picture.asset,
            &picture.name,
            picture.opacity,
        );
        if emphasis.emphasized && !emphasis.selected {
            painter.rect_stroke(
                picture.rect,
                0.0,
                Stroke::new(1.0, theme::with_alpha_byte(crate::ui::kit::ACCENT, 160)),
                StrokeKind::Outside,
            );
        } else if emphasis.selected {
            painter.rect_stroke(
                picture.rect,
                0.0,
                Stroke::new(1.0, crate::ui::kit::ACCENT),
                StrokeKind::Outside,
            );
        }
        return None;
    }

    if let Some(card) = &screen.card {
        let avatar = card
            .card
            .meta
            .as_ref()
            .and_then(|meta| meta.avatar.as_deref())
            .and_then(|asset| textures.get(painter, asset));
        // The line to the post's candle goes under the card, so it meets the card's edge.
        for styled in &screen.styled {
            stroke_path(
                painter,
                &styled.path,
                false,
                Stroke::new(styled.width, series::color(styled.color)),
                styled.dash,
            );
        }
        for (center, radius, fill) in &screen.discs {
            painter.circle_filled(*center, *radius, series::color(*fill));
        }
        crate::ui::drawing::content::card::paint(painter, card.rect, &card.card, 1.0, avatar);
        if emphasis.selected || emphasis.emphasized {
            let alpha = if emphasis.selected { 255 } else { 160 };
            painter.rect_stroke(
                card.rect,
                8.0,
                Stroke::new(1.0, theme::with_alpha_byte(crate::ui::kit::ACCENT, alpha)),
                StrokeKind::Outside,
            );
        }
        return None;
    }

    if let Some(mask) = &screen.mask {
        let texture = screen.mask_texture.get_or_init(|| {
            let [r, g, b, a] = style.stroke.color;
            let pixels: Vec<Color32> = mask
                .coverage
                .iter()
                .map(|coverage| {
                    let alpha = (u32::from(a) * u32::from(*coverage) + 127) / 255;
                    Color32::from_rgba_unmultiplied(r, g, b, alpha as u8)
                })
                .collect();
            painter.ctx().load_texture(
                "drawing-stroke",
                egui::ColorImage::new(mask.size, pixels),
                egui::TextureOptions::LINEAR,
            )
        });
        painter.image(
            texture.id(),
            mask.rect(),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
        paint_stroke_frame(painter, screen.bounds, color, emphasis);
        return None;
    }
    if let Some(mesh) = &screen.stroke {
        painter.add(Shape::mesh(mesh.clone()));
        paint_stroke_frame(painter, screen.bounds, color, emphasis);
        return None;
    }

    for mesh in screen.band_meshes.iter().chain(&screen.shade_meshes) {
        painter.add(Shape::mesh(mesh.clone()));
    }
    for color_box in &screen.boxes {
        painter.rect_filled(color_box.rect, 0.0, series::color(color_box.color));
    }
    for candle in &screen.candles {
        paint_candle(painter, candle);
    }
    if let Some(mesh) = &screen.fill_mesh {
        painter.add(Shape::mesh(mesh.clone()));
    }
    if emphasis.open
        && let Some(popup) = &screen.popup
    {
        if let Some(mesh) = &screen.popup_mesh {
            painter.add(Shape::mesh(mesh.clone()));
        }
        let border = &style.border;
        if border.enabled {
            stroke_path(
                painter,
                &popup.outline,
                true,
                Stroke::new(border.width, series::color(border.color)),
                border.dash,
            );
        }
    }
    for frame in &screen.frames {
        let border = &style.border;
        if border.enabled {
            stroke_path(
                painter,
                frame,
                true,
                Stroke::new(border.width, series::color(border.color)),
                border.dash,
            );
        } else if emphasis.emphasized {
            // A box without a border still shows how far it reaches while it is hovered or
            // selected.
            stroke_path(
                painter,
                frame,
                true,
                Stroke::new(1.0, theme::with_alpha_byte(color, 120)),
                LineDash::Solid,
            );
        }
    }
    if style.border.enabled {
        let border = &style.border;
        for rule in &screen.rules {
            stroke_path(
                painter,
                rule,
                false,
                Stroke::new(border.width, series::color(border.color)),
                border.dash,
            );
        }
    }
    for (cell, text) in &screen.cell_texts {
        // A cell never spills into its neighbours.
        let clipped = painter.with_clip_rect(cell.shrink(0.5).intersect(painter.clip_rect()));
        draw_text(&clipped, TextPlace::Inside(*cell), text, &style.text, false);
    }
    if let (Some((row, column)), Some(grid)) = (emphasis.cell, &screen.grid)
        && let Some(cell) = grid.cell_rect(row, column)
    {
        painter.rect_stroke(
            cell,
            0.0,
            Stroke::new(2.0, crate::ui::kit::ACCENT),
            StrokeKind::Inside,
        );
    }
    if let Some(part) = emphasis.divider
        && let Some(divider) = screen.dividers.iter().find(|divider| divider.part == part)
    {
        painter.line_segment(
            [divider.a, divider.b],
            Stroke::new(2.5, crate::ui::kit::ACCENT),
        );
    }
    // The plot reaches under the chart's header, which is painted over it: a note has the room
    // below.
    let mut room = painter.clip_rect();
    room.min.y = room.min.y.max(proj.header_bottom);
    // Text and level labels are laid out before any line is stroked: a line is kept out of the
    // room of the text that sits on it, which only the laid-out text knows.
    let placed = layout_labels(painter, screen, style, emphasis.selected, room);
    let shown = shown_in_place(screen, drawing, style, emphasis);
    let on_line = shown
        .as_ref()
        .and_then(|shown| shown.room_on_line(painter, screen));
    for (index, styled) in screen.styled.iter().enumerate() {
        let rooms: Vec<lines::Turned> = on_line
            .into_iter()
            .chain(
                placed
                    .iter()
                    .filter(|placed| screen.labels[placed.index].on_lines.contains(&index))
                    .map(PlacedLabel::room),
            )
            .collect();
        stroke_around(
            painter,
            &styled.path,
            Stroke::new(styled.width, series::color(styled.color)),
            styled.dash,
            &rooms,
        );
    }
    let on_line: Vec<lines::Turned> = on_line.into_iter().collect();
    if let Some(line) = screen.middle {
        let middle = &style.middle_line;
        stroke_path(
            painter,
            &line,
            false,
            Stroke::new(middle.width, series::color(middle.color)),
            middle.dash,
        );
    }

    let stroke = Stroke::new(width, color);
    for path in &screen.lines {
        stroke_around(painter, path, stroke, style.stroke.dash, &on_line);
    }
    for path in &screen.outlines {
        stroke_path(painter, path, true, stroke, style.stroke.dash);
    }
    for solid in &screen.solids {
        painter.add(Shape::mesh(geo::fill_mesh(solid, color)));
        // The outline antialiases the mesh's edge.
        stroke_path(
            painter,
            solid,
            true,
            Stroke::new(1.0, color),
            LineDash::Solid,
        );
    }
    if let Some(dot) = screen.middle_dot {
        painter.circle_filled(dot, (width + 2.0).max(3.0), color);
    }
    for (center, radius) in &screen.studs {
        painter.circle_filled(*center, *radius, Color32::WHITE);
    }
    for (center, radius, fill) in &screen.discs {
        painter.circle_filled(*center, *radius, series::color(*fill));
    }
    if let Some((center, glyph, size)) = screen.glyph {
        painter.text(
            center,
            Align2::CENTER_CENTER,
            glyph,
            FontId::proportional(size),
            Color32::WHITE,
        );
    }

    if emphasis.selected {
        for guide in &screen.guides {
            painter.add(Shape::dashed_line(
                &[guide[0], guide[1]],
                Stroke::new(1.0, theme::with_alpha_byte(color, 160)),
                4.0,
                3.0,
            ));
        }
    }

    let accent = series::color(style.stroke.color);
    if let Some(mark) = screen.angle {
        plates.extend(draw_angle(painter, mark, accent, style.text.size));
    }
    for label in &screen.end_labels {
        let at = label.at + label.outward * 8.0;
        let align = if label.outward.x.abs() < label.outward.y.abs() {
            if label.outward.y < 0.0 {
                Align2::CENTER_BOTTOM
            } else {
                Align2::CENTER_TOP
            }
        } else if label.outward.x >= 0.0 {
            Align2::LEFT_CENTER
        } else {
            Align2::RIGHT_CENTER
        };
        plates.extend(label_card(
            painter,
            at,
            align,
            &[proj.format.format(label.price)],
            accent,
        ));
    }
    if let Some(readout) = &screen.readout {
        plates.push(painter.text(
            readout.at + vec2(-4.0, 6.0),
            Align2::RIGHT_TOP,
            &readout.text,
            FontId::proportional(11.0),
            accent,
        ));
    }
    plates.extend(draw_labels(painter, screen, style, &placed));
    if screen.arrow.is_some() {
        draw_arrow_extras(
            painter,
            screen,
            drawing,
            style,
            proj,
            emphasis.selected,
            plates,
        );
    }
    let shown = shown?;
    // A note that opens from a marker is cut to its box, which is held on the plot.
    let clipped;
    let painter = match &screen.popup {
        Some(popup) => {
            clipped = painter.with_clip_rect(popup.rect.intersect(painter.clip_rect()));
            &clipped
        }
        None => painter,
    };
    draw_text(
        painter,
        shown.place,
        &shown.words,
        &shown.style,
        style.middle_line.enabled,
    )
}

/// The text a drawing paints at its text place this frame, and how. Everything that depends on
/// whether the text is on the chart (painting it, keeping its line out of its way) asks this
/// once, so they cannot disagree.
struct Shown {
    place: TextPlace,
    words: String,
    style: TextStyle,
    /// The faint invitation to click, not the drawing's text.
    faint: bool,
}

/// What the drawing's text place shows, or `None` when nothing is painted there: its text is
/// hidden, being edited, or belongs to a note that is shut.
fn shown_in_place(
    screen: &Screen,
    drawing: &Drawing,
    style: &DrawingStyle,
    emphasis: Emphasis,
) -> Option<Shown> {
    if style.hide_text && emphasis.text != TextMode::Invite {
        return None;
    }
    // A note that opens from a marker has nothing to show while it is shut.
    if screen.popup.is_some() && !emphasis.open {
        return None;
    }
    let place = screen.text?;
    let own = drawing.text();
    match emphasis.text {
        TextMode::Editing => None,
        // The same place and look as the text will have, faint, so the click lands on it: the
        // invitation where there is no text, and the text itself where it is hidden.
        TextMode::Invite if own.trim().is_empty() || style.hide_text => {
            let mut faint = style.text;
            faint.color[3] = (u16::from(faint.color[3]) * 45 / 100) as u8;
            faint.italic = true;
            let words = if own.trim().is_empty() {
                tr!("Add text").to_string()
            } else {
                own.to_owned()
            };
            Some(Shown {
                place,
                words,
                style: faint,
                faint: true,
            })
        }
        _ => Some(Shown {
            place,
            words: shown_text(screen, drawing),
            style: style.text,
            faint: false,
        }),
    }
}

impl Shown {
    /// The room the text takes on its line, which the line is stroked around: only the
    /// drawing's own words, and only text set on the line (a line's with vertical alignment
    /// Middle, a vertical line's centred across it). The text's size comes through egui's galley
    /// cache, so asking for it again where the text is painted is a lookup.
    fn room_on_line(&self, painter: &Painter, screen: &Screen) -> Option<lines::Turned> {
        if self.faint || self.words.trim().is_empty() || screen.popup.is_some() {
            return None;
        }
        let galley = |style: &TextStyle| text_galley(painter, &self.words, style, 320.0);
        let at = match self.place {
            // Set on the line when the vertical alignment is Middle.
            TextPlace::Line { from, to } if self.style.valign == VerticalAlign::Middle => {
                line_text_box(galley(&self.style).size(), from, to, &self.style)
            }
            // A vertical line's text runs along it: on the line when centred across it.
            TextPlace::Column { x, top, bottom } if self.style.align == HorizontalAlign::Center => {
                column_text_box(galley(&self.style).size(), x, top, bottom, &self.style)
            }
            _ => return None,
        };
        Some(at.room(CUT_MARGIN))
    }
}

/// One candle or bar: a wick, and either ticks (a bar) or a body.
fn paint_candle(painter: &Painter, candle: &super::shape::Candle) {
    use super::shape::CandleLook;
    let x = candle.x;
    let (top, bottom) = (candle.high.min(candle.low), candle.high.max(candle.low));
    match candle.look {
        CandleLook::Stick { color } => {
            let stroke = Stroke::new(1.0, series::color(color));
            painter.line_segment([pos2(x, top), pos2(x, bottom)], stroke);
            painter.line_segment(
                [pos2(x - candle.half, candle.open), pos2(x, candle.open)],
                stroke,
            );
            painter.line_segment(
                [pos2(x, candle.close), pos2(x + candle.half, candle.close)],
                stroke,
            );
        }
        CandleLook::Body { fill, border, wick } => {
            let ppp = painter.ctx().pixels_per_point();
            let columns = series::snap_candle(x, candle.half, series::WICK_WIDTH, candle.slot, ppp);
            let rows = series::snap_rows(candle.open, candle.close, top, bottom, ppp);
            if let Some(wick) = wick {
                painter.rect_filled(
                    Rect::from_min_max(
                        pos2(columns.wick.0, rows.wick.0),
                        pos2(columns.wick.1, rows.wick.1),
                    ),
                    0.0,
                    series::color(wick),
                );
            }
            let body = Rect::from_min_max(
                pos2(columns.body.0, rows.body.0),
                pos2(columns.body.1, rows.body.1),
            );
            painter.rect_filled(body, 0.0, series::color(fill));
            if let Some(border) = border {
                painter.rect_stroke(
                    body,
                    0.0,
                    Stroke::new(1.0, series::color(border)),
                    StrokeKind::Inside,
                );
            }
        }
    }
}

/// Space (px) between a pivot and the name beside it.
const LABEL_GAP: f32 = 7.0;

/// Where a label whose plate is `outer` big goes, `along` px further along its push than at
/// first. `room` is where a [`LabelPlace::Within`] label has to stay.
pub(super) fn label_rect(label: &PivotLabel, outer: Vec2, along: f32, room: Rect) -> Rect {
    let distance = match label.place {
        LabelPlace::On | LabelPlace::Within => along,
        LabelPlace::Beside => LABEL_GAP + outer.y / 2.0 + along,
    };
    let center = label.at + label.push * distance - label.edge * outer / 2.0;
    let rect = Rect::from_center_size(center, outer);
    if label.place != LabelPlace::Within {
        return rect;
    }
    // The left and top edges win where the plate is bigger than the room.
    rect.translate(vec2(
        (room.right() - rect.right())
            .min(0.0)
            .max(room.left() - rect.left()),
        (room.bottom() - rect.bottom())
            .min(0.0)
            .max(room.top() - rect.top()),
    ))
}
/// Space (px) kept between two labels that would meet.
const LABEL_CLEARANCE: f32 = 2.0;
/// How many times a label gives way to the ones already placed before it stays where it is.
const LABEL_TRIES: usize = 5;

/// A pivot name or ratio, laid out: which of the shape's labels it is, where it sits and its text.
struct PlacedLabel {
    index: usize,
    rect: Rect,
    galley: std::sync::Arc<egui::Galley>,
}

impl PlacedLabel {
    /// The room it takes, which the line it is set on is not stroked through.
    fn room(&self) -> lines::Turned {
        lines::Turned {
            center: self.rect.center(),
            half: self.rect.size() / 2.0,
            angle: 0.0,
        }
        .grown(CUT_MARGIN)
    }
}

/// Lays out a shape's pivot names and ratios, here where text can be sized. Each gives way along
/// its push to the labels already placed, so a ratio never sits on a neighbour's.
fn layout_labels(
    painter: &Painter,
    screen: &Screen,
    style: &DrawingStyle,
    selected: bool,
    room: Rect,
) -> Vec<PlacedLabel> {
    let ppp = painter.ctx().pixels_per_point();
    let snap = |value: f32| (value * ppp).round() / ppp;
    let mut placed: Vec<PlacedLabel> = Vec::with_capacity(screen.labels.len());
    for (index, label) in screen
        .labels
        .iter()
        .enumerate()
        .filter(|(_, label)| selected || !label.on_select)
    {
        let galley = text_galley(painter, &label.text, &style.text, 600.0);
        let size = galley.size();
        let padding = match label.look {
            LabelLook::Pill | LabelLook::Ratio | LabelLook::Plate { .. } => vec2(6.0, 2.5),
            LabelLook::Plain | LabelLook::Ink(_) => vec2(1.0, 0.0),
        };
        let outer = size + padding * 2.0;
        let step = outer.y + LABEL_CLEARANCE;
        let rect_at = |tries: usize| {
            let along = tries as f32 * step;
            let center = label_rect(label, outer, along, room).center();
            Rect::from_center_size(pos2(snap(center.x), snap(center.y)), outer)
        };
        let mut rect = rect_at(0);
        for tries in 1..=LABEL_TRIES {
            if !placed.iter().any(|other| other.rect.intersects(rect)) {
                break;
            }
            rect = rect_at(tries);
        }
        placed.push(PlacedLabel {
            index,
            rect,
            galley,
        });
    }
    placed
}

/// A shape's pivot names and ratios, laid out by [`layout_labels`]. A chart pattern's sit on
/// plates in its line colour, in its text colour; a wave's are the text alone with a halo.
/// Returns where each was painted.
fn draw_labels(
    painter: &Painter,
    screen: &Screen,
    style: &DrawingStyle,
    placed: &[PlacedLabel],
) -> Vec<Rect> {
    let ppp = painter.ctx().pixels_per_point();
    let snap = |value: f32| (value * ppp).round() / ppp;
    let plate = series::color(style.stroke.color);
    let ink = series::color(style.text.color);
    let halo = theme::with_alpha_byte(theme::surface(), 210);
    for PlacedLabel {
        index,
        rect,
        galley,
    } in placed
    {
        let (rect, galley) = (*rect, galley.clone());
        let label = &screen.labels[*index];
        let size = galley.size();
        // egui anchors a galley at its alignment point, so it is moved back by where its
        // rectangle starts.
        let origin = pos2(
            snap(rect.center().x - size.x / 2.0),
            snap(rect.center().y - size.y / 2.0),
        ) - galley.rect.min.to_vec2();
        match label.look {
            LabelLook::Pill => {
                painter.rect_filled(rect, 4.0, plate);
            }
            LabelLook::Plate { fill, ink } => {
                painter.rect_filled(rect, 4.0, series::color(fill));
                painter.add(
                    TextShape::new(origin, galley, series::color(ink))
                        .with_override_text_color(series::color(ink)),
                );
                continue;
            }
            LabelLook::Ratio => {
                painter.rect(
                    rect,
                    4.0,
                    theme::with_alpha_byte(theme::surface(), 235),
                    Stroke::new(1.0, plate),
                    StrokeKind::Inside,
                );
            }
            LabelLook::Ink(color) => {
                let ink = series::color(color);
                for offset in [
                    vec2(-1.0, 0.0),
                    vec2(1.0, 0.0),
                    vec2(0.0, -1.0),
                    vec2(0.0, 1.0),
                ] {
                    painter.add(
                        TextShape::new(origin + offset, galley.clone(), ink)
                            .with_override_text_color(halo),
                    );
                }
                painter.add(TextShape::new(origin, galley, ink).with_override_text_color(ink));
                continue;
            }
            LabelLook::Plain => {
                for offset in [
                    vec2(-1.0, 0.0),
                    vec2(1.0, 0.0),
                    vec2(0.0, -1.0),
                    vec2(0.0, 1.0),
                ] {
                    painter.add(
                        TextShape::new(origin + offset, galley.clone(), ink)
                            .with_override_text_color(halo),
                    );
                }
            }
        }
        if label.look == LabelLook::Ratio {
            // The plate is the chart's own surface, so the text is the theme's, not the
            // drawing's (which is written for the plate of a pivot's name).
            painter.add(
                TextShape::new(origin, galley, theme::text_primary())
                    .with_override_text_color(theme::text_primary()),
            );
        } else {
            painter.galley(origin, galley, ink);
        }
    }
    placed.iter().map(|placed| placed.rect).collect()
}

/// The text a drawing shows: what its tool writes (a price) and then its own text.
fn shown_text(screen: &Screen, drawing: &Drawing) -> String {
    match (&screen.heading, drawing.text().trim().is_empty()) {
        (Some(heading), true) => heading.clone(),
        (Some(heading), false) => format!("{heading}\n{}", drawing.text()),
        (None, _) => drawing.text().to_owned(),
    }
}

/// The trend angle's mark: a level reference line from the left end, an arc up (or down) to the
/// line, and the angle in degrees beside it.
fn draw_angle(
    painter: &Painter,
    mark: super::shape::AngleMark,
    color: Color32,
    size: f32,
) -> Option<Rect> {
    let delta = mark.toward - mark.origin;
    let length = delta.length();
    if length < 12.0 {
        return None;
    }
    let faint = theme::with_alpha_byte(color, 150);
    // Up on screen is positive, as a rising line reads.
    let degrees = (-delta.y).atan2(delta.x).to_degrees();
    let reference = (length * 0.9).min(160.0).max(length.min(40.0));
    stroke_path(
        painter,
        &[mark.origin, mark.origin + vec2(reference, 0.0)],
        false,
        Stroke::new(1.0, faint),
        LineDash::Dashed,
    );
    let radius = (length * 0.45).clamp(14.0, 42.0);
    let sweep = delta.y.atan2(delta.x);
    let steps = 24;
    let arc: Vec<Pos2> = (0..=steps)
        .map(|step| {
            let t = sweep * step as f32 / steps as f32;
            mark.origin + vec2(t.cos(), t.sin()) * radius
        })
        .collect();
    painter.add(Shape::line(arc, Stroke::new(1.0, faint)));
    let middle = sweep / 2.0;
    Some(painter.text(
        mark.origin + vec2(middle.cos(), middle.sin()) * (radius + 6.0),
        Align2::LEFT_CENTER,
        format!("{degrees:.1}°"),
        FontId::proportional(size.min(13.0)),
        color,
    ))
}

/// Paints a price tag on the price axis, centred on `y`. `rect` is the chart with its axes,
/// `plot` the part inside them.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_price_tag(
    painter: &Painter,
    y: f32,
    price: f64,
    fill: Color32,
    rect: Rect,
    plot: Rect,
    proj: &Projection,
    style: &CanvasStyle,
) {
    let half = style.tag_half_height();
    // On the axis it reads as the axis does (a change in Percent), while the drawing stays
    // anchored to the real price.
    let label = proj.scale.tag_label(proj.format, price);
    let area = price_text::axis_tag(
        painter,
        (plot.right(), rect.right()),
        (y - half, y + half),
        &[&label],
        &style.price_font(),
    );
    painter.rect_filled(area, 3.0, fill);
    price_text::paint(
        painter,
        area.center(),
        Align2::CENTER_CENTER,
        &label,
        style.price_font(),
        price_text::on_color(fill),
    );
}

/// Tints the stretches of the axes between a selected drawing's points. `area` is the pane's
/// plot, whose height the price axis' stretch keeps to.
pub(super) fn paint_axis_band(
    painter: &Painter,
    band: super::shape::AxisBand,
    rect: Rect,
    plot: Rect,
    area: Rect,
    style: &CanvasStyle,
) {
    let fill = theme::with_alpha_byte(series::color(band.color), 48);
    if let Some((top, bottom)) = band.prices {
        let stretch = Rect::from_min_max(pos2(plot.right(), top), pos2(rect.right(), bottom));
        let column = Rect::from_x_y_ranges(plot.right()..=rect.right(), area.y_range());
        if stretch.intersects(column) {
            painter.rect_filled(stretch.intersect(column), 0.0, fill);
        }
    }
    if let Some((left, right)) = band.times {
        let axis_top = rect.bottom() - style.time_axis_height();
        let stretch = Rect::from_min_max(pos2(left, axis_top), pos2(right, rect.bottom()));
        let row = Rect::from_x_y_ranges(plot.x_range(), axis_top..=rect.bottom());
        if stretch.intersects(row) {
            painter.rect_filled(stretch.intersect(row), 0.0, fill);
        }
    }
}

/// What marks a selected or hovered freehand stroke: it has no handles, so its bounds are
/// outlined (dashed while selected, faint while hovered).
fn paint_stroke_frame(painter: &Painter, bounds: Rect, color: Color32, emphasis: Emphasis) {
    let corners = [
        bounds.left_top(),
        bounds.right_top(),
        bounds.right_bottom(),
        bounds.left_bottom(),
        bounds.left_top(),
    ];
    if emphasis.selected {
        painter.extend(Shape::dashed_line(
            &corners,
            Stroke::new(1.0, color.to_opaque()),
            4.0,
            3.0,
        ));
    } else if emphasis.emphasized {
        painter.add(Shape::line(
            corners.to_vec(),
            Stroke::new(1.0, theme::with_alpha_byte(color, 90)),
        ));
    }
}

/// The handles of a selected or hovered drawing, on a chart painted `backdrop`.
pub(super) fn paint_handles(painter: &Painter, screen: &Screen, backdrop: Backdrop) {
    for spot in &screen.handles {
        let glyph = if spot.side {
            HandleGlyph::Side
        } else {
            HandleGlyph::Point
        };
        let under = backdrop.at(spot.pos.y);
        render::draw_handle(painter, spot.pos, glyph, spot.control, under);
    }
}

/// The frame around a locked drawing that is selected or hovered: it has no handles to show it.
pub(super) fn paint_locked_frame(painter: &Painter, bounds: Rect, backdrop: Backdrop) {
    painter.rect_stroke(
        bounds,
        2.0,
        Stroke::new(1.0, render::mark_color(backdrop.at(bounds.center().y))),
        StrokeKind::Outside,
    );
}

/// The gap between the two start/end date chips in the plot's foot row.
const TIME_CHIP_GAP: f32 = 2.0;

/// The padding inside each date chip, left and right of the text.
const TIME_CHIP_PADDING: f32 = 6.0;
/// The height of each date chip.
const TIME_CHIP_HEIGHT: f32 = 18.0;

/// The chip width that [`time_chip_rects`] would use for `from_ms`/`to_ms`: the wider of the two
/// rendered labels plus padding. Used to pin the chip width while a drag retimes the ends, so
/// the chip does not pulse as the text changes.
pub(super) fn chip_width_for_times(
    painter: &Painter,
    style: &CanvasStyle,
    time_text: &dyn Fn(i64) -> String,
    from_ms: i64,
    to_ms: i64,
) -> f32 {
    let chip_padding = TIME_CHIP_PADDING;
    let ink = Color32::WHITE;
    let from_words = painter.layout_no_wrap(time_text(from_ms), style.time_font(), ink);
    let to_words = painter.layout_no_wrap(time_text(to_ms), style.time_font(), ink);
    from_words.size().x.max(to_words.size().x) + 2.0 * chip_padding
}

/// The rectangles of the two start/end date chips, computed but not painted. `from_x`/`to_x`
/// are the chip centres before separation; when the chips would overlap they move outward
/// symmetrically (at most twice) so they stay centred about their midpoint. Each chip is kept
/// whole inside `plot` horizontally.
pub(super) fn time_chip_rects(plot: Rect, from_x: f32, to_x: f32, width: f32) -> (Rect, Rect) {
    let half = width / 2.0;
    let chip_y = plot.bottom() - TIME_CHIP_GAP - TIME_CHIP_HEIGHT;

    let mut from_center = from_x;
    let mut to_center = to_x;
    let mut from_rect =
        Rect::from_center_size(pos2(from_center, chip_y), vec2(width, TIME_CHIP_HEIGHT));
    let mut to_rect =
        Rect::from_center_size(pos2(to_center, chip_y), vec2(width, TIME_CHIP_HEIGHT));
    // Symmetric outward separation: from moves left, to moves right by the same delta, at most
    // twice, so the centre stays put and the chips never overlap.
    for _ in 0..2 {
        if from_rect.right() > to_rect.left() {
            let overlap = from_rect.right() - to_rect.left();
            let delta = overlap / 2.0 + TIME_CHIP_GAP;
            from_center -= delta;
            to_center += delta;
            from_rect =
                Rect::from_center_size(pos2(from_center, chip_y), vec2(width, TIME_CHIP_HEIGHT));
            to_rect =
                Rect::from_center_size(pos2(to_center, chip_y), vec2(width, TIME_CHIP_HEIGHT));
        } else {
            break;
        }
    }

    // Keep each chip whole inside the plot horizontally.
    from_center = keep_within(from_center, plot.left() + half, plot.right() - half);
    to_center = keep_within(to_center, plot.left() + half, plot.right() - half);
    (
        Rect::from_center_size(pos2(from_center, chip_y), vec2(width, TIME_CHIP_HEIGHT)),
        Rect::from_center_size(pos2(to_center, chip_y), vec2(width, TIME_CHIP_HEIGHT)),
    )
}

/// Arguments for [`paint_time_chips`]: one start/end date chip each, painted in the plot's foot
/// row beside the navigation buttons, clear of the time-axis band's highlight. `frozen_width`,
/// when set, pins the chip width while a drag retimes the ends, so the chip does not pulse as
/// the date/time text changes.
pub(super) struct TimeChipArgs<'a> {
    pub plot: Rect,
    pub from_x: f32,
    pub from_time_ms: i64,
    pub from_color: Color32,
    pub to_x: f32,
    pub to_time_ms: i64,
    pub to_color: Color32,
    pub style: &'a CanvasStyle,
    pub time_text: &'a dyn Fn(i64) -> String,
    pub frozen_width: Option<f32>,
}

/// The start/end date chips of a selected drawing's time span: painted in the plot's foot row
/// beside the navigation buttons, clear of the time-axis band's highlight. Returns the painted
/// chip rectangles so the navigation group can keep clear of them.
pub(super) fn paint_time_chips(painter: &Painter, args: &TimeChipArgs<'_>) -> (Rect, Rect) {
    let chip_padding = TIME_CHIP_PADDING;

    let from_fill = args.from_color;
    let to_fill = args.to_color;
    let from_ink = price_text::on_color(from_fill);
    let to_ink = price_text::on_color(to_fill);

    let from_words = painter.layout_no_wrap(
        (args.time_text)(args.from_time_ms),
        args.style.time_font(),
        from_ink,
    );
    let to_words = painter.layout_no_wrap(
        (args.time_text)(args.to_time_ms),
        args.style.time_font(),
        to_ink,
    );
    let width = args
        .frozen_width
        .unwrap_or_else(|| from_words.size().x.max(to_words.size().x) + 2.0 * chip_padding);

    let (from_rect, to_rect) = time_chip_rects(args.plot, args.from_x, args.to_x, width);

    painter.rect_filled(from_rect, 3.0, from_fill);
    painter.rect_filled(to_rect, 3.0, to_fill);
    painter.galley(
        from_rect.center() - from_words.size() / 2.0,
        from_words,
        from_ink,
    );
    painter.galley(to_rect.center() - to_words.size() / 2.0, to_words, to_ink);
    (from_rect, to_rect)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::chart::canvas::CanvasStyle;
    use eframe::egui::{Context, RawInput};

    fn style() -> CanvasStyle {
        CanvasStyle::resolve(&Default::default())
    }

    fn painted_chip_rects(centres: [f32; 2]) -> (Rect, Rect) {
        let ctx = Context::default();
        let plot = Rect::from_min_max(Pos2::ZERO, Pos2::new(400.0, 300.0));
        let time_text = |_| "14 Nov '23   22:13".to_owned();
        let mut output = ctx.run_ui(RawInput::default(), |ui| {
            let style = style();
            super::paint_time_chips(
                ui.painter(),
                &super::TimeChipArgs {
                    plot,
                    from_x: centres[0],
                    from_time_ms: 1_700_000_000_000,
                    from_color: Color32::RED,
                    to_x: centres[1],
                    to_time_ms: 1_700_000_000_000 + 3_600_000,
                    to_color: Color32::BLUE,
                    style: &style,
                    time_text: &time_text,
                    frozen_width: None,
                },
            );
        });
        output.textures_delta.clear();
        let painted = output
            .shapes
            .iter()
            .filter_map(|clipped| {
                if let eframe::egui::Shape::Rect(shape) = &clipped.shape {
                    Some(shape.rect)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        assert_eq!(painted.len(), 2, "two chips painted");
        (painted[0], painted[1])
    }

    #[test]
    fn well_separated_time_chips_do_not_move() {
        let (a, b) = painted_chip_rects([50.0, 350.0]);
        assert!(!a.intersects(b), "chips do not overlap");
        assert!((a.center().x - 50.0).abs() < 1.0, "left chip stays put");
        assert!((b.center().x - 350.0).abs() < 1.0, "right chip stays put");
    }

    #[test]
    fn overlapping_time_chips_separate_symmetrically() {
        let (a, b) = painted_chip_rects([100.0, 120.0]);
        assert!(!a.intersects(b), "overlapping chips are separated");
        // Symmetric about the original midpoint (100 + 120) / 2 = 110.
        let mid = (a.center().x + b.center().x) / 2.0;
        assert!(
            (mid - 110.0).abs() < 2.0,
            "separation stays symmetric: {mid}"
        );
        // Both chips stay inside the plot horizontally.
        let plot = Rect::from_min_max(Pos2::ZERO, Pos2::new(400.0, 300.0));
        assert!(plot.contains_rect(a));
        assert!(plot.contains_rect(b));
    }

    #[test]
    fn time_chip_rects_are_returned_for_navigation_to_avoid() {
        let plot = Rect::from_min_max(Pos2::ZERO, Pos2::new(400.0, 300.0));
        let (from, to) = super::time_chip_rects(plot, 50.0, 350.0, 100.0);
        assert!(!from.intersects(to));
        assert!((from.center().x - 50.0).abs() < 1.0);
        assert!((to.center().x - 350.0).abs() < 1.0);
        assert!(plot.contains_rect(from));
        assert!(plot.contains_rect(to));
    }

    #[test]
    fn time_chip_rects_separate_overlapping_chips() {
        let plot = Rect::from_min_max(Pos2::ZERO, Pos2::new(400.0, 300.0));
        let (from, to) = super::time_chip_rects(plot, 100.0, 120.0, 40.0);
        assert!(!from.intersects(to));
        let mid = (from.center().x + to.center().x) / 2.0;
        assert!((mid - 110.0).abs() < 2.0);
        assert!(plot.contains_rect(from));
        assert!(plot.contains_rect(to));
    }

    #[test]
    fn time_chip_rects_stay_inside_plot_at_edges() {
        let plot = Rect::from_min_max(Pos2::ZERO, Pos2::new(400.0, 300.0));
        let (from, to) = super::time_chip_rects(plot, 0.0, 400.0, 100.0);
        assert!(plot.contains_rect(from));
        assert!(plot.contains_rect(to));
    }

    #[test]
    fn chip_width_for_times_is_stable_across_retiming() {
        use std::cell::Cell;
        let ctx = Context::default();
        let time_text = |ms| format!("{ms}");
        let width = Cell::new(0.0);
        let mut output = ctx.run_ui(RawInput::default(), |ui| {
            let style = style();
            width.set(super::chip_width_for_times(
                ui.painter(),
                &style,
                &time_text,
                1_700_000_000_000,
                1_700_000_000_000 + 3_600_000,
            ));
        });
        output.textures_delta.clear();
        let width_again = Cell::new(0.0);
        let mut output = ctx.run_ui(RawInput::default(), |ui| {
            let style = style();
            width_again.set(super::chip_width_for_times(
                ui.painter(),
                &style,
                &time_text,
                1_700_000_000_000,
                1_700_000_000_000 + 3_600_000,
            ));
        });
        output.textures_delta.clear();
        assert!(
            (width.get() - width_again.get()).abs() < 0.01,
            "frozen width is stable: {} vs {}",
            width.get(),
            width_again.get()
        );
    }

    #[test]
    fn paint_time_chips_uses_frozen_width_instead_of_retimed_text() {
        let ctx = Context::default();
        let plot = Rect::from_min_max(Pos2::ZERO, Pos2::new(400.0, 300.0));
        let time_text = |_| "a long date string that would make a wide chip".to_owned();
        let short = |_| "short".to_owned();
        let auto_width = {
            let mut output = ctx.run_ui(RawInput::default(), |ui| {
                let style = style();
                super::paint_time_chips(
                    ui.painter(),
                    &super::TimeChipArgs {
                        plot,
                        from_x: 100.0,
                        from_time_ms: 0,
                        from_color: Color32::RED,
                        to_x: 300.0,
                        to_time_ms: 0,
                        to_color: Color32::BLUE,
                        style: &style,
                        time_text: &time_text,
                        frozen_width: None,
                    },
                );
            });
            output.textures_delta.clear();
            let mut rects = output.shapes.iter().filter_map(|s| {
                if let eframe::egui::Shape::Rect(shape) = &s.shape {
                    Some(shape.rect.width())
                } else {
                    None
                }
            });
            rects.next().expect("first chip")
        };
        let frozen_width = {
            let mut output = ctx.run_ui(RawInput::default(), |ui| {
                let style = style();
                super::paint_time_chips(
                    ui.painter(),
                    &super::TimeChipArgs {
                        plot,
                        from_x: 100.0,
                        from_time_ms: 0,
                        from_color: Color32::RED,
                        to_x: 300.0,
                        to_time_ms: 0,
                        to_color: Color32::BLUE,
                        style: &style,
                        time_text: &short,
                        frozen_width: Some(60.0),
                    },
                );
            });
            output.textures_delta.clear();
            let mut rects = output.shapes.iter().filter_map(|s| {
                if let eframe::egui::Shape::Rect(shape) = &s.shape {
                    Some(shape.rect.width())
                } else {
                    None
                }
            });
            rects.next().expect("first chip")
        };
        assert!(
            (frozen_width - 60.0).abs() < 0.5,
            "frozen width: {frozen_width}"
        );
        assert!(
            auto_width > frozen_width,
            "auto width {auto_width} exceeds frozen width"
        );
    }
}
