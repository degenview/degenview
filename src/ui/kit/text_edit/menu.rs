//! The right-click menu of a text field: Cut, Copy, Paste and Select All.
//!
//! A field may sit in a popup, a picker or a row that commits when it is left, so the menu must not
//! take anything from around it: it keeps its own open state (egui holds one memory popup per
//! window, and a second would replace the one holding the field), tells a menu around the field
//! that a click on it is not one outside, and leaves the field its keyboard while it is used.

use crate::i18n::tr;
use crate::ui::icons::Icon;
use crate::ui::kit::focus::{take_escape, take_return};
use crate::ui::kit::menu::MENU_FRAME_MARGIN;
use crate::ui::kit::{
    MenuRow, menu_frame, menu_row, menu_scope, menu_separator, menu_width_for_rows,
};
use crate::ui::shortcut;
use eframe::egui::containers::menu::MenuState;
use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::text_edit::{TextEditOutput, TextEditState};
use eframe::egui::{self, Id, PointerButton, Pos2, Rect, Ui, ViewportCommand};

/// Where a field's menu is open, and the pass that last drew it: a field that was not drawn (a
/// closed sheet, another tab) does not bring its menu back.
#[derive(Clone, Copy)]
struct Open {
    at: Pos2,
    /// What the menu covered.
    rect: Rect,
    pass: u64,
}

/// Per window: two may draw a field of one id, and each counts its own passes.
fn open_key(ctx: &egui::Context, field: Id) -> Id {
    field.with(("edit-menu-open", ctx.viewport_id()))
}

fn shown_key(ctx: &egui::Context) -> Id {
    Id::unique("text-field-menu").with(ctx.viewport_id())
}

/// Whether any field's menu was open in this window's last pass. egui does not count it as an
/// open popup, so whatever asks that must ask this too ([`crate::ui::kit::focus::any_menu_open`]).
pub(crate) fn any_open(ctx: &egui::Context) -> bool {
    let (key, pass) = (shown_key(ctx), ctx.cumulative_pass_nr());
    ctx.data(|data| data.get_temp::<Shown>(key))
        .is_some_and(|shown| shown.pass + 1 >= pass)
}

/// The field whose menu a window showed last, and in which pass.
#[derive(Clone, Copy)]
struct Shown {
    field: Id,
    pass: u64,
}

/// Gives Esc and Return to an open menu before anything reads them: what holds the field (a sheet,
/// a picker, the charts) may look for a key before the field is drawn. Esc closes the menu; Return
/// does nothing, so that it does not answer for what lies under it.
struct MenuKeys;

impl egui::Plugin for MenuKeys {
    fn debug_name(&self) -> &'static str {
        "text_field_menu"
    }

    fn on_begin_pass(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx();
        if !any_open(ctx) {
            return;
        }
        let key = shown_key(ctx);
        let Some(shown) = ctx.data(|data| data.get_temp::<Shown>(key)) else {
            return;
        };
        take_return(ctx);
        if take_escape(ctx) {
            let open = open_key(ctx, shown.field);
            ctx.data_mut(|data| {
                data.remove::<Open>(open);
                data.remove::<Shown>(key);
            });
            // egui let go of the field on the press: it stays.
            ctx.memory_mut(|memory| memory.request_focus(shown.field));
        }
    }
}

/// The menu of `field`, if it was open in this window's last pass.
fn open_menu(ctx: &egui::Context, field: Id) -> Option<Open> {
    let (key, pass) = (open_key(ctx, field), ctx.cumulative_pass_nr());
    ctx.data(|data| data.get_temp::<Open>(key))
        .filter(|open| open.pass + 1 >= pass)
}

/// Whether the pointer is on the open menu of `field`. A click there must leave the field its
/// keyboard; one anywhere else takes it, as with no menu up, so that what the field holds is
/// committed before the click is acted on.
pub(super) fn pointer_on_menu(ctx: &egui::Context, field: Id) -> bool {
    open_menu(ctx, field).is_some_and(|open| {
        ctx.input(|input| input.pointer.interact_pos())
            .is_some_and(|pointer| open.rect.contains(pointer))
    })
}

/// Gives back the selection a right press on it took: egui puts the caret where any button goes
/// down, which would leave Cut and Copy nothing and have Paste add to the text instead of
/// replacing it. A press outside the selection moves the caret there, as it does elsewhere.
pub(super) fn keep_selection(ui: &Ui, output: &TextEditOutput, before: Option<CCursorRange>) {
    let Some(before) = before.filter(|range| range.primary != range.secondary) else {
        return;
    };
    let response = &output.response.response;
    let right = ui.input(|input| {
        input.pointer.button_down(PointerButton::Secondary)
            || input.pointer.button_released(PointerButton::Secondary)
    });
    if !right || !response.contains_pointer() {
        return;
    }
    let Some(pointer) = ui.input(|input| input.pointer.interact_pos()) else {
        return;
    };
    let pointer = ui
        .ctx()
        .layer_transform_from_global(response.layer_id)
        .map_or(pointer, |from_global| from_global * pointer);
    let at = output
        .galley
        .cursor_from_pos(pointer - output.galley_pos)
        .index;
    let [first, last] = before.sorted_cursors();
    if at < first.index || at > last.index {
        return;
    }
    let mut state = output.state.clone();
    state.cursor.set_char_range(Some(before));
    state.store(ui.ctx(), response.id);
    ui.ctx().request_repaint();
}

