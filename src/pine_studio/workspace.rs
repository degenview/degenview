//! The detail area: the empty states, and for a selected script the split between the code
//! editor and the preview pane. Ported from `ScriptWorkspaceView` and the detail part of
//! `PineStudioView`.

use super::ai::Assistant;
use super::ai::panel::{self as ai_panel, Setup};
use super::commands::Cmd;
use super::debug::DebugPanel;
use super::debug::panel as debug_panel;
use super::drawer;
use super::editor;
use super::editor::status::ProblemsChip;
use super::library::prefs::{ChartPosition, DrawerTab, LayoutPrefs};
use super::menu_bar::{self, FileState, MenuBarState, ViewState};
use super::profiler::marks::ProfileColumn;
use super::profiler::ui::{self, TabView};
use super::profiler::{Profile, Status};
use super::rail::{self, RailState};
use super::{OpenScript, PineStudio};
use crate::i18n::tr;
use crate::model::pine::script::ScriptType;
use crate::ui::icons::Icon;
use crate::ui::kit;
use crate::ui::kit::split::{self, Axis, DefaultLength, SplitSpec, SplitState};
use crate::ui::pine::logs_view::centered;
use crate::ui::theme;
use degenview_pine::syntax::token::Diagnostic;
use eframe::egui::{self, Id, Ui, pos2};
use std::cell::{Cell, RefCell};
use std::time::Instant;

pub use super::preview::PreviewState;

/// What the preview pane reads of the open script.
pub(crate) struct PreviewInput {
    pub name: String,
    pub script_type: crate::model::pine::script::ScriptType,
    pub language: crate::model::pine::script::ScriptLanguage,
    pub source: String,
    pub diagnostics: Vec<Diagnostic>,
    /// The script library folder, where `.mqh` includes are resolved.
    pub scripts_dir: Option<std::path::PathBuf>,
    /// `diagnostics` and the script's runtime failures: what the Problems tab lists and counts.
    pub problems: Vec<Diagnostic>,
    /// The source changed after `diagnostics` were made; the preview waits for them to catch up.
    pub compile_pending: bool,
}

impl PineStudio {
    /// How the script of `source`, whose compile result is `compile`, failed when it ran: on the
    /// chart or in the profile, and only if that run was of this very text.
    pub(super) fn runtime_problems(&self, source: &str, compile: &[Diagnostic]) -> Vec<Diagnostic> {
        super::drawer::problems::runtime_problems(
            compile,
            self.preview.runtime_error_for(source),
            self.profiler.failure(self.profiler_now.as_ref()),
        )
    }

    pub(super) fn detail_ui(&mut self, ui: &mut Ui) {
        if self.open.is_some() {
            self.workspace_ui(ui);
        } else if self.loaded && self.scripts.is_empty() {
            self.empty_library(ui);
        } else {
            self.no_script_open(ui);
        }
    }

