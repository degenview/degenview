//! The text area's right-click menu.

use crate::i18n::tr;
use crate::pine_studio::editor::edit_actions::{EditAction, clipboard};
use crate::pine_studio::editor::page::Page;
use crate::pine_studio::editor::{EditorState, cursor};
use crate::ui::icons::Icon;
use crate::ui::{kit, shortcut};
use eframe::egui::{self, Pos2, Ui};
use std::ops::Range;

/// Where the menu was opened: the character it is about, and the place on screen, for the list its
/// "Find Usages" opens.
#[derive(Clone, Copy)]
pub(super) struct Target {
    index: usize,
    pos: Pos2,
}

enum MenuAction {
    Clipboard(EditAction),
    Definition(Range<usize>),
    FindUsages(Target),
    Rename(usize),
}

/// Shows the menu and runs what was chosen in it, which only moves the caret or opens something:
/// the text does not change here.
pub(in crate::pine_studio::editor) fn context_menu(
    ctx: &egui::Context,
    state: &mut EditorState,
    response: &egui::Response,
    page: &Page,
) {
    if response.secondary_clicked()
        && let Some(pos) = response.interact_pointer_pos()
        && !ctx.input(|input| input.modifiers.shift)
    {
        state.nav.menu = Some(Target {
            index: page.index_at(pos),
            pos,
        });
    }
    let mut action = None;
    kit::context_popup(response).show(|ui| action = rows(ui, state));
    match action {
        Some(MenuAction::Clipboard(action)) => clipboard(ctx, state, action),
        Some(MenuAction::Definition(range)) => state.go_to_range(ctx, range),
        Some(MenuAction::FindUsages(target)) => {
            state.find_usages(ctx, target.index, target.pos);
        }
        Some(MenuAction::Rename(index)) => {
            state.begin_rename(index);
        }
        None => {}
    }
}

/// The menu's rows. Returns what was chosen.
fn rows(ui: &mut Ui, state: &mut EditorState) -> Option<MenuAction> {
    let (cut, copy, paste) = (
        shortcut::CUT.label(),
        shortcut::COPY.label(),
        shortcut::PASTE.label(),
    );
    let (definition_hint, rename_hint) = (
        shortcut::GO_TO_DEFINITION.label(),
        shortcut::RENAME_SYMBOL.label(),
    );
    kit::menu_scope(ui, 0.0);
    kit::menu_fit_rows(
        ui,
        &[
            (tr!("Cut"), Some(&cut)),
            (tr!("Copy"), Some(&copy)),
            (tr!("Paste"), Some(&paste)),
            (tr!("Go to Definition"), Some(&definition_hint)),
            (tr!("Find Usages"), None),
            (tr!("Rename Symbol…"), Some(&rename_hint)),
        ],
    );
    let mut action = None;
    let selected = cursor::has_selection(ui.ctx(), state.id);
    for (icon, label, hint, enabled, chosen) in [
        (Icon::Scissors, tr!("Cut"), &cut, selected, EditAction::Cut),
        (
            Icon::CopyDoc,
            tr!("Copy"),
            &copy,
            selected,
            EditAction::Copy,
        ),
        (
            Icon::Clipboard,
            tr!("Paste"),
            &paste,
            true,
            EditAction::Paste,
        ),
    ] {
        let row = kit::MenuRow {
            icon: Some(icon),
            shortcut: Some(hint),
            enabled,
            ..kit::MenuRow::new(label)
        };
        if kit::menu_row(ui, row).clicked() {
            action = Some(MenuAction::Clipboard(chosen));
            ui.close();
        }
    }
    kit::menu_separator(ui);

    // Analysed when the menu is open, not on every frame the editor is drawn.
    let analysis = state.analysis();
    let table = &analysis.symbols;
    let target = state.nav.menu;
    let named = target.filter(|target| table.name_at(target.index).is_some());
    let definition = target.and_then(|target| table.definition_of(target.index));
    let called = target.filter(|target| {
        table
            .usages_of(target.index)
            .is_some_and(|calls| !calls.is_empty())
    });
    for (icon, label, hint, chosen) in [
        (
            Icon::ArrowUpRight,
            tr!("Go to Definition"),
            Some(definition_hint.as_str()),
            definition.map(MenuAction::Definition),
        ),
        (
            Icon::Magnifier,
            tr!("Find Usages"),
            None,
            called.map(MenuAction::FindUsages),
        ),
        (
            Icon::Pencil,
            tr!("Rename Symbol…"),
            Some(rename_hint.as_str()),
            named.map(|target| MenuAction::Rename(target.index)),
        ),
    ] {
        if kit::menu_item_with_shortcut(ui, icon, label, hint, chosen.is_some(), false) {
            action = chosen;
            ui.close();
        }
    }
    action
}

#[cfg(test)]
impl EditorState {
    /// The character the context menu was opened on.
    pub fn menu_target(&self) -> Option<usize> {
        self.nav.menu.map(|target| target.index)
    }
}
