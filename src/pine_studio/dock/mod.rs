//! The Pine editor docked beside a chart, as TradingView's: the script's menu, Add to chart and
//! Save over the code, with the problems under it. The chart next to it is what the script is
//! tried on; the preview chart, inputs, report, debugger, profiler and assistant are in the Pine
//! Studio tab, which the `…` menu moves the editor to.

use super::commands::Cmd;
use super::editor::{self, status::ProblemsChip};
use super::library::prefs::LayoutPrefs;
use super::{ChartInfo, PineStudio, PineStudioAction, drawer, workspace};
use crate::host::editor_theme::EditorThemeHost;
use crate::i18n::tr;
use crate::model::pine::script::{CompileStatus, ScriptId, ScriptType};
use crate::store::SharedStore;
use crate::store::scripts::ScriptStore;
use crate::ui::icons::Icon;
use crate::ui::kit;
use crate::ui::kit::bar::{self, Button, Item};
use crate::ui::shortcut;
use crate::ui::theme;
use eframe::egui::{self, Id, RectAlign, Response, Ui};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};

const KEY: &str = "pineStudio.dock";

/// What the docked editor remembers, apart from the Pine Studio tab's layout.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
struct Prefs {
    /// The script opened last.
    script_id: Option<String>,
    /// The panel's width; 0 until it was dragged.
    width: f32,
    problems_open: bool,
}

pub(super) struct Dock {
    prefs: Prefs,
    saved: Prefs,
    /// A field of the panel had the keyboard when it was last drawn.
    keyboard: bool,
    /// The panel is coming up: a script is put in it if it has none.
    opening: bool,
}

