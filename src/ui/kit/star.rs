//! The favorite star on a menu row or a chip: a target of its own, made after what it sits on so
//! a click on it never picks that, and reachable by keyboard and screen readers on its own.

use crate::i18n::tr;
use crate::ui::icons::{self, Icon};
use crate::ui::theme;
use eframe::egui::{self, Color32, Id, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};

/// The star over `target`. `name` is what it is a favorite of, for screen readers.
pub fn star_button(
    ui: &mut Ui,
    target: Rect,
    id: Id,
    name: &str,
    favorite: bool,
) -> egui::Response {
    let star = ui
        .interact(target, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if favorite {
            tr!("Remove from favorites")
        } else {
            tr!("Add to favorites")
        });
    crate::ui::accessibility::selected_as(
        star,
        egui::WidgetType::Checkbox,
        tr!("Favorite {name}", name = name),
        favorite,
    )
}

/// The star `size` points wide in the middle of its target: filled when it is a favorite, an
/// outline that brightens with what it sits on and again under the pointer when it is not. `ink`
/// overrides the colour on a surface of its own.
pub fn paint_star(
    ui: &Ui,
    star: &egui::Response,
    favorite: bool,
    highlighted: bool,
    ink: Option<Color32>,
    size: f32,
) {
    let tint = if let Some(ink) = ink {
        ink
    } else if favorite || star.hovered() {
        theme::text_primary()
    } else if highlighted {
        theme::text_secondary()
    } else {
        theme::text_tertiary()
    };
    if star.has_focus() {
        ui.painter().rect_stroke(
            star.rect.shrink(1.0),
            6.0,
            Stroke::new(1.0, theme::text_secondary()),
            StrokeKind::Inside,
        );
    }
    icons::paint(
        ui.painter(),
        Rect::from_center_size(star.rect.center(), Vec2::splat(size)),
        if favorite { Icon::StarFill } else { Icon::Star },
        tint,
    );
}
