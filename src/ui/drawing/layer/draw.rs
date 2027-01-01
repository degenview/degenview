//! Painting a drawing's screen shape: fill, strokes, glyphs, text, statistics and
//! handles. Colours come from the drawing's own style; nothing here reads the theme except the
//! neutral plates behind labels and the handle faces.

use super::Projection;
use super::edit::Part;
use super::shape::{
    CardDraw, Ink, LabelLook, LabelPlace, Own, PictureDraw, PivotLabel, Screen, Styled, TextPlace,
};
use crate::i18n::tr;
use crate::model::Drawing;
use crate::model::chart::kind::LineDash;
use crate::model::drawings::style::{
    DrawingStyle, HorizontalAlign, StatsPosition, TextOrientation, TextStyle, VerticalAlign,
};
use crate::ui::chart::canvas::{Backdrop, CanvasStyle};
use crate::ui::chart::canvas::{dash_pattern, dashed};
use crate::ui::chart::price_text;
use crate::ui::drawing::geometry as geo;
use crate::ui::drawing::geometry::line as lines;
use crate::ui::drawing::render::{self, ArrowReadout, HandleGlyph};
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

    /// Whether `area` has a point of the (turned) box.
    pub(super) fn meets(&self, area: Rect) -> bool {
        let (sin, cos) = self.angle.sin_cos();
        let half = self.size / 2.0;
        let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(x, y)| {
            let (x, y) = (x * half.x, y * half.y);
            self.center + vec2(x * cos - y * sin, x * sin + y * cos)
        });
        crate::ui::drawing::geometry::polyline_meets_rect(&corners, true, area)
            || self.contains(area.center(), 0.0)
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

/// Where a drawing's words were last painted: they pick the drawing too, and only the painter can
/// size them.
#[derive(Default)]
pub(super) struct Painted {
    /// Its text, in its text place.
    pub text: Option<TextBox>,
    /// Its labels and statistics.
    pub plates: Vec<Rect>,
}

impl Painted {
    pub(super) fn contains(&self, point: Pos2) -> bool {
        self.plates.iter().any(|plate| plate.contains(point))
            || self.text.is_some_and(|text| text.contains(point, 0.0))
    }

    /// Whether `area` has a point of any of it.
    pub(super) fn meets(&self, area: Rect) -> bool {
        self.plates.iter().any(|plate| plate.intersects(area))
            || self.text.is_some_and(|text| text.meets(area))
    }
}

/// Paints one projected drawing. `painter` is already clipped to the plot.
pub(super) fn paint(
    painter: &Painter,
    screen: &Screen,
    drawing: &Drawing,
    proj: &Projection,
    emphasis: Emphasis,
    textures: &mut Textures,
) -> Painted {
    let Some(style) = drawing.style() else {
        return Painted::default();
    };
    let canvas = Canvas {
        painter,
        screen,
        drawing,
        style,
        proj,
        emphasis,
        color: series::color(style.stroke.color),
    };
    match &screen.own {
        Own::Picture(picture) => canvas.picture(picture, textures),
        Own::Card(card) => canvas.card(card, textures),
        Own::Freehand(ink) => canvas.freehand(ink),
        _ => return canvas.figure(),
    }
    Painted::default()
}

/// One drawing being painted: what every step of it reads.
struct Canvas<'a> {
    painter: &'a Painter,
    screen: &'a Screen,
    drawing: &'a Drawing,
    style: &'a DrawingStyle,
    proj: &'a Projection<'a>,
    emphasis: Emphasis,
    /// The colour of its stroke.
    color: Color32,
}

