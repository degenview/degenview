//! The Pine editor docked beside a chart, as TradingView's: the script's menu, Add to chart and
//! Save over the code, with the problems under it. The chart next to it is what the script is
//! tried on; the preview chart, inputs, report, debugger, profiler and assistant are in the Pine
//! Studio tab, which the `…` menu moves the editor to.

use super::commands::Cmd;
use super::editor::{self, status::Chip};
use super::library::prefs::{DrawerTab, LayoutPrefs};
use super::profiler::ui::TabView;
use super::rail::{self, RailState};
use super::run_bars::{ChartBars, HeldBars, RunBars};
use super::workspace::{AiPane, Code};
use super::{ChartInfo, PineStudio, PineStudioAction, drawer, profiler, workspace};
use crate::host::editor_theme::EditorThemeHost;
use crate::i18n::tr;
use crate::model::pine::instance::PineInstance;
use crate::model::pine::script::{CompileStatus, ScriptId, ScriptType};
use crate::store::SharedStore;
use crate::store::scripts::ScriptStore;
use crate::ui::PickKind;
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
    /// The panel's width; 0 until it was dragged.
    width: f32,
    /// The script opened last and what is open under the code.
    layout: LayoutPrefs,
}

pub(super) struct Dock {
    prefs: Prefs,
    saved: Prefs,
    /// A field of the panel had the keyboard when it was last drawn.
    keyboard: bool,
    /// The panel is coming up: a script is put in it if it has none.
    opening: bool,
    /// The focused chart's bars, kept while something here runs the script.
    bars: Option<HeldBars>,
    /// What the chart is waiting to have picked on it: the bar to stop at, or a range of bars.
    picking: Option<PickKind>,
    picked_bar: Option<i64>,
    picked_range: Option<(i64, i64)>,
    /// The bar "Scroll to bar" asked the chart to show.
    scroll_to: Option<i64>,
}

impl Dock {
    pub(super) fn save(&mut self, shared: &SharedStore, layout: &LayoutPrefs) {
        self.prefs.layout.clone_from(layout);
        if self.prefs != self.saved
            && let Ok(store) = shared.lock()
            && store.set_setting(KEY, &self.prefs).is_ok()
        {
            self.saved = self.prefs.clone();
        }
    }

