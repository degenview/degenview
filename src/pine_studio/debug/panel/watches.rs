//! The watches section: expressions and what they come to at each stop.

use eframe::egui::{self, Align2, FontId, Rect, Response, Sense, Ui, pos2, vec2};

use crate::i18n::tr;
use crate::pine_studio::debug::PanelAction;
use crate::pine_studio::debug::run::Shown;
use crate::ui::icons::Icon;
use crate::ui::kit;
use crate::ui::theme;
use degenview_pine::debug::{Variable, Watched};

use super::tree::{self, Tree};
use super::widgets::{ROW, RowButton, row_buttons, text_field};
use super::{Context, PanelUi};

pub(super) fn show(ui: &mut Ui, context: &mut Context<'_>) {
    let shown = context.view.shown();
    let results = shown.map_or(&[][..], |shown| shown.watches.as_slice());
    for (index, text) in context.view.state.watches.iter().enumerate() {
        if let Some((editing, typed)) = &mut context.state.editing_watch
            && *editing == index
        {
            if let Some(end) = watch_editor(ui, index, typed) {
                let typed = std::mem::take(typed);
                context.state.editing_watch = None;
                if end == EditEnd::Keep {
                    context
                        .actions
                        .push(PanelAction::EditWatch { index, text: typed });
                }
            }
            continue;
        }
        // The results of a stop are of the watches there were then.
        let result = results.get(index).filter(|row| row.text == *text);
        let watch = Watch {
            index,
            text,
            result: shown.zip(result.map(|row| &row.result)),
        };
        watch.show(ui, context.state, context.actions);
    }
    add_line(ui, &mut context.state.watch_input, context.actions);
}

/// The line that adds a watch: the field, and the button that adds what it holds (Enter does too).
fn add_line(ui: &mut Ui, input: &mut String, actions: &mut Vec<PanelAction>) {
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
            input,
            tr!("Add expression, e.g. close - open"),
            width,
            true,
        );
        let ready = !input.trim().is_empty();
        let entered = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let clicked = kit::push_button(ui, None, tr!("Add"), ready)
            .on_hover_text(tr!("Watch this expression"))
            .clicked();
        if (entered || clicked) && ready {
            actions.push(PanelAction::AddWatch(std::mem::take(input)));
            response.request_focus();
        }
    });
    ui.add_space(6.0);
}

/// How the editing of a watch ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum EditEnd {
    Keep,
    Discard,
}

fn watch_editor(ui: &mut Ui, index: usize, text: &mut String) -> Option<EditEnd> {
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        let width = ui.available_width() - 8.0;
        let id = ui.scope_id().with(("edit-watch", index));
        let response = text_field(ui, id, text, tr!("Expression"), width, true);
        if response.lost_focus() {
            let escaped = ui.input(|input| input.key_pressed(egui::Key::Escape));
            return Some(if escaped {
                EditEnd::Discard
            } else {
                EditEnd::Keep
            });
        }
        if !response.has_focus() {
            response.request_focus();
        }
        None
    })
    .inner
}

/// The room at a watch row's right edge kept for its edit and remove buttons, so they sit beside
/// the type rather than over it, and the row does not shift when they appear.
const BUTTONS: f32 = 50.0;

struct Watch<'a> {
    index: usize,
    text: &'a str,
    /// What it came to at the last stop, and that stop.
    result: Option<(&'a Shown, &'a Watched)>,
}

impl<'a> Watch<'a> {
    /// The value it came to, with its parts.
    fn value(&self) -> Option<(&'a Shown, &'a Variable)> {
        match self.result? {
            (shown, Watched::Value(variable)) => Some((shown, variable)),
            (_, Watched::Error(_)) => None,
        }
    }

