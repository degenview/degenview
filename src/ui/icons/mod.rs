//! Painter-drawn glyphs standing in for the SF Symbols the Swift app uses. Every icon is drawn
//! on a 16×16 grid, scaled to the target rect and tinted with one colour, so they stay crisp at
//! any DPI and need no font or image loader.
//!
//! To add one, add its entry to [`catalogue`].

mod catalogue;
mod part;
mod pen;
mod shapes;

pub use catalogue::Icon;

use degenview_market_core::market::quote::ExtendedSession;
use eframe::egui::{Color32, Painter, Rect, Response, Sense, Ui, Vec2};

impl Icon {
    /// The mark of a price traded outside the regular session: the sun before the open, the moon
    /// after the close and through the night, told apart by [`crate::ui::theme::extended_session`].
    pub fn of_session(session: ExtendedSession) -> Self {
        match session {
            ExtendedSession::Pre => Self::SunMaxFill,
            ExtendedSession::Post | ExtendedSession::Overnight => Self::MoonFill,
        }
    }
}

/// Draws `icon` centred in `rect`.
pub fn paint(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    part::paint(&pen::Pen::new(painter, rect, color), icon.parts());
}

/// An icon-only button: a square hit target with a hover/press fill, like a toolbar item.
pub fn button(ui: &mut Ui, icon: Icon, size: f32, color: Color32, tooltip: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let response = super::accessibility::label(response, tooltip).on_hover_text(tooltip);
    if ui.is_rect_visible(rect) {
        let fill = if response.is_pointer_button_down_on() {
            super::theme::ink(26)
        } else if response.hovered() {
            super::theme::ink(14)
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, 5.0, fill);
        paint(
            ui.painter(),
            Rect::from_center_size(rect.center(), Vec2::splat(size * 0.62)),
            icon,
            color,
        );
    }
    response
}

/// An inline glyph, `size` square, allocated in the layout.
pub fn inline(ui: &mut Ui, icon: Icon, size: f32, color: Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    if ui.is_rect_visible(rect) {
        paint(ui.painter(), rect, icon, color);
    }
    response
}

#[cfg(test)]
mod tests;