    pub(super) fn bars(&self) -> Option<RunBars<'_>> {
        self.bars.as_ref().map(HeldBars::view)
    }

    pub(super) fn begin_bar_pick(&mut self) {
        self.picking = Some(PickKind::StopAtBar);
        self.picked_bar = None;
    }

    pub(super) fn cancel_bar_pick(&mut self) {
        self.picking.take_if(|kind| *kind == PickKind::StopAtBar);
    }

    pub(super) fn is_picking_bar(&self) -> bool {
        self.picking == Some(PickKind::StopAtBar)
    }

    pub(super) fn take_picked_bar(&mut self) -> Option<i64> {
        self.picked_bar.take()
    }

    pub(super) fn begin_range_pick(&mut self) {
        self.picking = Some(PickKind::LogsRange);
        self.picked_range = None;
    }

    pub(super) fn cancel_range_pick(&mut self) {
        self.picking.take_if(|kind| *kind == PickKind::LogsRange);
    }

    pub(super) fn is_picking_range(&self) -> bool {
        self.picking == Some(PickKind::LogsRange)
    }

    pub(super) fn take_picked_range(&mut self) -> Option<(i64, i64)> {
        self.picked_range.take()
    }

    pub(super) fn scroll_chart_to(&mut self, time_ms: i64) {
        self.scroll_to = Some(time_ms);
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
                .layout
                .selected_script_id
                .clone()
                .or_else(|| studio.prefs.selected_script_id.clone()),
            ..prefs.layout.clone()
        };
        studio.dock = Some(Dock {
            saved: prefs.clone(),
            prefs,
            keyboard: false,
            opening: true,
            bars: None,
            picking: None,
            picked_bar: None,
            picked_range: None,
            scroll_to: None,
        });
        studio
    }

    /// Whether the focused chart's bars are wanted: something here may run the script over them.
    pub fn wants_chart_bars(&self) -> bool {
        self.dock_has_keyboard()
            || self.prefs.debug_open
            || self.prefs.ai_open
            || self.profiler.is_on()
    }

    /// The focused chart's bars for this frame; `None` where there is no chart to run on.
    pub fn set_chart_bars(&mut self, bars: Option<ChartBars<'_>>, instances: &[PineInstance]) {
        let inputs = self
            .open_script_id()
            .map(|id| {
                self.inputs_for(id, instances)
                    .into_iter()
                    .map(|(name, value)| (name, value.into()))
                    .collect()
            })
            .unwrap_or_default();
        if let Some(dock) = self.dock.as_mut() {
            let held = dock.bars.take();
            dock.bars = bars.map(|bars| HeldBars::take(held, bars, inputs));
        }
    }

    /// The candle of the chart clicked for "Stop at bar", as its open time in milliseconds.
    pub fn pick_bar(&mut self, open_time_ms: i64) {
        if let Some(dock) = self.dock.as_mut() {
            dock.picked_bar = Some(open_time_ms);
            dock.picking = None;
        }
    }

    /// The range of bars dragged over on the chart for the Logs tab, as open times.
    pub fn pick_range(&mut self, range: (i64, i64)) {
        if let Some(dock) = self.dock.as_mut() {
            dock.picked_range = Some(range);
            dock.picking = None;
        }
    }

    /// What the chart is waiting to have picked on it for the panel.
    pub fn chart_pick(&self) -> Option<PickKind> {
        self.dock.as_ref()?.picking
    }

    pub fn cancel_chart_pick(&mut self) {
        if let Some(dock) = self.dock.as_mut() {
            dock.picking = None;
        }
    }

    /// The bars the chart marks: those the Logs tab is showing the messages of.
    pub fn logs_band(&self) -> Option<(i64, i64)> {
        (self.dock_drawer() == Some(DrawerTab::Logs))
            .then(|| self.filtered_range())
            .flatten()
    }

    /// The bar "Scroll to bar" asked for, once.
    pub fn take_chart_scroll(&mut self) -> Option<i64> {
        self.dock.as_mut()?.scroll_to.take()
    }

    /// The tab open under the docked editor, if it has what it shows.
    fn dock_drawer(&self) -> Option<DrawerTab> {
        let open = self.prefs.drawer_open.then_some(self.prefs.drawer_tab);
        open.filter(|tab| match tab {
            DrawerTab::Problems => true,
            DrawerTab::Profile => self.profiler.is_on(),
            DrawerTab::Logs => self.debug.has_logs(),
            DrawerTab::Inputs | DrawerTab::Report => false,
        })
    }

    /// The panel was closed, so the next frame is it coming up again.
    pub fn panel_closed(&mut self) {
        if let Some(dock) = self.dock.as_mut() {
            dock.opening = true;
            dock.picking = None;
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
            || self.ai.review.is_some()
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
            self.debug_shortcuts(&ctx);
            self.profiler_shortcuts(&ctx);
        }
        self.debug_frame(&ctx);
        self.profiler_frame(&ctx);
        self.picker_ui(&ctx);
        self.sync_logs_range();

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
        self.save_logs_prefs();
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
        // One list of problems for the chip, the list and the editor: what the compiler said plus
        // how the script failed when it was profiled.
        let (problems, runtime) = match self.open.as_ref() {
            Some(open) => {
                let compile = &open.editor.diagnostics;
                let runtime = self.runtime_problems(&open.editor.source, compile);
                (drawer::problems::combined(compile, &runtime), runtime)
            }
            None => return,
        };
        let setup = self.ai_setup();
        let profile_column = self.profiler.column(self.profiler_now.as_ref());
        let profile_status = self.profiler.status(self.profiler_now.as_ref());
        let lines_match = self.profiler.lines_match(self.profiler_now.as_ref());
        let Some(open) = self.open.as_mut() else {
            return;
        };
        open.editor.set_runtime_problems(runtime);
        let script_name = open.name.clone();
        let rail = RailState {
            preview: None,
            ..RailState::new(
                &self.prefs,
                profile_status.clone(),
                (open.script_type != ScriptType::Library).then(|| open.id.clone()),
            )
        };
        let drawer = self.dock_drawer();
        let has_logs = self.debug.has_logs();
        let cmds = RefCell::new(Vec::new());
        let changed = Cell::new(false);
        let mut chip_clicked = None;
        let id = self.id;
        let assistant = RefCell::new(&mut self.ai);
        let ai_pane = AiPane {
            assistant: &assistant,
            setup: &setup,
            script_name: &script_name,
        };
        let shared = RefCell::new((&mut self.prefs, &mut self.debug));
        let logs_state = &mut self.logs.view;
        let profiler = &self.profiler;
        let copied_at = &mut self.problems_copied;
        let script = &mut self.open;
        rail::show(ui, &rail, &cmds, |ui| {
            if let Some(open) = script.as_mut() {
                // The chips open their lists here; Pine Studio's preview has tabs for them. The
                // logs are a debugging session's, so theirs comes and goes with it.
                let mut chips = vec![(DrawerTab::Problems, Chip::problems(&open.editor))];
                if has_logs {
                    chips.push((DrawerTab::Logs, Chip::logs()));
                }
                let changes = open.editor.changes();
                egui::Panel::bottom(Id::unique(("pine-dock-status", id)))
                    .exact_size(drawer::bottom_bar::HEIGHT)
                    .resizable(false)
                    .show_separator_line(false)
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| {
                        let bar = ui.max_rect();
                        let shown: Vec<&Chip> = chips.iter().map(|(_, chip)| chip).collect();
                        let responses = editor::status_bar(ui, bar, &open.editor, &changes, &shown);
                        for ((tab, _), response) in chips.iter().zip(responses) {
                            let response = response
                                .interact(egui::Sense::click())
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                            if response.clicked() {
                                chip_clicked = Some(*tab);
                            }
                        }
                    });
            }
            if let Some(tab) = drawer {
                egui::Panel::bottom(Id::unique(("pine-dock-drawer", id)))
                    .resizable(true)
                    // The share of its pane Pine Studio's drawer takes.
                    .default_size(ui.available_height() * 0.38)
                    .min_size(80.0)
                    .frame(egui::Frame::new().fill(theme::background()))
                    .show(ui, |ui| {
                        ui.take_available_space();
                        if tab == DrawerTab::Logs {
                            let guard = shared.borrow();
                            drawer::logs::tab(ui, None, guard.1, logs_state, &script_name, &cmds);
                        } else if tab == DrawerTab::Profile {
                            let view = TabView {
                                status: &profile_status,
                                profile: profiler.profile(),
                                lines_match,
                            };
                            for action in profiler::ui::tab(ui, &view) {
                                cmds.borrow_mut().push(Cmd::from(action));
                            }
                        } else if let Some(diagnostic) = drawer::problems(ui, &problems, copied_at)
                        {
                            cmds.borrow_mut().push(Cmd::Reveal(diagnostic));
                        }
                    });
            }
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(theme::background()))
                .show(ui, |ui| {
                    let code = Code {
                        cmds: &cmds,
                        changed: &changed,
                        profile_column: profile_column.clone(),
                        show: editor::show_text,
                    };
                    workspace::editor_pane(ui, script, &shared, &code, &ai_pane);
                });
        });
        if let Some(tab) = chip_clicked {
            self.prefs.drawer_open = drawer != Some(tab);
            self.prefs.drawer_tab = tab;
        }
        self.cmds.extend(cmds.into_inner());
        if changed.get()
            && let Some(open) = self.open.as_mut()
        {
            open.editor.request_compile();
        }
    }
}

#[cfg(test)]
mod tests;