impl Dock {
    pub(super) fn save(&mut self, shared: &SharedStore, script_id: Option<&str>) {
        self.prefs.script_id = script_id.map(str::to_owned);
        if self.prefs != self.saved
            && let Ok(store) = shared.lock()
            && store.set_setting(KEY, &self.prefs).is_ok()
        {
            self.saved = self.prefs.clone();
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BarAction {
    AddToChart,
    Save,
    Close,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BarMenu {
    Script,
    More,
}

type BarButton = Button<BarAction, BarMenu>;
/// One side of the header.
type BarItems = Vec<Item<BarAction, BarMenu>>;

/// What the header shows.
#[derive(Default)]
struct BarState {
    /// The open script's name.
    script_name: Option<String>,
    dirty: bool,
    /// The focused chart already runs the open script: saving updates it.
    on_chart: bool,
    /// The open script can be put on a chart: there is a chart, and it compiles.
    can_add: bool,
}

fn items(state: &BarState) -> (BarItems, BarItems) {
    let open = state.script_name.is_some();
    let mut script = BarButton::new("script", tr!("Script menu"))
        .icon(Icon::DocText)
        .label(state.script_name.as_deref().unwrap_or(tr!("Scripts")))
        .chevron()
        .with_menu(BarMenu::Script);
    script.keep_label = true;

    let (label, tip) = if state.on_chart {
        (
            tr!("Update on chart"),
            tr!("Save the script and update it on the chart"),
        )
    } else {
        (
            tr!("Add to chart"),
            tr!("Add the script to the focused chart"),
        )
    };
    let add = BarButton::new("add", tip)
        .icon(Icon::PlayFill)
        .label(label)
        .enabled(state.can_add && (!state.on_chart || state.dirty))
        .on_click(BarAction::AddToChart);
    let save = BarButton::new("save", shortcut::SAVE.hint(tr!("Save")))
        .icon(Icon::Download)
        .enabled(open && state.dirty)
        .on_click(BarAction::Save);

    let left = vec![
        Item::Button(script),
        Item::Separator,
        Item::Button(add),
        Item::Button(save),
    ];
    let right = vec![
        Item::Button(
            BarButton::new("more", tr!("More"))
                .icon(Icon::Ellipsis)
                .with_menu(BarMenu::More),
        ),
        Item::Button(
            BarButton::new("close", tr!("Close the Pine Editor"))
                .icon(Icon::Xmark)
                .on_click(BarAction::Close),
        ),
    ];
    (left, right)
}

/// The script's own menu, as TradingView's under its name.
fn script_menu(
    ui: &Ui,
    response: &Response,
    script: Option<(&ScriptId, bool)>,
    cmds: &mut Vec<Cmd>,
) {
    let save = shortcut::SAVE.label();
    let open = shortcut::OPEN_SCRIPT_PICKER.label();
    let rows = [
        (tr!("Save"), Some(save.as_str())),
        (tr!("Make a Copy"), None),
        (tr!("Rename…"), None),
        (tr!("New Script…"), None),
        (tr!("Open Script…"), Some(open.as_str())),
    ];
    kit::fitted_menu_rows(ui, response, RectAlign::BOTTOM_START, &rows, |ui| {
        let dirty = script.is_some_and(|(_, dirty)| dirty);
        let mut pick = |ui: &mut Ui, row: usize, icon, enabled, cmd: Option<Cmd>| {
            let (label, hint) = rows[row];
            if kit::menu_item_with_shortcut(ui, icon, label, hint, enabled, false) {
                cmds.extend(cmd);
                ui.close();
            }
        };
        let id = script.map(|(id, _)| id.clone());
        pick(ui, 0, Icon::Download, dirty, Some(Cmd::Save));
        pick(
            ui,
            1,
            Icon::CopyDoc,
            id.is_some(),
            id.clone().map(Cmd::Duplicate),
        );
        pick(ui, 2, Icon::Pencil, id.is_some(), id.map(Cmd::BeginRename));
        ui.separator();
        pick(ui, 3, Icon::Plus, true, Some(Cmd::NewScript));
        pick(ui, 4, Icon::DocText, true, Some(Cmd::OpenScriptPicker));
    });
}

/// The `…` menu: the editor's settings and where else it can be opened.
fn more_menu(
    ui: &Ui,
    response: &Response,
    cmds: &mut Vec<Cmd>,
    actions: &mut Vec<PineStudioAction>,
) {
    let rows = [
        tr!("Open in New Tab"),
        tr!("Open in New Window"),
        tr!("Editor Settings…"),
    ];
    kit::fitted_menu(ui, response, RectAlign::BOTTOM_END, &rows, |ui| {
        if kit::menu_item(ui, Icon::ArrowUpRightSquare, rows[0], true, false) {
            actions.push(PineStudioAction::OpenInTab { new_window: false });
            ui.close();
        }
        if kit::menu_item(ui, Icon::MacWindow, rows[1], true, false) {
            actions.push(PineStudioAction::OpenInTab { new_window: true });
            ui.close();
        }
        ui.separator();
        if kit::menu_item(ui, Icon::Gear, rows[2], true, false) {
            cmds.push(Cmd::OpenThemeSettings);
            ui.close();
        }
    });
}

impl PineStudio {
    /// The editor to dock beside a chart. `id` is the chart tab's.
    pub fn docked(id: u64, shared: SharedStore, themes: EditorThemeHost) -> Self {
        Self::docked_with_store(id, shared, themes, ScriptStore::default_location())
    }

    pub(crate) fn docked_with_store(
        id: u64,
        shared: SharedStore,
        themes: EditorThemeHost,
        script_store: Option<ScriptStore>,
    ) -> Self {
        let prefs: Prefs = shared
            .lock()
            .ok()
            .and_then(|store| store.setting(KEY))
            .unwrap_or_default();
        let mut studio = Self {
            themes,
            ..Self::with_script_store(id, shared.clone(), script_store)
        };
        // A first use opens what the Pine Studio tab had open.
        studio.prefs = LayoutPrefs {
            selected_script_id: prefs
                .script_id
                .clone()
                .or_else(|| studio.prefs.selected_script_id.clone()),
            ..studio.prefs
        };
        studio.dock = Some(Dock {
            saved: prefs.clone(),
            prefs,
            keyboard: false,
            opening: true,
        });
        studio
    }

    /// The panel was closed, so the next frame is it coming up again.
    pub fn panel_closed(&mut self) {
        if let Some(dock) = self.dock.as_mut() {
            dock.opening = true;
        }
    }

    /// A panel coming up with nothing open shows the script it had last, or starts a new one, as
    /// TradingView's starts an untitled script.
    fn fill_empty_panel(&mut self) {
        if !self
            .dock
            .as_mut()
            .is_some_and(|dock| std::mem::take(&mut dock.opening))
        {
            return;
        }
        self.ensure_loaded();
        if self.open.is_some() {
            return;
        }
        let last = self
            .prefs
            .selected_script_id
            .clone()
            .filter(|id| self.scripts.iter().any(|script| script.id == *id));
        let id = last.or_else(|| {
            let script = self.with_store(|store| {
                store.create(tr!("Untitled script"), ScriptType::Indicator, None, true)
            })?;
            self.refresh();
            Some(script.id)
        });
        if let Some(id) = id {
            self.open_script(&id);
        }
    }

    /// The script open in the docked editor, for the session to restore.
    pub fn open_script_id(&self) -> Option<&str> {
        self.open.as_ref().map(|open| open.id.as_str())
    }

    /// Opens `id` in the editor, for a restored session.
    pub fn show_script(&mut self, id: &str) {
        self.ensure_loaded();
        if self.open_script_id() != Some(id) && self.scripts.iter().any(|s| s.id == id) {
            self.open_script(id);
        }
    }

    /// The panel's remembered width, 0 before it was ever dragged.
    pub fn dock_width(&self) -> f32 {
        self.dock.as_ref().map_or(0.0, |dock| dock.prefs.width)
    }

    pub fn set_dock_width(&mut self, width: f32) {
        if let Some(dock) = self.dock.as_mut() {
            dock.prefs.width = width;
        }
    }

    /// Whether the docked editor had the keyboard when last drawn: the chart's shortcuts are off.
    pub fn dock_has_keyboard(&self) -> bool {
        self.dock.as_ref().is_some_and(|dock| dock.keyboard)
    }

    /// A picker, sheet or question of the editor's lies over the tab.
    pub fn has_modal(&self) -> bool {
        self.picker.is_open()
            || self.sheet.is_some()
            || self.error.is_some()
            || self.exit_prompt.is_some()
    }

    /// The docked editor's frame, filling `ui` (the chart tab's side panel).
    pub fn dock_ui(&mut self, ui: &mut Ui, chart: Option<ChartInfo>) -> Vec<PineStudioAction> {
        self.chart = chart;
        let ctx = ui.ctx().clone();
        let panel = ui.max_rect();
        self.begin_frame(&ctx);
        self.fill_empty_panel();
        if self.dock_has_keyboard() {
            self.shortcuts(&ctx);
        }
        self.picker_ui(&ctx);

        egui::Panel::top(Id::unique(("pine-dock-bar", self.id)))
            .exact_size(bar::HEIGHT)
            .resizable(false)
            .frame(egui::Frame::new().fill(theme::chrome()))
            .show(ui, |ui| self.dock_bar(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::background()))
            .show(ui, |ui| self.dock_body(ui));

        self.sheets_ui(&ctx);
        self.apply_cmds(&ctx);
        self.end_frame(&ctx);

        let layer = ui.layer_id();
        let keyboard = ctx
            .memory(|memory| memory.focused())
            .and_then(|id| ctx.read_response(id))
            .is_some_and(|response| {
                response.layer_id == layer && panel.intersects(response.interact_rect)
            });
        if let Some(dock) = self.dock.as_mut() {
            dock.keyboard = keyboard;
        }
        std::mem::take(&mut self.actions)
    }

    fn dock_bar(&mut self, ui: &mut Ui) {
        let open = self.open.as_ref();
        let has_chart = self.chart.is_some();
        let state = BarState {
            script_name: open.map(|open| open.name.clone()),
            dirty: open.is_some_and(|open| open.editor.is_dirty()),
            on_chart: open.is_some_and(|open| {
                self.chart.as_ref().is_some_and(|chart| {
                    chart
                        .instances
                        .iter()
                        .any(|i| i.script_id.as_deref() == Some(open.id.as_str()))
                })
            }),
            can_add: has_chart
                && open.is_some_and(|open| {
                    open.script_type != ScriptType::Library
                        && open.editor.status != CompileStatus::Error
                }),
        };
        let script = open.map(|open| (open.id.clone(), open.editor.is_dirty()));
        let on_chart = state.on_chart;
        let (left, right) = items(&state);
        let mut menu_cmds = Vec::new();
        let mut menu_actions = Vec::new();
        let pressed = bar::show(ui, &left, &right, |ui, menu, response, _| match menu {
            BarMenu::Script => script_menu(
                ui,
                response,
                script.as_ref().map(|(id, dirty)| (id, *dirty)),
                &mut menu_cmds,
            ),
            BarMenu::More => more_menu(ui, response, &mut menu_cmds, &mut menu_actions),
        });
        self.cmds.extend(menu_cmds);
        self.actions.extend(menu_actions);
        for action in pressed {
            match action {
                BarAction::Save => self.cmds.push(Cmd::Save),
                BarAction::AddToChart => self.add_open_to_chart(on_chart),
                BarAction::Close => self.actions.push(PineStudioAction::CloseDock),
            }
        }
    }

    /// Saves what is typed, then puts the script on the chart, unless the chart runs it already:
    /// saving updates it there.
    fn add_open_to_chart(&mut self, on_chart: bool) {
        self.save_open();
        let Some(open) = self.open.as_ref() else {
            return;
        };
        // A save that was refused (the file changed outside the app) has asked about it.
        if !open.editor.is_dirty() && !on_chart {
            self.cmds.push(Cmd::AddToChart(open.id.clone()));
        }
    }

    fn dock_body(&mut self, ui: &mut Ui) {
        if self.open.is_none() {
            if self.loaded && self.scripts.is_empty() {
                self.empty_library(ui);
            } else {
                self.no_script_open(ui);
            }
            return;
        }
        let problems_open = self.dock.as_ref().is_some_and(|d| d.prefs.problems_open);
        let cmds = RefCell::new(Vec::new());
        let changed = Cell::new(false);
        let mut toggle = false;
        let id = self.id;
        if let Some(open) = self.open.as_mut() {
            let chip = ProblemsChip::of(&open.editor);
            let changes = open.editor.changes();
            egui::Panel::bottom(Id::unique(("pine-dock-status", id)))
                .exact_size(drawer::bottom_bar::HEIGHT)
                .resizable(false)
                .show_separator_line(false)
                .frame(egui::Frame::NONE)
                .show(ui, |ui| {
                    let bar = ui.max_rect();
                    // The chip opens the list here; Pine Studio's preview has a tab for it.
                    toggle = editor::status_bar(ui, bar, &open.editor, &changes, Some(&chip))
                        .is_some_and(|response| {
                            response
                                .interact(egui::Sense::click())
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                        });
                });
            if problems_open {
                let problems = open.editor.diagnostics.clone();
                egui::Panel::bottom(Id::unique(("pine-dock-problems", id)))
                    .resizable(true)
                    .default_size(160.0)
                    .min_size(80.0)
                    .frame(egui::Frame::new().fill(theme::background()))
                    .show(ui, |ui| {
                        if let Some(diagnostic) =
                            drawer::problems(ui, &problems, &mut self.problems_copied)
                        {
                            cmds.borrow_mut().push(Cmd::Reveal(diagnostic));
                        }
                    });
            }
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(theme::background()))
                .show(ui, |ui| {
                    workspace::editor_with_banner(ui, open, &cmds, &changed, editor::show_text);
                });
        }
        if toggle && let Some(dock) = self.dock.as_mut() {
            dock.prefs.problems_open = !dock.prefs.problems_open;
        }
        // Breakpoints belong to the debugger, which is in the Pine Studio tab.
        self.cmds.extend(
            cmds.into_inner()
                .into_iter()
                .filter(|cmd| !matches!(cmd, Cmd::Gutter(_))),
        );
        if changed.get()
            && let Some(open) = self.open.as_mut()
        {
            open.editor.request_compile();
        }
    }
}

#[cfg(test)]
mod tests;
