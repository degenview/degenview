//! The watches section: expressions and what they come to at each stop.

use eframe::egui::{self, Align, Align2, FontId, Layout, Rect, Sense, Ui, pos2, vec2};

use crate::i18n::tr;
use crate::pine_studio::debug::{DebugPanel, PanelAction, PanelUi};
use crate::ui::icons::{self, Icon};
use crate::ui::kit;
use crate::ui::theme;
use degenview_pine::debug::{Variable, WatchRow, Watched};

use super::tree;
use super::widgets::{ROW, text_field};

pub fn watches(
    ui: &mut Ui,
    panel: &DebugPanel,
    state: &mut PanelUi,
    actions: &mut Vec<PanelAction>,
) {
    let results: &[WatchRow] = panel
        .shown
        .as_ref()
        .map_or(&[], |shown| shown.watches.as_slice());
    for (index, text) in panel.state.watches.iter().enumerate() {
        if state
            .editing_watch
            .as_ref()
            .is_some_and(|(editing, _)| *editing == index)
        {
            watch_editor(ui, index, state, actions);
            continue;
        }
        let result = results.get(index).filter(|row| row.text == *text);
        watch_row(ui, panel, index, text, result, state, actions);
    }
    // The line that adds one: the field, and the button that adds what it holds (Enter does too).
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.add_space(8.0);
        let button = kit::push_button_width(ui, None, tr!("Add"));
        let width = ui.available_width() - button - 6.0 - 8.0;
        let id = ui.scope_id().with("add-watch");
        let response = text_field(
            ui,
            id,
            &mut state.watch_input,
            tr!("Add expression, e.g. close - open"),
            width,
            true,
        );
        let ready = !state.watch_input.trim().is_empty();
        let entered =
            response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) && ready;
        let clicked = kit::push_button(ui, None, tr!("Add"), ready)
            .on_hover_text(tr!("Watch this expression"))
            .clicked();
        if (entered || clicked) && ready {
            actions.push(PanelAction::AddWatch(std::mem::take(
                &mut state.watch_input,
            )));
            response.request_focus();
        }
    });
    ui.add_space(6.0);
}

fn watch_editor(ui: &mut Ui, index: usize, state: &mut PanelUi, actions: &mut Vec<PanelAction>) {
    let Some((_, text)) = state.editing_watch.as_mut() else {
        return;
    };
    let mut finished = None;
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        let width = ui.available_width() - 8.0;
        let id = ui.scope_id().with(("edit-watch", index));
        let response = text_field(ui, id, text, tr!("Expression"), width, true);
        if !response.has_focus() && !response.lost_focus() {
            response.request_focus();
        }
        if response.lost_focus() {
            let escaped = ui.input(|input| input.key_pressed(egui::Key::Escape));
            finished = Some(!escaped);
        }
    });
    if let Some(keep) = finished {
        if keep && let Some((_, text)) = state.editing_watch.take() {
            actions.push(PanelAction::EditWatch { index, text });
        } else {
            state.editing_watch = None;
        }
    }
}

/// The room at a watch row's right edge kept for its edit and remove buttons, so they sit beside
/// the type rather than over it, and the row does not shift when they appear.
const WATCH_ACTIONS: f32 = 50.0;

