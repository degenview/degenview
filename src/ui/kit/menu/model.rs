//! The body of a model pull-down: a filter that also takes a typed name, over the provider's list.

use super::{MenuRow, menu_row};
use crate::i18n::tr;
use crate::service::llm::models::{self, ModelList};
use crate::ui::kit::error_notice::{self, ErrorEvent, ErrorNotice};
use crate::ui::kit::loading::LoadingIndicator;
use crate::ui::kit::{REGULAR, search_field, size, text};
use crate::ui::theme;
use eframe::egui::{self, Color32, Id, Key, Margin, Ui};

/// The filter's and the failure card's side margin.
const INSET: f32 = 8.0;
/// Where a row's words start.
const TEXT_INSET: f32 = 14.0;

/// What a person did in the menu.
#[derive(Debug, Eq, PartialEq)]
pub enum ModelMenuEvent {
    Pick(String),
    /// Ask for the list again, after it failed.
    Retry,
}

/// Draws the menu, `width` wide, with `current` marked. A pick closes it.
pub fn model_menu(
    ui: &mut Ui,
    list: &ModelList,
    current: &str,
    filter: &mut String,
    width: f32,
) -> Option<ModelMenuEvent> {
    let inner = width - 2.0 * INSET;
    let mut event = None;
    egui::Frame::new()
        .inner_margin(Margin::symmetric(INSET as i8, 4))
        .show(ui, |ui| {
            let prompt = tr!("Filter, or type a model name");
            let field = search_field(ui, Id::unique("model-filter"), filter, prompt, inner);
            let typed = filter.trim().to_owned();
            if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !typed.is_empty() {
                event = Some(ModelMenuEvent::Pick(typed));
            }
        });
    let note = |ui: &mut Ui, words: &str, color: Color32| {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_space(TEXT_INSET);
            let words = text(words, size::SUBHEADLINE, REGULAR, color);
            ui.add(egui::Label::new(words).wrap());
        });
        ui.add_space(4.0);
    };
    let typed = filter.trim().to_owned();
    let mut listed = false;
    match list {
        ModelList::Unloaded | ModelList::Loading => {
            ui.horizontal(|ui| {
                ui.add_space(TEXT_INSET);
                ui.add(LoadingIndicator::new().size(12.0));
                ui.add_space(6.0);
                let words = tr!("Loading models\u{2026}");
                ui.label(text(
                    words,
                    size::SUBHEADLINE,
                    REGULAR,
                    theme::text_secondary(),
                ));
            });
            ui.add_space(6.0);
        }
        ModelList::Failed(report) => {
            ui.add_space(4.0);
            egui::Frame::new()
                .inner_margin(Margin::symmetric(INSET as i8, 0))
                .show(ui, |ui| {
                    ui.set_width(inner);
                    let notice = ErrorNotice::new("models", report).retry(tr!("Try again"));
                    if error_notice::show(ui, &notice) == Some(ErrorEvent::Retry) {
                        event = Some(ModelMenuEvent::Retry);
                    }
                });
            ui.add_space(6.0);
        }
        ModelList::Ready(ids) => {
            listed = ids.contains(&typed);
            let shown = models::matching(ids, filter);
            if shown.is_empty() {
                note(ui, tr!("No model matches."), theme::text_tertiary());
            }
            egui::ScrollArea::vertical()
                .max_height(240.0)
                .auto_shrink([true, true])
                .show(ui, |ui| {
                    for id in shown {
                        let mut row = MenuRow::new(id);
                        row.current = id == current;
                        row.reserve_icon = false;
                        if menu_row(ui, row).clicked() {
                            event = Some(ModelMenuEvent::Pick(id.clone()));
                        }
                    }
                });
        }
    }
    // A name the provider's list does not show: a new model, or a compatible server's own.
    if !typed.is_empty() && !listed {
        let label = tr!("Use \"{model}\"", model = typed);
        let mut row = MenuRow::new(&label);
        row.reserve_icon = false;
        if menu_row(ui, row).clicked() {
            event = Some(ModelMenuEvent::Pick(typed));
        }
    }
    if matches!(event, Some(ModelMenuEvent::Pick(_))) {
        filter.clear();
        ui.close();
    }
    event
}
