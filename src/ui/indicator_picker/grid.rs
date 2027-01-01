//! The grid of cards under their headings, and what it says when there are none.

use super::card::{CardLook, card_ui};
use super::host::{Activation, Host, Then};
use super::sections::Block;
use super::{Asked, CARD_HEIGHT, GAP, IndicatorPicker, columns_for};
use crate::i18n::tr;
use crate::model::indicators::catalog::CatalogEntry;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, SEMIBOLD, size};
use crate::ui::theme;
use eframe::egui::{self, Id, Rect, Sense, Ui, pos2, vec2};

/// What the grid draws this frame.
pub(super) struct Shown<'a> {
    pub blocks: &'a [Block],
    pub flat: &'a [&'a CatalogEntry],
    pub selected: Option<usize>,
    pub favorites: &'a std::collections::HashSet<crate::model::indicators::catalog::EntryKey>,
    /// More is being read: see [`Listing`](super::Listing).
    pub loading: bool,
}

impl IndicatorPicker {
    pub(super) fn grid(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        shown: &Shown<'_>,
        host: &mut dyn Host,
        asked: &mut Asked,
    ) {
        let mut child =
            ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(16.0, 12.0))));
        child.set_clip_rect(rect);
        // Kept through the modal's sizing pass, whose scroll position goes nowhere.
        let scroll = !child.is_sizing_pass() && std::mem::take(&mut self.scroll_to_selected);
        egui::ScrollArea::vertical()
            .id_salt(self.salt.with("grid"))
            .auto_shrink([false, false])
            .min_scrolled_height(0.0)
            .show(&mut child, |ui| {
                ui.spacing_mut().item_spacing = vec2(GAP, GAP);
                if shown.flat.is_empty() {
                    self.nothing(ui, shown.loading, host);
                    return;
                }
                let columns = columns_for(rect.width());
                let width = ui.available_width();
                let card_width = (width - GAP * (columns as f32 - 1.0)) / columns as f32;
                let mut index = 0;
                for block in shown.blocks {
                    if block.entries.is_empty() {
                        continue;
                    }
                    if let Some(heading) = block.heading {
                        let shuffle = block.shuffles.then(|| self.salt.with("shuffle"));
                        if block_heading(ui, heading, shuffle) {
                            self.shuffle = self.shuffle.wrapping_add(1);
                        }
                    }
                    for chunk in block.entries.chunks(columns) {
                        let (row, _) =
                            ui.allocate_exact_size(vec2(width, CARD_HEIGHT), Sense::hover());
                        for (column, entry) in chunk.iter().enumerate() {
                            let card = Rect::from_min_size(
                                pos2(row.left() + column as f32 * (card_width + GAP), row.top()),
                                vec2(card_width, CARD_HEIGHT),
                            );
                            let is_selected = shown.selected == Some(index);
                            let look = host.look(entry);
                            let preview = self.previews.get(ui.ctx(), entry);
                            let missing = self.previews.is_missing(entry);
                            let outcome = card_ui(
                                ui,
                                self.salt,
                                card,
                                entry,
                                &CardLook {
                                    selected: is_selected,
                                    badge: look.badge,
                                    favorite: shown.favorites.contains(&entry.key),
                                    blocked: look.blocked.is_some(),
                                    missing,
                                },
                                preview.as_deref(),
                            );
                            if is_selected && scroll {
                                ui.scroll_to_rect(card, None);
                            }
                            if outcome.star {
                                asked.favorite = Some(entry.key.clone());
                            } else if outcome.clicked {
                                self.selected = Some(entry.key.clone());
                                if outcome.double {
                                    asked.chosen =
                                        Some((entry.key.clone(), Activation::DoubleClick));
                                }
                            }
                            if host.card_menu(ui, &outcome.response, entry) == Then::Close {
                                asked.close = true;
                            }
                            index += 1;
                        }
                    }
                    ui.add_space(4.0);
                }
            });
    }

    fn nothing(&self, ui: &mut Ui, loading: bool, host: &mut dyn Host) {
        let query = self.query.trim();
        let message = if loading {
            tr!("Loading…").to_owned()
        } else if query.is_empty() {
            if host.empty(ui, self.section) {
                return;
            }
            self.section.empty_message().to_owned()
        } else {
            host.no_match(query)
        };
        ui.add_space(40.0);
        ui.vertical_centered(|ui| {
            ui.label(kit::text(
                message,
                size::BODY,
                kit::REGULAR,
                theme::text_tertiary(),
            ));
        });
    }
}

/// A block heading; with `shuffle` it carries a Shuffle button at its right edge, and the result
/// says whether that was clicked.
fn block_heading(ui: &mut Ui, text: &str, shuffle: Option<Id>) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    let label = kit::galley(
        ui,
        text,
        size::HEADLINE + 1.0,
        SEMIBOLD,
        theme::text_primary(),
        rect.width() - 100.0,
    );
    ui.painter().galley(
        pos2(rect.left(), rect.center().y - label.size().y / 2.0),
        label,
        theme::text_primary(),
    );
    let Some(id) = shuffle else {
        return false;
    };
    let button = Rect::from_min_max(pos2(rect.right() - 84.0, rect.top()), rect.max);
    let response = ui.interact(button, id, Sense::click());
    let color = if response.hovered() {
        theme::text_primary()
    } else {
        theme::text_secondary()
    };
    icons::paint(
        ui.painter(),
        Rect::from_center_size(
            pos2(button.left() + 8.0, button.center().y),
            vec2(13.0, 13.0),
        ),
        Icon::Repeat,
        color,
    );
    let label = kit::galley(ui, tr!("Shuffle"), size::BODY, kit::REGULAR, color, 60.0);
    ui.painter().galley(
        pos2(
            button.left() + 22.0,
            button.center().y - label.size().y / 2.0,
        ),
        label,
        color,
    );
    response.clicked()
}
