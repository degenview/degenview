//! The panel beside the grid: the selected indicator, its button and its star.

use super::card::{glyph_for, meta_line, star_button};
use super::host::{Activation, Host};
use super::{Asked, IndicatorPicker, preview};
use crate::i18n::tr;
use crate::model::indicators::catalog::{CatalogEntry, EntryKey, Origin};
use crate::ui::icons;
use crate::ui::kit::{self, SEMIBOLD, size};
use crate::ui::theme;
use eframe::egui::{self, Rect, Sense, Ui, pos2, vec2};

impl IndicatorPicker {
    pub(super) fn detail(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        entry: Option<(&CatalogEntry, bool)>,
        host: &dyn Host,
        asked: &mut Asked,
    ) {
        let inner = rect.shrink(20.0);
        let Some((entry, favorite)) = entry else {
            let text = kit::galley(
                ui,
                tr!("Select an indicator"),
                size::BODY,
                kit::REGULAR,
                theme::text_tertiary(),
                inner.width(),
            );
            ui.painter().galley(
                pos2(inner.left(), inner.top()),
                text,
                theme::text_tertiary(),
            );
            return;
        };
        let look = host.look(entry);
        let ctx = ui.ctx().clone();
        let preview = self.previews.get(&ctx, entry);
        let missing = self.previews.is_missing(entry);

        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
        let ui = &mut child;
        // The buttons stay at the bottom; the text above them scrolls when it is long.
        let buttons_height = 32.0 + 20.0;
        let text_rect = Rect::from_min_max(
            inner.min,
            pos2(inner.right(), inner.bottom() - buttons_height),
        );
        let mut text_ui = ui.new_child(egui::UiBuilder::new().max_rect(text_rect));
        egui::ScrollArea::vertical()
            .id_salt(self.salt.with("detail"))
            .auto_shrink([false, false])
            .min_scrolled_height(0.0)
            .show(&mut text_ui, |ui| {
                let width = ui.available_width();
                let (art, _) = ui.allocate_exact_size(vec2(width, 150.0), Sense::hover());
                kit::paint_well(ui, art, 8.0);
                if missing || matches!(entry.key, EntryKey::Script(_)) {
                    icons::paint(
                        ui.painter(),
                        Rect::from_center_size(art.center(), vec2(32.0, 32.0)),
                        glyph_for(entry),
                        theme::text_tertiary(),
                    );
                } else {
                    preview::paint(&ui.painter().with_clip_rect(art), art, preview.as_deref());
                }
                ui.add_space(12.0);
                ui.label(kit::text(
                    meta_line(entry),
                    size::SUBHEADLINE,
                    kit::REGULAR,
                    theme::text_secondary(),
                ));
                ui.add_space(2.0);
                ui.label(kit::text(
                    &entry.title,
                    size::TITLE2 + 3.0,
                    SEMIBOLD,
                    theme::text_primary(),
                ));
                ui.add_space(10.0);
                ui.add(
                    egui::Label::new(kit::text(
                        &entry.description,
                        size::BODY,
                        kit::REGULAR,
                        theme::text_secondary(),
                    ))
                    .wrap(),
                );
                if entry.origin != Origin::Script {
                    ui.add_space(10.0);
                    ui.label(kit::text(
                        tr!(
                            "By {author} · {license}",
                            author = entry.author,
                            license = entry.license
                        ),
                        size::CAPTION + 0.5,
                        kit::REGULAR,
                        theme::text_tertiary(),
                    ));
                }
                if let Some(reason) = look.blocked {
                    ui.add_space(10.0);
                    ui.add(
                        egui::Label::new(kit::text(
                            reason,
                            size::SUBHEADLINE,
                            kit::REGULAR,
                            theme::text_tertiary(),
                        ))
                        .wrap(),
                    );
                }
            });

        let buttons = Rect::from_min_max(pos2(inner.left(), inner.bottom() - 32.0), inner.max);
        let mut button_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(buttons)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        button_ui.spacing_mut().item_spacing.x = 8.0;
        let enabled = look.blocked.is_none();
        let width = buttons.width() - 40.0;
        if kit::large_prominent_button(&mut button_ui, look.button, enabled, width).clicked() {
            asked.chosen = Some((entry.key.clone(), Activation::Button));
        }
        if star_button(&mut button_ui, favorite).clicked() {
            asked.favorite = Some(entry.key.clone());
        }
    }
}