    fn show(&self, ui: &mut Ui, state: &mut PanelUi, actions: &mut Vec<PanelAction>) {
        let expands = self.value().is_some_and(|(_, v)| v.expand.is_some());
        let sense = if expands {
            Sense::click()
        } else {
            Sense::hover()
        };
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), sense);
        match self.result {
            Some((shown, Watched::Value(variable))) => {
                let tree = Tree {
                    shown,
                    open_rows: &state.open_rows,
                };
                self.value_row(ui, rect, &response, tree, variable, actions);
            }
            Some((_, Watched::Error(message))) => {
                paint_error(ui, rect, self.text, message, response.hovered());
            }
            None => paint_unknown(ui, rect, self.text, response.hovered()),
        }
        if response.hovered() || ui.rect_contains_pointer(rect) {
            let buttons = rect
                .with_min_x(rect.right() - BUTTONS)
                .with_max_x(rect.right() - 4.0);
            match row_buttons(ui, buttons, tr!("Edit expression"), tr!("Remove watch")) {
                Some(RowButton::Edit) => self.edit(state),
                Some(RowButton::Remove) => actions.push(PanelAction::RemoveWatch(self.index)),
                None => {}
            }
        }
        self.menu(&response, state, actions);
        if let Some((shown, variable)) = self.value() {
            let tree = Tree {
                shown,
                open_rows: &state.open_rows,
            };
            let lines = tree::watch_children(tree, self.index, variable);
            tree::show_rows(ui, &lines, tree, actions, false, None);
        }
    }

    fn value_row(
        &self,
        ui: &Ui,
        rect: Rect,
        response: &Response,
        tree: Tree<'_>,
        variable: &Variable,
        actions: &mut Vec<PanelAction>,
    ) {
        let key = format!("watch:{}", self.index);
        let named = Variable {
            name: self.text.to_owned(),
            ..variable.clone()
        };
        let open = tree.is_open(&key);
        tree::paint_variable(ui, rect, 0, &named, open, response.hovered(), BUTTONS);
        if let Some(reference) = &variable.expand {
            if response.clicked() {
                actions.push(PanelAction::ToggleRow {
                    key: key.clone(),
                    reference: reference.clone(),
                });
            }
            tree.ask_for_parts(&key, reference, actions);
        }
    }

    fn edit(&self, state: &mut PanelUi) {
        state.editing_watch = Some((self.index, self.text.to_owned()));
    }

    fn menu(&self, response: &Response, state: &mut PanelUi, actions: &mut Vec<PanelAction>) {
        egui::Popup::context_menu(response)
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
                    self.edit(state);
                    ui.close();
                }
                if kit::menu_item(ui, Icon::CopyDoc, copy_expression, true, false) {
                    ui.ctx().copy_text(self.text.to_owned());
                    ui.close();
                }
                if let Some((_, variable)) = self.value()
                    && kit::menu_item(ui, Icon::CopyDoc, copy_value, true, false)
                {
                    ui.ctx().copy_text(variable.full.clone());
                    ui.close();
                }
                if kit::menu_item(ui, Icon::Trash, remove, true, true) {
                    actions.push(PanelAction::RemoveWatch(self.index));
                    ui.close();
                }
            });
    }
}

/// A watch that has no value: its name as a variable's, and the reason in the error colour where
/// the value would be.
fn paint_error(ui: &Ui, rect: Rect, text: &str, message: &str, hovered: bool) {
    let variable = Variable {
        name: text.to_owned(),
        value: message.to_owned(),
        full: message.to_owned(),
        type_name: String::new(),
        is_na: false,
        assigned: false,
        changed: false,
        declaration: None,
        expand: None,
        age: None,
    };
    tree::paint_variable(ui, rect, 0, &variable, false, hovered, BUTTONS);
    // The reason is the value; draw it in the error colour over the faint one.
    let value_left = rect.left() + (rect.width() * 0.4).clamp(96.0, 240.0);
    ui.painter().rect_filled(
        rect.with_min_x(value_left - 2.0),
        0.0,
        ui.visuals().panel_fill,
    );
    ui.painter()
        .with_clip_rect(
            rect.with_min_x(value_left)
                .with_max_x(rect.right() - BUTTONS - 6.0),
        )
        .text(
            pos2(value_left, rect.center().y),
            Align2::LEFT_CENTER,
            message,
            FontId::proportional(kit::size::SUBHEADLINE),
            theme::syntax::string(),
        );
}

/// A watch no stop has evaluated yet.
fn paint_unknown(ui: &Ui, rect: Rect, text: &str, hovered: bool) {
    if hovered {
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
        pos2(rect.right() - BUTTONS - 12.0, rect.center().y),
        Align2::RIGHT_CENTER,
        "—",
        FontId::proportional(kit::size::BODY),
        theme::text_tertiary(),
    );
}
