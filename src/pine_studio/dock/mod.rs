//! The panel, laid out as TradingView's: the script's menu, Add to chart and Save over the code,
//! the console button under it, and the rail of the assistant, profiler and debugger beside it.

use super::commands::Cmd;
use super::editor;
use super::library::prefs::{ConsoleTab, LayoutPrefs};
use super::menus::{self, FileState};
use super::panes::{self, AiPane, Code};
use super::profiler::ui::TabView;
use super::rail::{self, RailState};
use super::run_bars::{ChartBars, HeldBars, RunBars};
use super::{ChartInfo, OpenScript, PineStudio, PineStudioAction, drawer, profiler};
use crate::host::pine::chart::PineLogs;
use crate::i18n::tr;
use crate::model::pine::instance::PineInstance;
use crate::model::pine::script::{CompileStatus, ScriptType};
use crate::store::SharedStore;
use crate::ui::PickKind;
use crate::ui::icons::Icon;
use crate::ui::kit::bar::{self, Button, Item};
use crate::ui::shortcut;
use crate::ui::theme;
use degenview_pine::syntax::token::{Diagnostic, DiagnosticSeverity};
use eframe::egui::{self, Color32, Id, Rect, Sense, Ui, Vec2, pos2};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};

const KEY: &str = "pineStudio.dock";

/// The room the console button takes at the left end of the status strip.
const CONSOLE_BUTTON: f32 = 22.0;

/// The open script as the focused chart runs it, lent for a frame.
pub struct ChartRun<'a> {
    pub instance: u64,
    /// The source that instance runs.
    pub source: &'a str,
    /// How its last run failed.
    pub error: Option<&'a Diagnostic>,
    pub logs: Option<PineLogs<'a>>,
    /// Whether it keeps the messages it writes in realtime.
    pub logging: bool,
    /// Whether it has fired `alert()` calls.
    pub fired_alerts: bool,
}

/// What the panel remembers.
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
    /// The panel as it was left, and its layout. A first use opens the script the Pine Studio tab
    /// had open.
    pub(super) fn load(shared: &SharedStore) -> (Self, LayoutPrefs) {
        let prefs: Prefs = shared
            .lock()
            .ok()
            .and_then(|store| store.setting(KEY))
            .unwrap_or_default();
        let layout = LayoutPrefs {
            selected_script_id: prefs
                .layout
                .selected_script_id
                .clone()
                .or_else(|| LayoutPrefs::load_studio(shared).selected_script_id),
            ..prefs.layout.clone()
        };
        let dock = Self {
            saved: prefs.clone(),
            prefs,
            keyboard: false,
            opening: true,
            bars: None,
            picking: None,
            picked_bar: None,
            picked_range: None,
            scroll_to: None,
        };
        (dock, layout)
    }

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

impl PineStudio {
    /// Whether the focused chart's bars are wanted: something here may run the script over them.
    pub fn wants_chart_bars(&self) -> bool {
        self.dock_has_keyboard()
            || self.prefs.debug_open
            || self.prefs.ai_open
            || self.profiler.is_on()
            // Its range of bars is named by their calendar.
            || self.console_tab() == Some(ConsoleTab::Logs)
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
        let held = self.dock.bars.take();
        self.dock.bars = bars.map(|bars| HeldBars::take(held, bars, inputs));
    }

    /// The candle of the chart clicked for "Stop at bar", as its open time in milliseconds.
    pub fn pick_bar(&mut self, open_time_ms: i64) {
        self.dock.picked_bar = Some(open_time_ms);
        self.dock.picking = None;
    }

    /// The range of bars dragged over on the chart for the Logs tab, as open times.
    pub fn pick_range(&mut self, range: (i64, i64)) {
        self.dock.picked_range = Some(range);
        self.dock.picking = None;
    }

    /// What the chart is waiting to have picked on it for the panel.
    pub fn chart_pick(&self) -> Option<PickKind> {
        self.dock.picking
    }

    pub fn cancel_chart_pick(&mut self) {
        self.dock.picking = None;
    }