/// What the field holds that the menu's rows depend on.
pub(super) struct Field {
    pub editable: bool,
    /// A password's text is not put on the clipboard.
    pub secret: bool,
}

#[derive(Clone, Copy)]
enum Action {
    Cut,
    Copy,
    Paste,
    SelectAll,
}

/// Opens the menu on a right-click of the field and runs what is chosen from it.
pub(super) fn show(ui: &Ui, output: &TextEditOutput, field: Field) {
    let response = &output.response.response;
    let ctx = ui.ctx().clone();
    let id = response.id;
    let key = open_key(&ctx, id);
    let at = if response.secondary_clicked() {
        ctx.memory_mut(|memory| memory.request_focus(id));
        response.interact_pointer_pos()
    } else {
        open_menu(&ctx, id).map(|open| open.at)
    };
    let Some(at) = at else {
        ctx.data_mut(|data| data.remove::<Open>(key));
        return;
    };
    let length = output.galley.text().chars().count();
    let selected = TextEditState::load(&ctx, id)
        .and_then(|state| state.cursor.char_range())
        .is_some_and(|range| range.primary != range.secondary);
    let taken = selected && !field.secret;
    let rows = [
        (
            Some(Icon::Scissors),
            tr!("Cut"),
            shortcut::CUT.label(),
            taken && field.editable,
            Action::Cut,
        ),
        (
            Some(Icon::CopyDoc),
            tr!("Copy"),
            shortcut::COPY.label(),
            taken,
            Action::Copy,
        ),
        (
            Some(Icon::Clipboard),
            tr!("Paste"),
            shortcut::PASTE.label(),
            field.editable,
            Action::Paste,
        ),
        (
            None,
            tr!("Select All"),
            shortcut::SELECT_ALL.label(),
            length > 0,
            Action::SelectAll,
        ),
    ];
    let labels: Vec<(&str, Option<&str>)> = rows
        .iter()
        .map(|(_, label, keys, ..)| (*label, Some(keys.as_str())))
        .collect();
    let width = menu_width_for_rows(ui, &labels, 0.0);

    let popup_id = id.with("edit-menu");
    // A menu the field sits in takes this one for its submenu, so a click here is not outside it.
    MenuState::from_ui(ui, |state, _| state.open_item = Some(popup_id));
    let mut open = true;
    let mut chosen = None;
    let menu = egui::Popup::menu(response)
        .id(popup_id)
        .open_bool(&mut open)
        .at_position(at)
        .frame(menu_frame())
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .width(width)
        .show(|ui| {
            menu_scope(ui, 0.0);
            ui.set_width(width - MENU_FRAME_MARGIN);
            for (icon, label, keys, enabled, action) in &rows {
                if matches!(action, Action::SelectAll) {
                    menu_separator(ui);
                }
                let row = MenuRow {
                    icon: *icon,
                    shortcut: Some(keys),
                    enabled: *enabled,
                    ..MenuRow::new(label)
                };
                if menu_row(ui, row).clicked() {
                    chosen = Some(*action);
                    ui.close();
                }
            }
        });

    // A right-click elsewhere in the field moves the menu there rather than closing it.
    if (!open && !response.secondary_clicked()) || chosen.is_some() {
        ctx.data_mut(|data| data.remove::<Open>(key));
    } else if let Some(menu) = menu {
        let pass = ctx.cumulative_pass_nr();
        let rect = menu.response.rect;
        // Added once; egui ignores the rest.
        ctx.add_plugin(MenuKeys);
        let shown = shown_key(&ctx);
        ctx.data_mut(|data| {
            data.insert_temp(key, Open { at, rect, pass });
            data.insert_temp(shown, Shown { field: id, pass });
        });
    }

    let Some(action) = chosen else {
        return;
    };
    ctx.memory_mut(|memory| memory.request_focus(id));
    match action {
        // The platform answers with the matching event next frame, which the field handles like
        // the key.
        Action::Cut => ctx.send_viewport_cmd(ViewportCommand::RequestCut),
        Action::Copy => ctx.send_viewport_cmd(ViewportCommand::RequestCopy),
        Action::Paste => ctx.send_viewport_cmd(ViewportCommand::RequestPaste),
        Action::SelectAll => {
            let mut state = TextEditState::load(&ctx, id).unwrap_or_default();
            state.cursor.set_char_range(Some(CCursorRange::two(
                CCursor::new(0),
                CCursor::new(length),
            )));
            state.store(&ctx, id);
        }
    }
    ctx.request_repaint();
}
