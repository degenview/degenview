//! What the tab says while there is no table to show: a mark, a sentence and sometimes a button.

use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, REGULAR, SEMIBOLD, header_controls};
use crate::ui::theme;
use eframe::egui::{self, Align, Layout, Rect, Ui, UiBuilder, Vec2, vec2};

/// A message in the middle of `area`: `icon`, `title`, `detail` and, if `button` is given, a button
/// that answers whether it was clicked.
pub fn message(
    ui: &mut Ui,
    area: Rect,
    icon: Icon,
    title: &str,
    detail: &str,
    button: Option<(Icon, &str)>,
) -> bool {
    let mut clicked = false;
    let width = area.width().min(380.0);
    let inner = Rect::from_center_size(area.center(), vec2(width, area.height()));
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::top_down(Align::Center)),
        |ui| {
            let used = 24.0 + 12.0 + 20.0 + 8.0 + 36.0 + if button.is_some() { 44.0 } else { 0.0 };
            ui.add_space(((inner.height() - used) / 2.0).max(8.0));
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(24.0), egui::Sense::hover());
            icons::paint(ui.painter(), rect, icon, theme::text_tertiary());
            ui.add_space(12.0);
            ui.label(kit::text(
                title,
                kit::size::BODY,
                SEMIBOLD,
                theme::text_primary(),
            ));
            ui.add_space(6.0);
            ui.add(
                egui::Label::new(kit::text(
                    detail,
                    kit::size::SUBHEADLINE,
                    REGULAR,
                    theme::text_secondary(),
                ))
                .halign(Align::Center),
            );
            if let Some((icon, label)) = button {
                ui.add_space(14.0);
                clicked = header_controls::prominent_button(ui, icon, label).clicked();
            }
        },
    );
    clicked
}