    /// The bars the chart marks: those the Logs tab is showing the messages of.
    pub fn logs_band(&self) -> Option<(i64, i64)> {
        (self.console_tab() == Some(ConsoleTab::Logs))
            .then(|| self.filtered_range())
            .flatten()
    }

    /// The bar "Scroll to bar" asked for, once.
    pub fn take_chart_scroll(&mut self) -> Option<i64> {
        self.dock.scroll_to.take()
    }

    /// The console's tabs: the profile's only while the profiler is on.
    fn console_tabs(&self) -> Vec<ConsoleTab> {
        let mut tabs = vec![ConsoleTab::Problems, ConsoleTab::Logs];
        if self.profiler.is_on() {
            tabs.push(ConsoleTab::Profile);
        }
        tabs
    }

    /// The tab the console shows, if it is open.
    fn console_tab(&self) -> Option<ConsoleTab> {
        let tab = self.prefs.console_open.then_some(self.prefs.console_tab);
        tab.map(|tab| match tab {
            ConsoleTab::Profile if !self.profiler.is_on() => ConsoleTab::Problems,
            tab => tab,
        })
    }

    /// The panel was closed, so the next frame is it coming up again.
    pub fn panel_closed(&mut self) {
        self.dock.opening = true;
        self.dock.picking = None;
    }