    /// Scripts exist but none is open: say so and offer the picker.
    fn no_script_open(&mut self, ui: &mut Ui) {
        centered(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 12.0;
            ui.label(kit::text(
                tr!("No script open"),
                kit::size::HEADLINE,
                kit::SEMIBOLD,
                theme::text_primary(),
            ));
            if kit::push_button(ui, Some(Icon::DocText), tr!("Open a Script"), true).clicked() {
                self.cmds.push(Cmd::OpenScriptPicker);
            }
        });
    }

    /// What the menus over the editor read, for the open script.
    fn menu_bar_state(&self, profile_status: &Status) -> Option<MenuBarState> {
        let open = self.open.as_ref()?;
        Some(MenuBarState {
            editor_id: open.editor.focus_id(),
            file: FileState {
                id: open.id.clone(),
                favorite: self
                    .script_named(&open.id)
                    .is_some_and(|script| script.is_favorite),
                script_type: open.script_type,
                dirty: open.editor.is_dirty(),
            },
            view: ViewState {
                panels: RailState {
                    mql5: open.language == crate::model::pine::script::ScriptLanguage::Mql5,
                    ..RailState::new(
                        &self.prefs,
                        profile_status.clone(),
                        (open.script_type != ScriptType::Library
                            && open.language == crate::model::pine::script::ScriptLanguage::Pine)
                            .then(|| open.id.clone()),
                    )
                },
                drawer_open: self.prefs.drawer_open,
                drawer_tab: self.prefs.drawer_tab,
            },
            themes: self.themes.clone(),
            problems: ProblemsChip::of(&open.editor),
        })
    }

    fn empty_library(&mut self, ui: &mut Ui) {
        super::library::empty_library::library(ui, &mut self.cmds);
    }

    fn workspace_ui(&mut self, ui: &mut Ui) {
        let position = self.prefs.chart_position;
        let horizontal = position == ChartPosition::Left;
        let spec = if horizontal {
            SplitSpec {
                axis: Axis::Horizontal,
                secondary_first: true,
                min_primary: 320.0,
                min_secondary: 320.0,
                max_secondary: f32::MAX,
                default: DefaultLength::Fraction(0.5),
            }
        } else {
            SplitSpec {
                axis: Axis::Vertical,
                secondary_first: position == ChartPosition::Top,
                min_primary: 160.0,
                min_secondary: 220.0,
                max_secondary: f32::MAX,
                default: DefaultLength::Fraction(0.5),
            }
        };
        let mut state = SplitState {
            length: if horizontal {
                self.prefs.chart_width
            } else {
                self.prefs.chart_height
            },
            visible: self.prefs.chart_visible,
        };
        let input = self.open.as_ref().map(|open| PreviewInput {
            name: open.name.clone(),
            script_type: open.script_type,
            language: open.language,
            source: open.editor.source.clone(),
            diagnostics: open.editor.diagnostics.clone(),
            scripts_dir: self
                .script_store
                .as_ref()
                .map(|store| store.scripts_dir().to_path_buf()),
            problems: Vec::new(),
            compile_pending: open.editor.compile_pending(),
        });
        let Some(mut input) = input else {
            return;
        };
        // One list of problems for the tab, its count and the editor: what the compiler said plus
        // how the script failed when it ran, on the chart or in the profile.
        let runtime = self.runtime_problems(&input.source, &input.diagnostics);
        input.problems = super::drawer::problems::combined(&input.diagnostics, &runtime);
        if let Some(open) = self.open.as_mut() {
            open.editor.set_runtime_problems(runtime);
        }

        let cmds = RefCell::new(Vec::new());
        let changed = Cell::new(false);
        let setup = self.ai_setup();
        let profile_column = self.profiler.column(self.profiler_now.as_ref());
        let profile_status = self.profiler.status(self.profiler_now.as_ref());
        let profile_lines_match = self.profiler.lines_match(self.profiler_now.as_ref());
        let Some(menu_state) = self.menu_bar_state(&profile_status) else {
            return;
        };
        {
            let open = &mut self.open;
            let preview = &mut self.preview;
            let copied_at = &mut self.problems_copied;
            let logs = &mut self.logs.view;
            let assistant = RefCell::new(&mut self.ai);
            let ai_pane = AiPane {
                assistant: &assistant,
                setup: &setup,
                script_name: &input.name,
            };
            // The editor draws the debugger's panel and the drawer shows its logs, so both reach the
            // layout preferences and the debugger through one cell.
            let shared = RefCell::new((&mut self.prefs, &mut self.debug));
            let profile = ProfileTab {
                status: profile_status,
                profile: self.profiler.profile(),
                lines_match: profile_lines_match,
            };
            let side = Side {
                input: &input,
                profile: &profile,
            };
            split::show(
                ui,
                Id::unique(("script-workspace", horizontal)),
                spec,
                &mut state,
                |ui| {
                    rail::show(ui, &menu_state.view.panels, &cmds, |ui| {
                        let ctx = ui.ctx().clone();
                        menu_bar::show(
                            ui,
                            &menu_state,
                            || {
                                open.as_mut()
                                    .map(|open| open.editor.menu_state(&ctx))
                                    .unwrap_or_default()
                            },
                            &cmds,
                        );
                        editor_pane(
                            ui,
                            open,
                            &shared,
                            &cmds,
                            &changed,
                            profile_column.clone(),
                            &ai_pane,
                        )
                    })
                },
                |ui| preview_pane(ui, preview, &shared, copied_at, &side, logs, &cmds),
            );
        }
        if horizontal {
            self.prefs.chart_width = state.length;
        } else {
            self.prefs.chart_height = state.length;
        }
        self.cmds.extend(cmds.into_inner());
        if changed.get()
            && let Some(open) = self.open.as_mut()
        {
            // Compiled once typing pauses (`end_frame`), so a name still being typed isn't an error.
            open.editor.request_compile();
        }
    }
}

type Shared<'a> = RefCell<(&'a mut LayoutPrefs, &'a mut DebugPanel)>;

/// What the drawer reads of the open script and of its profile.
struct Side<'a> {
    input: &'a PreviewInput,
    profile: &'a ProfileTab<'a>,
}

/// What the drawer's Profile tab shows.
struct ProfileTab<'a> {
    status: Status,
    profile: Option<&'a Profile>,
    lines_match: bool,
}

