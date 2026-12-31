//! The editor header's two menus: the script's own, under its name, and the `…` menu with the
//! editor's Edit and Theme rows. Every item of the editor's context menus is in one of them, with
//! its shortcut, so nothing is reachable only by right-clicking.
//!
//! The rows are plain data (`entry`) built from the state each frame a menu is wanted; the Edit
//! rows' state comes from the editor lazily, since it copies the undo history.
//!
//! A native menu leaves the caret where it was; a click on a button of the header would take the
//! keyboard from the editor, and an editor without it collapses its selection (so Cut and Copy
//! would grey out as the menu opens). So while a menu is up, and for the frame after a row was
//! chosen, the header gives the keyboard back to the editor, if the editor had it when the menu
//! was opened ([`keep_keyboard`]).

mod edit;
mod entry;
mod file;
mod themes;

#[cfg(test)]
mod tests;

use super::commands::Cmd;
use super::editor::EditorMenuState;
use crate::host::editor_theme::EditorThemeHost;
use crate::i18n::{tr, tr_c};
use crate::ui::icons::Icon;
use crate::ui::kit;
use eframe::egui::{self, Id, RectAlign, Response, Ui};
use entry::{Entry, Item, Submenu, grouped};
pub(super) use file::FileState;

/// What the header's menus remember between frames about the editor's keyboard.
#[derive(Clone, Copy, Default)]
struct KeptKeyboard {
    /// A menu is up and the editor had the keyboard when it was opened.
    holding: bool,
    /// A row was chosen last frame, whose click took the keyboard from the editor.
    hand_back: bool,
}

/// Works out whether the editor keeps the keyboard this frame and gives it back if so. Runs
/// before the editor is drawn, so the field never sees a frame without it. Only a keyboard nobody
/// holds is given back: a field that took it since (the find bar, the picker's search, a sheet's
/// name) keeps it, and the header stops holding.
pub(super) fn keep_keyboard(ctx: &egui::Context, editor: Id, up: bool, chosen: bool) {
    let mut kept: KeptKeyboard = ctx
        .data(|data| data.get_temp(kept_id()))
        .unwrap_or_default();
    let focused = ctx.memory(|memory| memory.focused());
    let free = focused.is_none_or(|id| id == editor);
    kept.holding = up && free && (kept.holding || focused == Some(editor));
    if free && (kept.holding || kept.hand_back) {
        ctx.memory_mut(|memory| memory.request_focus(editor));
    }
    kept.hand_back = kept.holding && chosen;
    ctx.data_mut(|data| data.insert_temp(kept_id(), kept));
}

fn kept_id() -> Id {
    Id::unique("pine-editor-menu-keyboard")
}

/// The script's menu, under its name. With no script open it offers only what starts one.
pub(super) fn script_menu(
    ui: &Ui,
    response: &Response,
    script: Option<&FileState>,
    chosen: &mut Vec<Cmd>,
) {
    let entries = match script {
        Some(script) => file::entries(script),
        None => file::without_script(),
    };
    show(ui, response, RectAlign::BOTTOM_START, entries, chosen);
}

/// What the chart has to report of the open script.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Report {
    /// A `strategy()`'s figures.
    Strategy,
    /// The `alert()` calls an indicator fired.
    Alerts,
}

/// The `…` menu. `editor` gives the editor's state, asked for only while the menu is up.
pub(super) fn more_menu(
    ui: &Ui,
    response: &Response,
    editor: impl FnOnce() -> EditorMenuState,
    themes: &EditorThemeHost,
    report: Option<Report>,
    chosen: &mut Vec<Cmd>,
) {
    if !is_open(ui.ctx(), response) && !response.clicked() {
        return;
    }
    let entries = more_entries(&editor(), themes, report);
    show(ui, response, RectAlign::BOTTOM_END, entries, chosen);
}

fn more_entries(
    editor: &EditorMenuState,
    themes: &EditorThemeHost,
    report: Option<Report>,
) -> Vec<Entry> {
    let (label, icon) = match report {
        Some(Report::Alerts) => (tr!("Alerts"), Icon::Bell),
        _ => (tr!("Strategy Report"), Icon::ChartUptrend),
    };
    grouped(vec![
        vec![
            Submenu::new(tr_c!("menu bar", "Edit"), edit::entries(editor))
                .icon(Icon::Pencil)
                .into(),
            Submenu::new(tr!("Theme"), themes::entries(&themes.choices()))
                .icon(Icon::Sliders)
                .into(),
        ],
        vec![
            Item::new(label, Cmd::ShowReport)
                .icon(icon)
                .enabled(report.is_some())
                .into(),
        ],
        vec![
            Item::new(tr!("Editor Settings…"), Cmd::OpenThemeSettings)
                .icon(Icon::Gear)
                .into(),
        ],
    ])
}

/// Whether the menu under `response` is up.
pub(super) fn is_open(ctx: &egui::Context, response: &Response) -> bool {
    egui::Popup::is_id_open(ctx, egui::Popup::default_response_id(response))
}

/// A pull-down as wide as its rows.
fn show(
    ui: &Ui,
    response: &Response,
    align: RectAlign,
    entries: Vec<Entry>,
    chosen: &mut Vec<Cmd>,
) {
    let measured = entry::measured(&entries);
    kit::fitted_menu_rows(ui, response, align, &entry::as_rows(&measured), |ui| {
        entry::show(ui, entries, chosen)
    });
}