    /// A panel coming up with nothing open shows the script it had last, or starts a new one, as
    /// TradingView's starts an untitled script.
    fn fill_empty_panel(&mut self) {
        if !std::mem::take(&mut self.dock.opening) {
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
        self.dock.prefs.width
    }

    pub fn set_dock_width(&mut self, width: f32) {
        self.dock.prefs.width = width;
    }

    /// Whether the docked editor had the keyboard when last drawn: the chart's shortcuts are off.
    pub fn dock_has_keyboard(&self) -> bool {
        self.dock.keyboard
    }

    /// A picker, sheet or question of the editor's lies over the tab.
    pub fn has_modal(&self) -> bool {
        self.picker.is_open()
            || self.sheet.is_some()
            || self.error.is_some()
            || self.exit_prompt.is_some()
            || self.ai.review.is_some()
    }

    /// The panel's frame, filling `ui` (the chart tab's side panel). `run` is the open script as
    /// the focused chart runs it.
    pub fn dock_ui(
        &mut self,
        ui: &mut Ui,
        chart: Option<ChartInfo>,
        run: Option<ChartRun<'_>>,
    ) -> Vec<PineStudioAction> {
        self.chart = chart;
        self.chart_instance = run.as_ref().map(|run| run.instance);
        self.chart_fired_alerts = run.as_ref().is_some_and(|run| run.fired_alerts);
        self.chart_failure = run
            .as_ref()
            .and_then(|run| Some((run.source.to_owned(), run.error?.clone())));
        let ctx = ui.ctx().clone();
        let panel = ui.max_rect();
        self.begin_frame(&ctx);
        self.fill_empty_panel();
        if self.dock_has_keyboard() {
            self.shortcuts(&ctx);
            self.debug_shortcuts(&ctx);
            self.profiler_shortcuts(&ctx);
        } else if !self.debug.would_start() {
            // A running session is stepped from wherever the last click went: the debugger's
            // buttons, or the candle "Stop at bar" was picked on.
            self.debug_shortcuts(&ctx);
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
            .show(ui, |ui| self.dock_body(ui, run.as_ref()));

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
        self.dock.keyboard = keyboard;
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
        let file = open.map(|open| FileState {
            id: open.id.clone(),
            favorite: self
                .script_named(&open.id)
                .is_some_and(|script| script.is_favorite),
            script_type: open.script_type,
            dirty: open.editor.is_dirty(),
        });
        let report = match open.map(|open| open.script_type) {
            Some(ScriptType::Strategy) => state.on_chart.then_some(menus::Report::Strategy),
            _ => self.chart_fired_alerts.then_some(menus::Report::Alerts),
        };
        let editor_id = open.map(|open| open.editor.focus_id());
        let on_chart = state.on_chart;
        let (left, right) = items(&state);
        let ctx = ui.ctx().clone();
        let themes = &self.themes;
        let editor = &mut self.open;
        let mut chosen = Vec::new();
        let mut menu_up = false;
        let pressed = bar::show(ui, &left, &right, |ui, menu, response, _| {
            menu_up |= response.clicked() || menus::is_open(ui.ctx(), response);
            match menu {
                BarMenu::Script => menus::script_menu(ui, response, file.as_ref(), &mut chosen),
                BarMenu::More => menus::more_menu(
                    ui,
                    response,
                    || {
                        editor
                            .as_mut()
                            .map(|open| open.editor.menu_state(&ctx))
                            .unwrap_or_default()
                    },
                    themes,
                    report,
                    &mut chosen,
                ),
            }
        });
        if let Some(editor_id) = editor_id {
            menus::keep_keyboard(&ctx, editor_id, menu_up, !chosen.is_empty());
        }
        if menu_up {
            // The menu has had Esc; the editor under it must not also act on it (close its find
            // bar, drop its extra carets).
            ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        }
        self.cmds.extend(chosen);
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

    fn dock_body(&mut self, ui: &mut Ui, run: Option<&ChartRun<'_>>) {
        if self.open.is_none() {
            if self.loaded && self.scripts.is_empty() {
                self.empty_library(ui);
            } else {
                self.no_script_open(ui);
            }
            return;
        }
        // One list of problems for the console button, the list and the editor: what the compiler said plus
        // how the script failed when it ran, on the chart or in the profile.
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
        let console = self.console_tab();
        let tabs = self.console_tabs();
        let Some(open) = self.open.as_mut() else {
            return;
        };
        open.editor.set_runtime_problems(runtime);
        let script_name = open.name.clone();
        let rail = RailState::new(
            &self.prefs,
            profile_status.clone(),
            (open.script_type != ScriptType::Library).then(|| open.id.clone()),
        );
        let cmds = RefCell::new(Vec::new());
        let changed = Cell::new(false);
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
                status_strip(ui, id, open, console, &problems, &cmds);
            }
            if let Some(tab) = console {
                let height = shared.borrow().0.console_height;
                let default = if height > 0.0 {
                    height
                } else {
                    ui.available_height() * 0.38
                };
                let panel = egui::Panel::bottom(Id::unique(("pine-console", id)))
                    .resizable(true)
                    .default_size(default)
                    .min_size(80.0)
                    .max_size((ui.available_height() - 140.0).max(80.0))
                    .frame(egui::Frame::new().fill(theme::background()))
                    .show(ui, |ui| {
                        ui.take_available_space();
                        let full = ui.max_rect();
                        let header = Rect::from_min_size(
                            full.min,
                            Vec2::new(full.width(), drawer::bottom_bar::HEIGHT),
                        );
                        let output = drawer::header(ui, header, &tabs, tab, &problems);
                        if let Some(tab) = output.tab {
                            cmds.borrow_mut().push(Cmd::SetConsoleTab(tab));
                        }
                        if output.close {
                            cmds.borrow_mut().push(Cmd::ToggleConsole);
                        }
                        let body = Rect::from_min_max(pos2(full.min.x, header.max.y), full.max);
                        let mut body = ui.new_child(egui::UiBuilder::new().max_rect(body));
                        match tab {
                            ConsoleTab::Logs => {
                                let guard = shared.borrow();
                                drawer::logs::tab(
                                    &mut body,
                                    run,
                                    guard.1,
                                    logs_state,
                                    &script_name,
                                    &cmds,
                                );
                            }
                            ConsoleTab::Profile => {
                                let view = TabView {
                                    status: &profile_status,
                                    profile: profiler.profile(),
                                    lines_match,
                                };
                                for action in profiler::ui::tab(&mut body, &view) {
                                    cmds.borrow_mut().push(Cmd::from(action));
                                }
                            }
                            ConsoleTab::Problems => {
                                if let Some(diagnostic) =
                                    drawer::problems(&mut body, &problems, copied_at)
                                {
                                    cmds.borrow_mut().push(Cmd::Reveal(diagnostic));
                                }
                            }
                        }
                    });
                shared.borrow_mut().0.console_height = panel.response.rect.height().round();
            }
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(theme::background()))
                .show(ui, |ui| {
                    let code = Code {
                        cmds: &cmds,
                        changed: &changed,
                        profile_column: profile_column.clone(),
                    };
                    panes::editor_pane(ui, script, &shared, &code, &ai_pane);
                });
        });
        self.cmds.extend(cmds.into_inner());
        if changed.get()
            && let Some(open) = self.open.as_mut()
        {
            open.editor.request_compile();
        }
    }
}

