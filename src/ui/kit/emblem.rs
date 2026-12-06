//! Draws an [`Emblem`]: two overlapping discs, what the market is in front at the bottom left and
//! what it is priced in, or where it is from, behind at the top right, clear of the data source's
//! badge in the bottom-right corner.

use super::{BOLD, galley_on, window};
use crate::service::image::icon;
use degenview_market_core::market::emblem::{Emblem, Mark};
use eframe::egui::{
    self, Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, TextureId, Ui, Vec2, epaint,
    load::TexturePoll, pos2, vec2,
};

/// A disc's width as a share of the emblem's, where there are two.
const PAIRED: f32 = 0.7;

const GOLD: Color32 = Color32::from_rgb(0xB8, 0x8A, 0x1E);
const SILVER: Color32 = Color32::from_rgb(0x8A, 0x93, 0x9C);
const COPPER: Color32 = Color32::from_rgb(0xB0, 0x66, 0x3A);
const OTHER_METAL: Color32 = Color32::from_rgb(0x70, 0x74, 0x7C);
const PLAIN: Color32 = Color32::from_rgb(0x4A, 0x4D, 0x55);
const OIL: Color32 = Color32::from_rgb(0x2B, 0x2D, 0x33);
const DROP: Color32 = Color32::from_rgb(0xE8, 0xA3, 0x3D);

/// The emblem in `rect`, multiplied by `tint`'s opacity. A flag not loaded yet shows as its
/// letters.
pub fn show(ui: &Ui, rect: Rect, emblem: Emblem, tint: Color32) {
    let alpha = f32::from(tint.a()) / 255.0;
    paint(
        ui.painter(),
        rect,
        emblem,
        window(),
        alpha,
        &|mark, size| {
            let image = egui::Image::new(icon::flag_url(mark)?)
                .fit_to_exact_size(size)
                .show_loading_spinner(false);
            match image.load_for_size(ui.ctx(), size) {
                Ok(TexturePoll::Ready { texture }) => Some(texture.id),
                _ => None,
            }
        },
    );
}

/// [`show`] on a bare [`Painter`]: `flag` answers the texture of a mark's flag at a size, and
/// `ring` is the colour behind the emblem, which parts the front disc from the back one.
pub fn paint(
    painter: &Painter,
    rect: Rect,
    emblem: Emblem,
    ring: Color32,
    alpha: f32,
    flag: &dyn Fn(Mark, Vec2) -> Option<TextureId>,
) {
    let side = rect.width().min(rect.height());
    let rect = Rect::from_center_size(rect.center(), Vec2::splat(side));
    let Some(back) = emblem.back else {
        disc(painter, rect, emblem.front, alpha, flag);
        return;
    };
    let diameter = side * PAIRED;
    let size = Vec2::splat(diameter);
    let behind = Rect::from_min_size(pos2(rect.max.x - diameter, rect.min.y), size);
    let front = Rect::from_min_size(pos2(rect.min.x, rect.max.y - diameter), size);
    disc(painter, behind, back, alpha, flag);
    painter.circle_filled(
        front.center(),
        diameter / 2.0 + (side * 0.04).max(1.0),
        ring,
    );
    disc(painter, front, emblem.front, alpha, flag);
}

fn disc(
    painter: &Painter,
    rect: Rect,
    mark: Mark,
    alpha: f32,
    flag: &dyn Fn(Mark, Vec2) -> Option<TextureId>,
) {
    let radius = rect.width() / 2.0;
    let fill = |color: Color32| {
        painter.circle_filled(rect.center(), radius, color.gamma_multiply(alpha));
    };
    match mark {
        Mark::Currency(code) | Mark::Country(code) => match flag(mark, rect.size()) {
            Some(texture) => {
                painter.add(
                    epaint::RectShape::filled(
                        rect,
                        CornerRadius::same(radius.ceil() as u8),
                        Color32::WHITE.gamma_multiply(alpha),
                    )
                    .with_texture(texture, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0))),
                );
            }
            None => {
                fill(PLAIN);
                letters(painter, rect, &code.to_uppercase(), alpha);
            }
        },
        Mark::Metal(symbol) => {
            fill(match symbol {
                "Au" => GOLD,
                "Ag" => SILVER,
                "Cu" => COPPER,
                _ => OTHER_METAL,
            });
            letters(painter, rect, symbol, alpha);
        }
        Mark::Energy => {
            fill(OIL);
            painter.add(Shape::convex_polygon(
                drop_outline(rect),
                DROP.gamma_multiply(alpha),
                Stroke::NONE,
            ));
        }
        Mark::Index(text) => {
            fill(PLAIN);
            letters(painter, rect, text, alpha);
        }
    }
}

/// `text` across the middle of the disc, smaller the longer it is.
fn letters(painter: &Painter, disc: Rect, text: &str, alpha: f32) {
    let share = match text.chars().count() {
        0..=2 => 0.46,
        3 => 0.38,
        _ => 0.3,
    };
    let color = Color32::WHITE.gamma_multiply(alpha);
    let label = galley_on(
        painter,
        text,
        disc.width() * share,
        BOLD,
        color,
        f32::INFINITY,
    );
    painter.galley(disc.center() - label.size() / 2.0, label, color);
}

/// A drop of oil: a round bottom drawn up to a point.
fn drop_outline(disc: Rect) -> Vec<Pos2> {
    let size = disc.width();
    let bulb = disc.center() + vec2(0.0, size * 0.07);
    let radius = size * 0.2;
    let tip = bulb - vec2(0.0, size * 0.36);
    // Where the two straight sides leave the bulb, as angles from its right, clockwise.
    let lean = (radius / (size * 0.36)).acos();
    let from = -std::f32::consts::FRAC_PI_2 + lean;
    let sweep = std::f32::consts::TAU - 2.0 * lean;
    std::iter::once(tip)
        .chain((0..=16).map(|step| {
            let angle = from + sweep * step as f32 / 16.0;
            bulb + radius * vec2(angle.cos(), angle.sin())
        }))
        .collect()
}
