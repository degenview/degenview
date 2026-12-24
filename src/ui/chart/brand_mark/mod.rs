//! The DegenView mark in the bottom-left corner of a chart's lowest pane, where TradingView sets
//! its own logo: the app icon in a circle and the name beside it, faint.
//!
//! It is part of the pane, not of the card: it is painted over the pane's grid, bars, indicators
//! and scripts, and in the price chart over the drawings and the event markers too (it never moves
//! for them); the header, the legend and the crosshair stand over it. It never takes a click. The icon, the ink and the
//! round picture are shared with the Styled snapshot's mark, which stands in its title strip.

use crate::ui::chart::canvas::CanvasStyle;
use crate::ui::kit::{self, SEMIBOLD};
use eframe::egui::{
    self, Color32, ColorImage, CornerRadius, Painter, Pos2, Rect, TextureOptions, epaint, pos2,
    vec2,
};
use std::sync::{Arc, OnceLock};

#[cfg(test)]
mod tests;

/// The mark's picture: the application's icon.
const APP_ICON: &[u8] = include_bytes!("../../../../assets/brand/app_icon.png");

/// The mark's height, and how far it stands from the pane's left and bottom edges, in points.
const HEIGHT: f32 = 22.0;
const INSET: f32 = 10.0;
/// The name's size and the gap after the icon, as shares of the mark's height.
const NAME_SHARE: f32 = 0.62;
const GAP_SHARE: f32 = 0.4;
/// The least height a pane has for the mark: under it the mark would stand on the legend row at
/// the pane's top.
const MIN_PANE_HEIGHT: f32 = 3.0 * HEIGHT;
/// How much of its colour the mark keeps.
const OPACITY: f32 = 0.7;

/// The icon, decoded once.
fn app_icon() -> &'static Arc<ColorImage> {
    static ICON: OnceLock<Arc<ColorImage>> = OnceLock::new();
    ICON.get_or_init(|| {
        let decoded = image::load_from_memory_with_format(APP_ICON, image::ImageFormat::Png)
            .expect("the application icon is a PNG")
            .to_rgba8();
        let size = [decoded.width() as usize, decoded.height() as usize];
        Arc::new(ColorImage::from_rgba_unmultiplied(size, decoded.as_raw()))
    })
}

/// The icon as a texture of `ctx`, uploaded once and kept with it: the mark is painted on every
/// frame of every chart.
pub(in crate::ui) fn icon_texture(ctx: &egui::Context) -> egui::TextureId {
    let key = egui::Id::unique("degenview-app-icon-texture");
    // Not loaded inside `data_mut`: the texture manager is behind the same lock.
    if let Some(texture) = ctx.data(|data| data.get_temp::<egui::TextureHandle>(key)) {
        return texture.id();
    }
    let texture = ctx.load_texture(
        "degenview-app-icon",
        egui::ImageData::Color(Arc::clone(app_icon())),
        TextureOptions::LINEAR,
    );
    let id = texture.id();
    ctx.data_mut(|data| data.insert_temp(key, texture));
    id
}

/// Text that reads on `fill`: near black on a light canvas, near white on a dark one.
pub(in crate::ui) fn ink_on(fill: Color32) -> Color32 {
    let luminance = (0.2126 * f32::from(fill.r())
        + 0.7152 * f32::from(fill.g())
        + 0.0722 * f32::from(fill.b()))
        / 255.0;
    if luminance > 0.55 {
        Color32::from_rgb(0x14, 0x17, 0x1c)
    } else {
        Color32::from_rgb(0xf4, 0xf6, 0xf8)
    }
}

/// A picture in a circle: `image` loaded as a texture of the painter's context.
pub(in crate::ui) fn paint_round_image(
    painter: &Painter,
    rect: Rect,
    name: &str,
    image: &Arc<ColorImage>,
    tint: Color32,
) {
    let texture = painter.ctx().load_texture(
        name,
        egui::ImageData::Color(Arc::clone(image)),
        TextureOptions::LINEAR,
    );
    paint_round_texture(painter, rect, texture.id(), tint);
}

/// The texture `texture` of the painter's context, in a circle.
pub(in crate::ui) fn paint_round_texture(
    painter: &Painter,
    rect: Rect,
    texture: egui::TextureId,
    tint: Color32,
) {
    painter.add(
        epaint::RectShape::filled(rect, CornerRadius::same((rect.width() / 2.0) as u8), tint)
            .with_texture(texture, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0))),
    );
}

/// Where the mark stands in a pane.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Place {
    icon: Rect,
    /// Where the name starts: `None` when the pane is too narrow for it and the icon stands alone.
    name_from: Option<f32>,
}

/// The mark's place in the corner of `pane`, given the width of its name. It is drawn in full, as
/// its icon alone, or not at all, whichever the pane has room for with `INSET` at its left and
/// bottom and the legend row clear at its top.
fn place(pane: Rect, name_width: f32) -> Option<Place> {
    let gap = HEIGHT * GAP_SHARE;
    let full = HEIGHT + gap + name_width;
    if pane.height() < MIN_PANE_HEIGHT || pane.width() < HEIGHT + 2.0 * INSET {
        return None;
    }
    let icon = Rect::from_min_size(
        pos2(pane.left() + INSET, pane.bottom() - INSET - HEIGHT),
        vec2(HEIGHT, HEIGHT),
    );
    let name_from = (pane.width() >= full + 2.0 * INSET).then_some(icon.right() + gap);
    Some(Place { icon, name_from })
}

/// Paints the mark in `pane`'s bottom-left corner, unless `style` leaves it out or the pane has no
/// room for it. Returns what it covers, which what stands in the same corner keeps clear of.
pub(in crate::ui) fn paint(painter: &Painter, pane: Rect, style: &CanvasStyle) -> Option<Rect> {
    if !style.brand_mark {
        return None;
    }
    // The corner is at the pane's foot, so the ink is chosen against the fill's colour there.
    let ink = ink_on(style.fill.foot()).gamma_multiply(OPACITY);
    let name = kit::galley_on(
        painter,
        "DegenView",
        HEIGHT * NAME_SHARE,
        SEMIBOLD,
        ink,
        f32::INFINITY,
    );
    let place = place(pane, name.size().x)?;
    paint_round_texture(
        painter,
        place.icon,
        icon_texture(painter.ctx()),
        Color32::WHITE.gamma_multiply(OPACITY),
    );
    let Some(from) = place.name_from else {
        return Some(place.icon);
    };
    let reach = Rect::from_min_max(place.icon.min, pos2(from + name.size().x, place.icon.max.y));
    painter.galley(
        pos2(from, place.icon.center().y - name.size().y / 2.0),
        name,
        Color32::WHITE,
    );
    Some(reach)
}