/// The strip under the code and the console: the console's button at its left end, then what has
/// changed.
fn status_strip(
    ui: &mut Ui,
    id: u64,
    open: &mut OpenScript,
    console: Option<ConsoleTab>,
    problems: &[Diagnostic],
    cmds: &RefCell<Vec<Cmd>>,
) {
    let changes = open.editor.changes();
    let alert = console_alert(problems, open.editor.runtime_problems());
    egui::Panel::bottom(Id::unique(("pine-dock-status", id)))
        .exact_size(drawer::bottom_bar::HEIGHT)
        .resizable(false)
        .show_separator_line(false)
        .frame(egui::Frame::NONE)
        .show(ui, |ui| {
            let bar = ui.max_rect();
            editor::status_bar(ui, bar, &open.editor, &changes, CONSOLE_BUTTON + 8.0);
            let rect = Rect::from_center_size(
                pos2(bar.min.x + 8.0 + CONSOLE_BUTTON / 2.0, bar.center().y),
                Vec2::splat(CONSOLE_BUTTON),
            );
            if console_button(ui, rect, console.is_some(), alert.as_ref()).clicked() {
                // A closed console opens on what the button warns of.
                cmds.borrow_mut()
                    .push(if console.is_none() && alert.is_some() {
                        Cmd::SetConsoleTab(ConsoleTab::Problems)
                    } else {
                        Cmd::ToggleConsole
                    });
            }
        });
}

/// What the console button warns of: the colour of its dot and what hovering it says.
pub(super) struct ConsoleAlert {
    color: Color32,
    pub(super) hover: String,
}

/// `None` while there is nothing wrong. `problems` is everything the Problems tab lists; `runtime`
/// the part of it that failed when the script ran, whose message says more than a count.
pub(super) fn console_alert(
    problems: &[Diagnostic],
    runtime: &[Diagnostic],
) -> Option<ConsoleAlert> {
    if problems.is_empty() {
        return None;
    }
    let has_errors = problems
        .iter()
        .any(|d| d.severity == DiagnosticSeverity::Error);
    Some(ConsoleAlert {
        color: if has_errors {
            theme::syntax::string()
        } else {
            theme::YELLOW
        },
        hover: match runtime.first() {
            Some(failure) => tr!(
                "The script failed when it ran: {message}",
                message = failure.message
            ),
            None => drawer::problems_summary(problems),
        },
    })
}

/// TradingView's console button: the prompt icon, tinted while the console is open, with a dot
/// while the script has problems.
fn console_button(
    ui: &mut Ui,
    rect: Rect,
    open: bool,
    alert: Option<&ConsoleAlert>,
) -> egui::Response {
    let response = ui
        .interact(rect, ui.scope_id().with("console-button"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(alert.map_or_else(|| tr!("Console"), |alert| alert.hover.as_str()));
    if open {
        ui.painter()
            .rect_filled(rect, 6.0, theme::selected_tint(false));
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 6.0, theme::ink(10));
    }
    let color = if open || response.hovered() {
        theme::text_primary()
    } else {
        theme::text_secondary()
    };
    let icon = Rect::from_center_size(rect.center(), Vec2::splat(15.0));
    crate::ui::icons::paint(ui.painter(), icon, Icon::Terminal, color);
    if let Some(alert) = alert {
        ui.painter()
            .circle_filled(icon.right_top(), 3.5, alert.color);
    }
    let name = match alert {
        Some(alert) => format!("{}, {}", tr!("Console"), alert.hover),
        None => tr!("Console").to_owned(),
    };
    crate::ui::accessibility::label(response, name)
}

#[cfg(test)]
mod tests;
