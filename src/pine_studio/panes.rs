//! The editor's panes beside a chart: the empty states, and for an open script the code with the
//! debugger's and the assistant's panels under it.

use super::ai::Assistant;
use super::ai::panel::{self as ai_panel, Setup};
use super::commands::Cmd;
use super::debug::DebugPanel;
use super::debug::panel as debug_panel;
use super::editor;
use super::library::prefs::LayoutPrefs;
use super::profiler::marks::ProfileColumn;
use super::{OpenScript, PineStudio};
use crate::i18n::tr;
use crate::ui::icons::Icon;
use crate::ui::kit;
use crate::ui::kit::split::{self, Axis, DefaultLength, SplitSpec, SplitState};
use crate::ui::pine::logs_view::centered;
use crate::ui::theme;
use degenview_pine::syntax::token::Diagnostic;
use eframe::egui::{Id, Ui};
use std::cell::{Cell, RefCell};

impl PineStudio {
    /// How the script of `source`, whose compile result is `compile`, failed when it ran: on the
    /// chart or in the profile, and only if that run was of this very text.
    pub(super) fn runtime_problems(&self, source: &str, compile: &[Diagnostic]) -> Vec<Diagnostic> {
        let on_chart = self
            .chart_failure
            .as_ref()
            .filter(|(ran, _)| ran == source)
            .map(|(_, failure)| failure);
        super::drawer::problems::runtime_problems(
            compile,
            on_chart,
            self.profiler.failure(self.profiler_now.as_ref()),
        )
    }

    /// Scripts exist but none is open: say so and offer the picker.
    pub(super) fn no_script_open(&mut self, ui: &mut Ui) {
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

    pub(super) fn empty_library(&mut self, ui: &mut Ui) {
        super::library::empty_library::library(ui, &mut self.cmds);
    }
}

pub(super) type Shared<'a> = RefCell<(&'a mut LayoutPrefs, &'a mut DebugPanel)>;

/// What the code editor of a pane is drawn with.
pub(super) struct Code<'a> {
    pub(super) cmds: &'a RefCell<Vec<Cmd>>,
    pub(super) changed: &'a Cell<bool>,
    pub(super) profile_column: Option<ProfileColumn>,
}

/// What the editor pane needs for the assistant's panel.
pub(super) struct AiPane<'a> {
    pub(super) assistant: &'a RefCell<&'a mut Assistant>,
    pub(super) setup: &'a Setup,
    pub(super) script_name: &'a str,
}

/// The editor with the debugger's panel, and under both the assistant's panel when it is shown.
pub(super) fn editor_pane(
    ui: &mut Ui,
    open: &mut Option<OpenScript>,
    shared: &Shared<'_>,
    code: &Code<'_>,
    ai: &AiPane<'_>,
) {
    let (shown, height) = {
        let guard = shared.borrow();
        (guard.0.ai_open, guard.0.ai_height)
    };
    if !shown {
        editor_and_debug(ui, open, shared, code);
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
        |ui| editor_and_debug(ui, open, shared, code),
        |ui| {
            let mut assistant = ai.assistant.borrow_mut();
            for action in ai_panel::show(ui, &mut assistant, ai.setup, ai.script_name) {
                code.cmds.borrow_mut().push(Cmd::Ai(action));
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
    code: &Code<'_>,
) {
    let Some(open) = open.as_mut() else {
        return;
    };
    let marks = shared.borrow_mut().1.marks();
    open.editor.set_debug_marks(marks);
    open.editor.set_profile_column(code.profile_column.clone());
    let (shown, height) = {
        let guard = shared.borrow();
        (guard.0.debug_open, guard.0.debug_height)
    };
    let open = RefCell::new(open);
    let draw_editor = |ui: &mut Ui| {
        editor_with_banner(ui, &mut open.borrow_mut(), code);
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
            let source = open.borrow().editor.source.clone();
            let mut guard = shared.borrow_mut();
            let (prefs, debug) = &mut *guard;
            let out_of_date = debug.is_out_of_date(&source);
            for action in debug_panel::show(ui, debug, prefs, &source, out_of_date) {
                code.cmds.borrow_mut().push(Cmd::DebugPanel(action));
            }
        },
    );
    shared.borrow_mut().0.debug_height = state.length;
}

/// The editor, under the question about a file changed outside the app while it is open.
fn editor_with_banner(ui: &mut Ui, open: &mut OpenScript, code: &Code<'_>) {
    if open.watch.conflict.is_some() {
        match super::library::disk_banner::show(ui, &open.name) {
            Some(super::library::disk_banner::BannerAction::Reload) => {
                code.cmds.borrow_mut().push(Cmd::DiskReload);
            }
            Some(super::library::disk_banner::BannerAction::Keep) => {
                code.cmds.borrow_mut().push(Cmd::DiskKeep);
            }
            None => {}
        }
    }
    // The host draws the status bar under the console.
    let output = editor::show_text(ui, &mut open.editor);
    if output.changed {
        code.changed.set(true);
    }
    for event in output.gutter {
        code.cmds.borrow_mut().push(Cmd::Gutter(event));
    }
}