impl Canvas<'_> {
    fn picture(&self, picture: &PictureDraw, textures: &mut Textures) {
        draw_picture(
            self.painter,
            textures,
            picture.rect,
            &picture.asset,
            &picture.name,
            picture.opacity,
        );
        self.content_frame(picture.rect, 0.0);
    }

    fn card(&self, card: &CardDraw, textures: &mut Textures) {
        let avatar = card
            .card
            .meta
            .as_ref()
            .and_then(|meta| meta.avatar.as_deref())
            .and_then(|asset| textures.get(self.painter, asset));
        // The line to the post's candle goes under the card, so it meets the card's edge.
        for styled in &self.screen.styled {
            self.styled_line(styled, &[]);
        }
        self.discs();
        crate::ui::drawing::content::card::paint(self.painter, card.rect, &card.card, 1.0, avatar);
        self.content_frame(card.rect, 8.0);
    }

    /// The frame around a picture or a card that is selected, or fainter when it is hovered.
    fn content_frame(&self, rect: Rect, corner: f32) {
        let alpha = match self.emphasis {
            Emphasis { selected: true, .. } => 255,
            Emphasis {
                emphasized: true, ..
            } => 160,
            _ => return,
        };
        self.painter.rect_stroke(
            rect,
            corner,
            Stroke::new(1.0, theme::with_alpha_byte(crate::ui::kit::ACCENT, alpha)),
            StrokeKind::Outside,
        );
    }

    fn freehand(&self, ink: &Ink) {
        match ink {
            Ink::Mesh(mesh) => {
                self.painter.add(Shape::mesh(mesh.clone()));
            }
            Ink::Mask { mask, texture } => {
                let texture = texture.get_or_init(|| self.mask_texture(mask));
                self.painter.image(
                    texture.id(),
                    mask.rect(),
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
        }
        paint_stroke_frame(self.painter, self.screen.bounds, self.color, self.emphasis);
    }

    fn mask_texture(&self, mask: &geo::StrokeMask) -> egui::TextureHandle {
        let [r, g, b, a] = self.style.stroke.color;
        let pixels: Vec<Color32> = mask
            .coverage
            .iter()
            .map(|coverage| {
                let alpha = (u32::from(a) * u32::from(*coverage) + 127) / 255;
                Color32::from_rgba_unmultiplied(r, g, b, alpha as u8)
            })
            .collect();
        self.painter.ctx().load_texture(
            "drawing-stroke",
            egui::ColorImage::new(mask.size, pixels),
            egui::TextureOptions::LINEAR,
        )
    }

    /// Every other drawing, from the bottom up.
    fn figure(&self) -> Painted {
        let mut plates = Vec::new();
        self.regions();
        self.open_note();
        self.frames();
        self.table();
        // Text and level labels are laid out before any line is stroked: a line is kept out of the
        // room of the text that sits on it, which only the laid-out text knows.
        let labels = self.layout_labels();
        let shown = shown_in_place(self.screen, self.drawing, self.style, self.emphasis);
        self.strokes(&labels, shown.as_ref());
        self.marks();
        self.guides();
        self.line_notes(&mut plates);
        plates.extend(draw_labels(self.painter, self.screen, self.style, &labels));
        if let Some(ends) = self.screen.line().and_then(|line| line.ends) {
            self.end_prices(ends, &mut plates);
            self.statistics(ends, &mut plates);
        }
        Painted {
            text: shown.and_then(|shown| self.text(&shown)),
            plates,
        }
    }

    /// The filled parts, under everything.
    fn regions(&self) {
        let meshes = &self.screen.meshes;
        let under = (meshes.bands.iter())
            .chain(&meshes.shades)
            .chain(&meshes.boxes);
        for mesh in under {
            self.painter.add(Shape::mesh(mesh.clone()));
        }
        for candle in self.screen.candles() {
            paint_candle(self.painter, candle);
        }
        if let Some(mesh) = &meshes.fill {
            self.painter.add(Shape::mesh(mesh.clone()));
        }
    }

    /// The background and border of a note that opens from its marker.
    fn open_note(&self) {
        if let Some(popup) = self.screen.popup().filter(|_| self.emphasis.open) {
            if let Some(mesh) = &popup.mesh {
                self.painter.add(Shape::mesh(mesh.clone()));
            }
            self.border(&popup.outline, true);
        }
    }

    /// `path` in the drawing's border, if it has one.
    fn border(&self, path: &[Pos2], closed: bool) {
        let border = &self.style.border;
        if border.enabled {
            let stroke = Stroke::new(border.width, series::color(border.color));
            stroke_path(self.painter, path, closed, stroke, border.dash);
        }
    }

    fn frames(&self) {
        for frame in &self.screen.frames {
            self.border(frame, true);
            if !self.style.border.enabled && self.emphasis.emphasized {
                // A box without a border still shows how far it reaches while it is hovered or
                // selected.
                let stroke = Stroke::new(1.0, theme::with_alpha_byte(self.color, 120));
                stroke_path(self.painter, frame, true, stroke, LineDash::Solid);
            }
        }
    }

    /// A table's grid, its cells' texts, the selected cell and the border about to be dragged.
    fn table(&self) {
        let Some(table) = self.screen.table() else {
            return;
        };
        for rule in &table.rules {
            self.border(rule, false);
        }
        for (cell, text) in &table.cell_texts {
            // A cell never spills into its neighbours.
            let inside = cell.shrink(0.5).intersect(self.painter.clip_rect());
            let clipped = self.painter.with_clip_rect(inside);
            let place = TextPlace::Inside(*cell);
            draw_text(&clipped, place, text, &self.style.text, false);
        }
        if let Some((row, column)) = self.emphasis.cell
            && let Some(cell) = table.grid.cell_rect(row, column)
        {
            let stroke = Stroke::new(2.0, crate::ui::kit::ACCENT);
            self.painter
                .rect_stroke(cell, 0.0, stroke, StrokeKind::Inside);
        }
        if let Some(part) = self.emphasis.divider
            && let Some(divider) = table.dividers.iter().find(|divider| divider.part == part)
        {
            let stroke = Stroke::new(2.5, crate::ui::kit::ACCENT);
            self.painter.line_segment([divider.a, divider.b], stroke);
        }
    }

    fn layout_labels(&self) -> Vec<PlacedLabel> {
        // The plot reaches under the chart's header, which is painted over it: a note has the room
        // below.
        let mut room = self.painter.clip_rect();
        room.min.y = room.min.y.max(self.proj.header_bottom);
        layout_labels(
            self.painter,
            self.screen,
            self.style,
            self.emphasis.selected,
            room,
        )
    }

    /// The lines, each kept out of the room of the words set on it, and the solid parts.
    fn strokes(&self, labels: &[PlacedLabel], shown: Option<&Shown>) {
        let words = shown.and_then(|shown| shown.room_on_line(self.painter, self.screen));
        for (index, styled) in self.screen.styled.iter().enumerate() {
            let on_this = (labels.iter())
                .filter(|placed| self.screen.labels[placed.index].on_lines.contains(&index));
            let rooms: Vec<lines::Turned> = words
                .into_iter()
                .chain(on_this.map(PlacedLabel::room))
                .collect();
            self.styled_line(styled, &rooms);
        }
        let stroke = Stroke::new(self.style.stroke.width, self.color);
        let dash = self.style.stroke.dash;
        for path in &self.screen.lines {
            stroke_around(self.painter, path, stroke, dash, words.as_slice());
        }
        for path in &self.screen.outlines {
            stroke_path(self.painter, path, true, stroke, dash);
        }
        for solid in &self.screen.solids {
            self.painter
                .add(Shape::mesh(geo::fill_mesh(solid, self.color)));
            // The outline antialiases the mesh's edge.
            let edge = Stroke::new(1.0, self.color);
            stroke_path(self.painter, solid, true, edge, LineDash::Solid);
        }
    }

    fn styled_line(&self, styled: &Styled, rooms: &[lines::Turned]) {
        let stroke = Stroke::new(styled.width, series::color(styled.color));
        stroke_around(self.painter, &styled.path, stroke, styled.dash, rooms);
    }

    /// The dots, discs and the emoji that sit on the lines.
    fn marks(&self) {
        let painter = self.painter;
        if let Some(dot) = self.screen.line().and_then(|line| line.middle_dot) {
            painter.circle_filled(dot, (self.style.stroke.width + 2.0).max(3.0), self.color);
        }
        let note = self.screen.note();
        if let Some((center, radius)) = note.and_then(|note| note.stud) {
            painter.circle_filled(center, radius, Color32::WHITE);
        }
        self.discs();
        if let Some((center, glyph, size)) = note.and_then(|note| note.glyph) {
            let font = FontId::proportional(size);
            painter.text(center, Align2::CENTER_CENTER, glyph, font, Color32::WHITE);
        }
    }

    fn discs(&self) {
        for (center, radius, fill) in &self.screen.discs {
            self.painter
                .circle_filled(*center, *radius, series::color(*fill));
        }
    }

    fn guides(&self) {
        if !self.emphasis.selected {
            return;
        }
        let stroke = Stroke::new(1.0, theme::with_alpha_byte(self.color, 160));
        for guide in &self.screen.guides {
            self.painter
                .add(Shape::dashed_line(guide, stroke, 4.0, 3.0));
        }
    }

    /// What a line or channel says about itself: its angle, the prices at its ends, Pearson's R.
    fn line_notes(&self, plates: &mut Vec<Rect>) {
        let Some(line) = self.screen.line() else {
            return;
        };
        if let Some(mark) = line.angle {
            plates.extend(draw_angle(
                self.painter,
                mark,
                self.color,
                self.style.text.size,
            ));
        }
        for label in &line.end_labels {
            let align = if label.outward.x.abs() >= label.outward.y.abs() {
                side_align(label.outward)
            } else if label.outward.y < 0.0 {
                Align2::CENTER_BOTTOM
            } else {
                Align2::CENTER_TOP
            };
            let at = label.at + label.outward * 8.0;
            plates.extend(self.price_card(at, align, label.price));
        }
        if let Some(readout) = &line.readout {
            plates.push(self.painter.text(
                readout.at + vec2(-4.0, 6.0),
                Align2::RIGHT_TOP,
                &readout.text,
                FontId::proportional(11.0),
                self.color,
            ));
        }
    }

    fn price_card(&self, at: Pos2, align: Align2, price: f64) -> Option<Rect> {
        let text = [self.proj.format.format(price)];
        label_card(self.painter, at, align, &text, self.color)
    }

    /// The prices beside the two ends of a line with statistics.
    fn end_prices(&self, (start, end): (Pos2, Pos2), plates: &mut Vec<Rect>) {
        if !self.style.price_labels {
            return;
        }
        let anchors = self.drawing.anchors();
        for (point, other, anchor) in [(start, end, anchors[0]), (end, start, anchors[1])] {
            let away = (point - other).normalized();
            let direction = if away.x.is_finite() {
                away
            } else {
                vec2(1.0, 0.0)
            };
            let at = point + direction * 8.0;
            plates.extend(self.price_card(at, side_align(direction), anchor.price));
        }
    }

    /// The statistics of a line or an arrow, while it is selected or when they always show.
    fn statistics(&self, (start, end): (Pos2, Pos2), plates: &mut Vec<Rect>) {
        let stats = &self.style.stats;
        if !stats.any() || !(self.emphasis.selected || stats.always_show) {
            return;
        }
        let anchors = self.drawing.anchors();
        let (first, second) = (anchors[0], anchors[1]);
        let times = &self.proj.times;
        let readout = ArrowReadout::new(
            first.price,
            second.price,
            times.bars_between(first.time_ms, second.time_ms),
            (times.index_of(second.time_ms) - times.index_of(first.time_ms)) as i64,
            (second.time_ms - first.time_ms) / 1000,
            start,
            end,
        );
        let at = match stats.position {
            StatsPosition::Left => start,
            StatsPosition::Center => start.lerp(end, 0.5),
            StatsPosition::Right => end,
        };
        // Beside the line, on the side away from the text, so the two never collide.
        let (offset, align) = if end.y <= start.y {
            (vec2(0.0, 14.0), Align2::CENTER_TOP)
        } else {
            (vec2(0.0, -14.0), Align2::CENTER_BOTTOM)
        };
        let lines = readout.lines(stats, self.proj.format);
        plates.extend(label_card(
            self.painter,
            at + offset,
            align,
            &lines,
            self.color,
        ));
    }

    fn text(&self, shown: &Shown) -> Option<TextBox> {
        // A note that opens from a marker is cut to its box, which is held on the plot.
        let clipped;
        let painter = match self.screen.popup() {
            Some(popup) => {
                let inside = popup.rect.intersect(self.painter.clip_rect());
                clipped = self.painter.with_clip_rect(inside);
                &clipped
            }
            None => self.painter,
        };
        draw_text(
            painter,
            shown.place,
            &shown.words,
            &shown.style,
            self.style.middle_line.enabled,
        )
    }
}

/// A plate pushed along `direction` from its point, on the side it is pushed to.
fn side_align(direction: Vec2) -> Align2 {
    if direction.x >= 0.0 {
        Align2::LEFT_CENTER
    } else {
        Align2::RIGHT_CENTER
    }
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
    if screen.popup().is_some() && !emphasis.open {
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
        if self.faint || self.words.trim().is_empty() || screen.popup().is_some() {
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

/// A shape's pivot names and ratios, laid out by [`layout_labels`]: each the text once, on the
/// plate its look gives it or straight on the chart, as TradingView writes a level's. Never fake
/// an outline with copies of the text: it thickens every glyph and reads as an embossed edge on a
/// canvas that is not the theme's colour. Returns where each was painted.
fn draw_labels(
    painter: &Painter,
    screen: &Screen,
    style: &DrawingStyle,
    placed: &[PlacedLabel],
) -> Vec<Rect> {
    let ppp = painter.ctx().pixels_per_point();
    let snap = |value: f32| (value * ppp).round() / ppp;
    let plate = series::color(style.stroke.color);
    let text_color = series::color(style.text.color);
    for PlacedLabel {
        index,
        rect,
        galley,
    } in placed
    {
        let (rect, galley) = (*rect, galley.clone());
        let size = galley.size();
        // egui anchors a galley at its alignment point, so it is moved back by where its
        // rectangle starts.
        let origin = pos2(
            snap(rect.center().x - size.x / 2.0),
            snap(rect.center().y - size.y / 2.0),
        ) - galley.rect.min.to_vec2();
        let ink = match screen.labels[*index].look {
            LabelLook::Pill => {
                painter.rect_filled(rect, 4.0, plate);
                text_color
            }
            LabelLook::Plate { fill, ink } => {
                painter.rect_filled(rect, 4.0, series::color(fill));
                series::color(ink)
            }
            LabelLook::Ratio => {
                painter.rect(
                    rect,
                    4.0,
                    theme::with_alpha_byte(theme::surface(), 235),
                    Stroke::new(1.0, plate),
                    StrokeKind::Inside,
                );
                // The plate is the chart's own surface, so the text is the theme's, not the
                // drawing's (which is written for the plate of a pivot's name).
                theme::text_primary()
            }
            LabelLook::Ink(color) => series::color(color),
            LabelLook::Plain => text_color,
        };
        painter.add(TextShape::new(origin, galley, ink).with_override_text_color(ink));
    }
    placed.iter().map(|placed| placed.rect).collect()
}

/// The text a drawing shows: what its tool writes (a price) and then its own text.
fn shown_text(screen: &Screen, drawing: &Drawing) -> String {
    let heading = screen.note().and_then(|note| note.heading.as_ref());
    match (heading, drawing.text().trim().is_empty()) {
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
