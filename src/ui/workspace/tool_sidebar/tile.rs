//! The tile every strip control shares: glyph, hover wash, press feedback, the lit plate, the red
//! count badge and the label that slides out beside the strip.

use super::flyout;
use crate::ui::icons::{self, Icon};
use crate::ui::{accessibility, kit, theme};
use eframe::egui::{
    self, Color32, Id, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};
use std::borrow::Cow;
use std::time::Duration;

const ICON: f32 = 18.0;
const RADIUS: f32 = 10.0;
/// How long the pointer rests on a tile before its label appears beside the strip.
const TOOLTIP_DELAY: Duration = Duration::from_millis(250);

pub struct Tile {
    /// Identity of the tile. One that is to count as another tile after a click changes it (the
    /// trading panel's).
    key: &'static str,
    icon: Icon,
    /// What a screen reader says.
    spoken: Cow<'static, str>,
    tooltip: &'static str,
    /// Its tool is in hand, or what it switches is on.
    pub lit: bool,
    enabled: bool,
    badge: usize,
    /// A one-letter caption in the corner (the magnet's strength).
    mark: Option<&'static str>,
}

/// The id of the tile that has `key`.
pub fn tile_id(key: &str) -> Id {
    Id::unique(("tool-sidebar", key))
}

impl Tile {
    /// A tile named `name`, to the eye and to a screen reader.
    pub const fn new(key: &'static str, icon: Icon, name: &'static str) -> Self {
        Self {
            key,
            icon,
            spoken: Cow::Borrowed(name),
            tooltip: name,
            lit: false,
            enabled: true,
            badge: 0,
            mark: None,
        }
    }

    pub fn spoken(mut self, spoken: impl Into<Cow<'static, str>>) -> Self {
        self.spoken = spoken.into();
        self
    }

    pub fn tooltip(mut self, tooltip: &'static str) -> Self {
        self.tooltip = tooltip;
        self
    }

    pub fn lit(mut self, lit: bool) -> Self {
        self.lit = lit;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn badge(mut self, count: usize) -> Self {
        self.badge = count;
        self
    }

    pub fn mark(mut self, mark: Option<&'static str>) -> Self {
        self.mark = mark;
        self
    }

    pub fn id(&self) -> Id {
        tile_id(self.key)
    }

    /// Draws the tile in `rect`, in a strip whose right edge is at `strip_right`.
    pub fn show(&self, ui: &mut Ui, rect: Rect, strip_right: f32) -> Response {
        let sense = if self.enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let response = ui.interact(rect, self.id(), sense);
        let response = accessibility::label(response, self.spoken.as_ref());
        let hovered = response.hovered() && self.enabled;
        let pressed = response.is_pointer_button_down_on() && self.enabled;

        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.expand(8.0)));
        if !self.enabled {
            child.multiply_opacity(0.35);
        }
        let painter = child.painter();
        // Pressed tiles shrink a touch, like the Swift `scaleEffect(0.94)`.
        let scale = if pressed { 0.94 } else { 1.0 };
        let shape = if pressed {
            Rect::from_center_size(rect.center(), rect.size() * scale)
        } else {
            rect
        };
        let fill = if self.lit {
            theme::selected_tint(hovered || pressed)
        } else if pressed {
            kit::primary(0.14)
        } else if hovered {
            kit::primary(0.08)
        } else {
            Color32::TRANSPARENT
        };
        let ink = if self.lit || hovered || pressed {
            theme::text_primary()
        } else {
            kit::primary(0.75)
        };
        painter.rect_filled(shape, RADIUS, fill);
        if self.lit {
            painter.rect_stroke(shape, RADIUS, theme::selected_stroke(), StrokeKind::Inside);
        }
        icons::paint(
            painter,
            Rect::from_center_size(shape.center(), Vec2::splat(ICON * scale)),
            self.icon,
            ink,
        );
        if let Some(mark) = self.mark {
            painter.text(
                shape.right_bottom() - vec2(5.0, 4.0),
                egui::Align2::RIGHT_BOTTOM,
                mark,
                egui::FontId::proportional(9.0),
                ink,
            );
        }
        if self.badge > 0 {
            badge(&child, rect.right_top() + vec2(-3.0, 3.0), self.badge);
        }
        tooltip(ui, &response, rect, strip_right, self.tooltip);
        response
    }
}

/// The red count bubble, centred on `at` (the tile's top-right corner, nudged outwards).
fn badge(ui: &Ui, at: Pos2, count: usize) {
    let text = if count > 99 {
        "99+".to_owned()
    } else {
        count.to_string()
    };
    let galley = kit::digits(
        ui,
        &text,
        10.0,
        kit::SEMIBOLD,
        Color32::WHITE,
        f32::INFINITY,
    );
    let size = vec2((galley.size().x + 8.0).max(16.0), 16.0);
    let bubble = Rect::from_center_size(at, size);
    let painter = ui.painter();
    painter.rect_filled(bubble.expand(1.5), 9.5, theme::chrome());
    painter.rect_filled(bubble, 8.0, kit::RED);
    painter.galley(
        bubble.center() - galley.size() / 2.0,
        galley,
        Color32::WHITE,
    );
}

/// The label that appears beside the strip once the pointer has rested on a tile.
///
/// A menu opened from the strip hides the label of its own tile and of any tile whose label would
/// land on it; the labels of the other tiles still show. Only the strip's own menus count: egui
/// keeps one popup open per window, and one open anywhere else (a toolbar menu, a context menu)
/// must not silence the labels.
fn tooltip(ui: &Ui, response: &Response, tile: Rect, strip_right: f32, label: &str) {
    let id = response.id;
    let since = id.with("hover-since");
    let now = ui.input(|input| input.time);
    let ctx = ui.ctx();
    if !response.hovered() || egui::Popup::is_id_open(ctx, id.with("popup")) {
        ctx.data_mut(|data| data.remove::<f64>(since));
        return;
    }
    let started = ctx.data_mut(|data| *data.get_temp_mut_or_insert_with(since, || now));
    let waited = now - started;
    if waited < TOOLTIP_DELAY.as_secs_f64() {
        ctx.request_repaint_after(Duration::from_secs_f64(
            TOOLTIP_DELAY.as_secs_f64() - waited,
        ));
        return;
    }
    let galley = kit::galley(
        ui,
        label,
        kit::size::BODY - 1.0,
        kit::REGULAR,
        theme::text_primary(),
        360.0,
    );
    let size = galley.size() + vec2(24.0, 14.0);
    let rect = Rect::from_min_size(
        pos2(strip_right + 8.0, tile.center().y - size.y / 2.0),
        size,
    );
    if flyout::open_menu_covers(ctx, rect) {
        return;
    }
    let painter = ui
        .ctx()
        .layer_painter(egui::LayerId::new(egui::Order::Tooltip, id.with("tooltip")));
    painter.add(
        egui::Shadow {
            offset: [0, 3],
            blur: 14,
            spread: 0,
            color: Color32::from_black_alpha(36),
        }
        .as_shape(rect, 8.0),
    );
    painter.rect_filled(rect, 8.0, theme::popover());
    painter.rect_stroke(
        rect,
        8.0,
        Stroke::new(0.5, kit::primary(0.12)),
        StrokeKind::Inside,
    );
    painter.galley(rect.min + vec2(12.0, 7.0), galley, theme::text_primary());
}