fn watch_row(
    ui: &mut Ui,
    panel: &DebugPanel,
    index: usize,
    text: &str,
    result: Option<&WatchRow>,
    state: &mut PanelUi,
    actions: &mut Vec<PanelAction>,
) {
    let key = format!("watch:{index}");
    let value = match result.map(|row| &row.result) {
        Some(Watched::Value(variable)) => Some(variable.clone()),
        Some(Watched::Error(message)) => {
            let mut error = Variable {
                name: text.to_owned(),
                value: message.clone(),
                full: message.clone(),
                type_name: String::new(),
                is_na: false,
                assigned: false,
                changed: false,
                declaration: None,
                expand: None,
                age: None,
            };
            error.assigned = false;
            Some(error)
        }
        None => None,
    };
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), ROW),
        if value.as_ref().is_some_and(|v| v.expand.is_some()) {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let failed = matches!(result.map(|row| &row.result), Some(Watched::Error(_)));
    match &value {
        Some(variable) => {
            let open = panel
                .shown
                .as_ref()
                .is_some_and(|shown| shown.open.contains(&key));
            let mut shown_variable = variable.clone();
            shown_variable.name = text.to_owned();
            tree::paint_variable(
                ui,
                rect,
                0,
                &shown_variable,
                open,
                response.hovered(),
                WATCH_ACTIONS,
            );
            if failed {
                // The reason is the value; draw it in the error colour over the faint one.
                let value_left = rect.left() + (rect.width() * 0.4).clamp(96.0, 240.0);
                ui.painter().rect_filled(
                    Rect::from_min_max(pos2(value_left - 2.0, rect.top()), rect.right_bottom()),
                    0.0,
                    ui.visuals().panel_fill,
                );
                ui.painter()
                    .with_clip_rect(Rect::from_min_max(
                        pos2(value_left, rect.top()),
                        pos2(rect.right() - WATCH_ACTIONS - 6.0, rect.bottom()),
                    ))
                    .text(
                        pos2(value_left, rect.center().y),
                        Align2::LEFT_CENTER,
                        &variable.value,
                        FontId::proportional(kit::size::SUBHEADLINE),
                        theme::syntax::string(),
                    );
            }
            if let Some(reference) = &variable.expand {
                if response.clicked() {
                    actions.push(PanelAction::ToggleRow {
                        key: key.clone(),
                        reference: reference.clone(),
                    });
                }
                if open
                    && panel
                        .shown
                        .as_ref()
                        .is_some_and(|shown| !shown.loaded.contains_key(reference))
                {
                    actions.push(PanelAction::LoadMore {
                        reference: reference.clone(),
                    });
                }
            }
        }
        None => {
            if response.hovered() {
                ui.painter().rect_filled(rect, 0.0, theme::ink(8));
            }
            ui.painter().with_clip_rect(rect).text(
                pos2(rect.left() + 26.0, rect.center().y),
                Align2::LEFT_CENTER,
                text,
                FontId::monospace(11.5),
                theme::text_primary(),
            );
            ui.painter().text(
                pos2(rect.right() - WATCH_ACTIONS - 12.0, rect.center().y),
                Align2::RIGHT_CENTER,
                "—",
                FontId::proportional(kit::size::BODY),
                theme::text_tertiary(),
            );
        }
    }
    // Actions that appear on the row under the pointer.
    if response.hovered() || ui.rect_contains_pointer(rect) {
        let mut buttons = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_max(
                    pos2(rect.right() - WATCH_ACTIONS, rect.top()),
                    pos2(rect.right() - 4.0, rect.bottom()),
                ))
                .layout(Layout::right_to_left(Align::Center)),
        );
        buttons.spacing_mut().item_spacing.x = 0.0;
        if icons::button(
            &mut buttons,
            Icon::Xmark,
            20.0,
            theme::text_secondary(),
            tr!("Remove watch"),
        )
        .clicked()
        {
            actions.push(PanelAction::RemoveWatch(index));
        }
        if icons::button(
            &mut buttons,
            Icon::Pencil,
            20.0,
            theme::text_secondary(),
            tr!("Edit expression"),
        )
        .clicked()
        {
            state.editing_watch = Some((index, text.to_owned()));
        }
    }
    egui::Popup::context_menu(&response)
        .frame(kit::menu_frame())
        .show(|ui| {
            let (edit, copy_expression, copy_value, remove) = (
                tr!("Edit Expression"),
                tr!("Copy Expression"),
                tr!("Copy Value"),
                tr!("Remove Watch"),
            );
            kit::menu_fit(ui, &[edit, copy_expression, copy_value, remove]);
            ui.spacing_mut().item_spacing.y = 0.0;
            if kit::menu_item(ui, Icon::Pencil, edit, true, false) {
                state.editing_watch = Some((index, text.to_owned()));
                ui.close();
            }
            if kit::menu_item(ui, Icon::CopyDoc, copy_expression, true, false) {
                ui.ctx().copy_text(text.to_owned());
                ui.close();
            }
            if let Some(variable) = &value
                && !failed
                && kit::menu_item(ui, Icon::CopyDoc, copy_value, true, false)
            {
                ui.ctx().copy_text(variable.full.clone());
                ui.close();
            }
            if kit::menu_item(ui, Icon::Trash, remove, true, true) {
                actions.push(PanelAction::RemoveWatch(index));
                ui.close();
            }
        });
    if let (Some(shown), Some(variable)) = (panel.shown.as_ref(), value.as_ref())
        && !failed
    {
        let lines = tree::watch_children(shown, index, variable);
        tree::show_rows(ui, &lines, shown, actions, false, None);
    }
}
