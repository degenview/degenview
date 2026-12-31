//! The DegenView mark in the bottom-left corner of a chart's lowest pane, where TradingView sets
//! its own logo: the app icon in a circle, faint.
//!
//! It is part of the pane, not of the card: it is painted over the pane's grid, bars, indicators
//! and scripts, and in the price chart over the drawings and the event markers too (it never moves
//! for them); the header, the legend and the crosshair stand over it. It never takes a click. The
//! icon and the round picture are shared with the Styled snapshot's mark, which stands in its title
//! strip with the name beside it, in [`ink_on`]'s ink.

use crate::ui::chart::canvas::{Backdrop, CanvasStyle};
use eframe::egui::{
    self, Color32, ColorImage, CornerRadius, Painter, Pos2, Rect, TextureOptions, Vec2, epaint,
    pos2,
};
use std::sync::{Arc, OnceLock};

#[cfg(test)]
mod tests;

/// The mark's picture: the application's icon.
const APP_ICON: &[u8] = include_bytes!("../../../../assets/brand/app_icon.png");

/// The mark's size, and how far it stands from the pane's left and bottom edges, in points: as far
/// from the left as the header's logo and the legend's rows.
const SIZE: f32 = 20.0;
const INSET: f32 = 8.0;
/// The chart's own background round the mark, which parts it from the bars it stands over.
const RING: f32 = 1.5;
/// The least height a pane has for the mark: under it the mark would stand on the legend row at
/// the pane's top.
const MIN_PANE_HEIGHT: f32 = 3.0 * SIZE;
/// How much of its colour the mark keeps.
const OPACITY: f32 = 0.62;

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

/// The mark's place in the corner of `pane`: none in a pane too narrow for it with [`INSET`] on both
/// sides, or too short to keep it clear of the legend row at its top.
fn place(pane: Rect) -> Option<Rect> {
    if pane.height() < MIN_PANE_HEIGHT || pane.width() < SIZE + 2.0 * INSET {
        return None;
    }
    let foot = pane.left_bottom();
    Some(Rect::from_min_size(
        pos2(foot.x + INSET, foot.y - INSET - SIZE),
        Vec2::splat(SIZE),
    ))
}

/// Paints the mark in `pane`'s bottom-left corner, on the chart's `backdrop`, unless `style` leaves
/// it out or the pane has no room for it. Returns what it covers, which what stands in the same
/// corner keeps clear of.
pub(in crate::ui) fn paint(
    painter: &Painter,
    pane: Rect,
    backdrop: Backdrop,
    style: &CanvasStyle,
) -> Option<Rect> {
    if !style.brand_mark {
        return None;
    }
    let mark = place(pane)?;
    let centre = mark.center();
    painter.circle_filled(centre, SIZE / 2.0 + RING, backdrop.at(centre.y));
    paint_round_texture(
        painter,
        mark,
        icon_texture(painter.ctx()),
        Color32::WHITE.gamma_multiply(OPACITY),
    );
    Some(mark)
}