/// What the editor pane needs for the assistant's panel.
struct AiPane<'a> {
    assistant: &'a RefCell<&'a mut Assistant>,
    setup: &'a Setup,
    script_name: &'a str,
}

/// The editor with the debugger's panel, and under both the assistant's panel when it is shown.
fn editor_pane(
    ui: &mut Ui,
    open: &mut Option<OpenScript>,
    shared: &Shared<'_>,
    cmds: &RefCell<Vec<Cmd>>,
    changed: &Cell<bool>,
    profile_column: Option<ProfileColumn>,
    ai: &AiPane<'_>,
) {
    let (shown, height) = {
        let guard = shared.borrow();
        (guard.0.ai_open, guard.0.ai_height)
    };
    if !shown {
        editor_and_debug(ui, open, shared, cmds, changed, profile_column);
        return;
    }
    let spec = SplitSpec {
        axis: Axis::Vertical,
        secondary_first: false,
        min_primary: 140.0,
        min_secondary: 200.0,
        max_secondary: f32::MAX,
        default: DefaultLength::Points(320.0),
    };
    let mut state = SplitState {
        length: height,
        visible: true,
    };
    split::show(
        ui,
        Id::unique("script-ai-split"),
        spec,
        &mut state,
        |ui| editor_and_debug(ui, open, shared, cmds, changed, profile_column),
        |ui| {
            let mut assistant = ai.assistant.borrow_mut();
            for action in ai_panel::show(ui, &mut assistant, ai.setup, ai.script_name) {
                cmds.borrow_mut().push(Cmd::Ai(action));
            }
        },
    );
    shared.borrow_mut().0.ai_height = state.length;
}

/// The editor, and under it the debugger's panel when that is shown.
fn editor_and_debug(
    ui: &mut Ui,
    open: &mut Option<OpenScript>,
    shared: &Shared<'_>,
    cmds: &RefCell<Vec<Cmd>>,
    changed: &Cell<bool>,
    profile_column: Option<ProfileColumn>,
) {
    let Some(open) = open.as_mut() else {
        return;
    };
    let marks = shared.borrow_mut().1.marks();
    open.editor.set_debug_marks(marks);
    open.editor.set_profile_column(profile_column);
    let (shown, height) = {
        let guard = shared.borrow();
        (guard.0.debug_open, guard.0.debug_height)
    };
    let open = RefCell::new(open);
    let draw_editor = |ui: &mut Ui| {
        let question = open.borrow().watch.conflict.is_some();
        if question {
            let name = open.borrow().name.clone();
            match super::library::disk_banner::show(ui, &name) {
                Some(super::library::disk_banner::BannerAction::Reload) => {
                    cmds.borrow_mut().push(Cmd::DiskReload);
                }
                Some(super::library::disk_banner::BannerAction::Keep) => {
                    cmds.borrow_mut().push(Cmd::DiskKeep);
                }
                None => {}
            }
        }
        let output = editor::show(ui, &mut open.borrow_mut().editor);
        if output.changed {
            changed.set(true);
        }
        for event in output.gutter {
            cmds.borrow_mut().push(Cmd::Gutter(event));
        }
    };
    if !shown {
        draw_editor(ui);
        return;
    }
    let spec = SplitSpec {
        axis: Axis::Vertical,
        secondary_first: false,
        min_primary: 140.0,
        min_secondary: 150.0,
        max_secondary: f32::MAX,
        default: DefaultLength::Points(280.0),
    };
    let mut state = SplitState {
        length: height,
        visible: true,
    };
    split::show(
        ui,
        Id::unique("script-debug-split"),
        spec,
        &mut state,
        draw_editor,
        |ui| {
            if open.borrow().language == crate::model::pine::script::ScriptLanguage::Mql5 {
                crate::ui::pine::logs_view::centered(ui, |ui| {
                    ui.label(kit::text(
                        tr!("The debugger is not available for MQL5 scripts."),
                        kit::size::HEADLINE,
                        kit::SEMIBOLD,
                        theme::text_primary(),
                    ));
                    ui.label(kit::text(
                        tr!(
                            "MQL5 scripts show their compiler and runtime diagnostics in Problems."
                        ),
                        kit::size::BODY,
                        kit::REGULAR,
                        theme::text_secondary(),
                    ));
                });
                return;
            }
            let source = open.borrow().editor.source.clone();
            let mut guard = shared.borrow_mut();
            let (prefs, debug) = &mut *guard;
            let out_of_date = debug.is_out_of_date(&source);
            for action in debug_panel::show(ui, debug, prefs, &source, out_of_date) {
                cmds.borrow_mut().push(Cmd::DebugPanel(action));
            }
        },
    );
    shared.borrow_mut().0.debug_height = state.length;
}

/// The preview chart and the drawer with its tab bar.
fn preview_pane(
    ui: &mut Ui,
    preview: &mut PreviewState,
    shared: &Shared<'_>,
    copied_at: &mut Option<Instant>,
    side: &Side<'_>,
    logs: &mut crate::ui::pine::logs_view::LogsState,
    cmds: &RefCell<Vec<Cmd>>,
) {
    let (input, profile) = (side.input, side.profile);
    let full = ui.max_rect();
    ui.painter().rect_filled(full, 0.0, theme::background());
    let bar_rect = super::drawer::bottom_bar::rect(full);
    preview.mark_drawn();
    let middle = egui::Rect::from_min_max(full.min, pos2(full.max.x, bar_rect.min.y));

    let (drawer_height, drawer_open, drawer_tab) = {
        let guard = shared.borrow();
        (
            guard.0.drawer_height,
            guard.0.drawer_open,
            guard.0.drawer_tab,
        )
    };
    let mut drawer_state = SplitState {
        length: drawer_height,
        visible: drawer_open,
    };
    let spec = SplitSpec {
        axis: Axis::Vertical,
        secondary_first: false,
        min_primary: 140.0,
        min_secondary: 90.0,
        max_secondary: f32::MAX,
        default: DefaultLength::Fraction(0.38),
    };
    let preview = RefCell::new(preview);
    let mut middle_ui = ui.new_child(egui::UiBuilder::new().max_rect(middle));
    middle_ui.set_clip_rect(middle.intersect(ui.clip_rect()));
    let copied = RefCell::new(*copied_at);
    let tab = drawer_tab;
    let problems = input.problems.clone();
    split::show(
        &mut middle_ui,
        Id::unique("script-preview-drawer"),
        spec,
        &mut drawer_state,
        |ui| super::preview::chart::chart(ui, &mut preview.borrow_mut(), input, cmds),
        |ui| {
            ui.painter()
                .rect_filled(ui.max_rect(), 0.0, theme::background());
            match tab {
                DrawerTab::Inputs => {
                    let edits = {
                        let preview = preview.borrow();
                        super::inputs::show(ui, &preview.input_schema, &preview.input_values)
                    };
                    for edit in edits {
                        preview.borrow_mut().apply_input_edit(edit);
                    }
                }
                DrawerTab::Report => {
                    let preview = preview.borrow();
                    drawer::report(ui, preview.visual(), preview.coverage());
                }
                DrawerTab::Problems => {
                    let mut at = copied.borrow_mut();
                    if let Some(diagnostic) = drawer::problems(ui, &problems, &mut at) {
                        cmds.borrow_mut().push(Cmd::Reveal(diagnostic));
                    }
                }
                DrawerTab::Logs => {
                    let preview = preview.borrow();
                    let guard = shared.borrow();
                    super::drawer::logs::tab(ui, &preview, guard.1, logs, &input.name, cmds);
                }
                DrawerTab::Profile => {
                    if input.language == crate::model::pine::script::ScriptLanguage::Mql5 {
                        crate::ui::pine::logs_view::centered(ui, |ui| {
                            ui.label(kit::text(
                                tr!("The profiler is not available for MQL5 scripts."),
                                kit::size::HEADLINE,
                                kit::SEMIBOLD,
                                theme::text_primary(),
                            ));
                            ui.label(kit::text(
                                tr!("MQL5 scripts show their compiler and runtime diagnostics in Problems."),
                                kit::size::BODY,
                                kit::REGULAR,
                                theme::text_secondary(),
                            ));
                        });
                    } else {
                        let view = TabView {
                            status: &profile.status,
                            profile: profile.profile,
                            lines_match: profile.lines_match,
                        };
                        for action in ui::tab(ui, &view) {
                            cmds.borrow_mut().push(Cmd::from(action));
                        }
                    }
                }
            }
        },
    );
    shared.borrow_mut().0.drawer_height = drawer_state.length;
    *copied_at = copied.into_inner();

    let (status, busy) = {
        let preview = preview.borrow();
        (preview.status_text(), preview.is_busy())
    };
    let output = drawer::bar(
        ui,
        bar_rect,
        drawer_tab,
        drawer_open,
        &input.problems,
        &status,
        busy,
    );
    if let Some(tab) = output.tab {
        cmds.borrow_mut().push(Cmd::SetDrawerTab(tab));
    }
    if output.toggle {
        cmds.borrow_mut().push(Cmd::ToggleDrawer);
    }
}
