//! The commands a frame's views collect (`Cmd`) and what running each one does: selecting,
//! renaming, duplicating, exporting and deleting scripts, saving, the panels and the sheets.

use super::library::prefs::{ChartPosition, DrawerTab};
use super::{AlertSheet, PineStudio, PineStudioAction, Sheet, ai, debug, editor, library};
use crate::i18n::tr;
use crate::model::editor_theme::ThemeSelection;
use crate::model::pine::bundled::BundledIndicator;
use crate::model::pine::script::{ScriptId, ScriptType};
use crate::pine::compiler;
use crate::pine::syntax::token::Limits;
use crate::service::work_queue;
use crate::store::scripts::hash_source;
use crate::store::scripts::registry::LibraryRegistry;
use eframe::egui;
use std::path::PathBuf;

/// UI events collected while drawing and applied once the frame's closures have finished.
pub(crate) enum Cmd {
    /// The file changed outside the app over unsaved typing: take the file's text.
    DiskReload,
    /// ... or keep the typing.
    DiskKeep,
    Select(ScriptId),
    /// Show the indicator picker over the scripts.
    OpenScriptPicker,
    /// Open the person's copy of a bundled indicator, saving one first if they have none.
    OpenBundled(&'static BundledIndicator),
    ToggleFavorite(ScriptId),
    /// Ask for a new name for the script in the Rename sheet.
    BeginRename(ScriptId),
    Duplicate(ScriptId),
    RevealFile(ScriptId),
    Export(ScriptId),
    AskDelete(ScriptId),
    NewScript,
    AddExamples,
    /// Rewrite the open v5 script as v6, after a review.
    ConvertToV6,
    AddToChart(ScriptId),
    CreateAlert(ScriptId),
    Save,
    /// An item of an Edit menu, run by the editor on its next frame.
    Edit(editor::EditAction),
    Reveal(crate::pine::syntax::token::Diagnostic),
    ToggleChart,
    SetChartPosition(ChartPosition),
    SetDrawerTab(DrawerTab),
    ToggleDrawer,
    /// Something chosen in the Logs tab.
    Logs(crate::ui::pine::logs_view::LogsAction),
    /// A debugger command from the toolbar or the keyboard.
    Debug(crate::pine::debug::DebugCommand),
    /// Something the debug panel asked for.
    DebugPanel(debug::PanelAction),
    /// A click or menu choice in the editor's breakpoint column.
    Gutter(debug::marks::GutterEvent),
    ToggleDebugPanel,
    ToggleAiPanel,
    /// Something the assistant's panel asked for.
    Ai(ai::panel::PanelAction),
    /// The profiler's control: on or off, run (again), cancel.
    ProfilerToggle,
    ProfilerRun,
    ProfilerCancel,
    /// Show a one-based line of the open script.
    RevealLine(usize),
    OpenAlpacaSettings,
    /// Make a theme the editor's, in every window.
    SetEditorTheme(ThemeSelection),
    /// Open Settings on the page that edits the editor's themes.
    OpenThemeSettings,
}

impl PineStudio {
    pub(super) fn apply_cmds(&mut self, ctx: &egui::Context) {
        let cmds = std::mem::take(&mut self.cmds);
        for cmd in cmds {
            self.run(cmd, ctx);
        }
    }

    pub(super) fn run(&mut self, cmd: Cmd, ctx: &egui::Context) {
        match cmd {
            Cmd::Select(id) => {
                self.used_script(&id);
                if self.open.as_ref().map(|o| o.id.as_str()) != Some(id.as_str()) {
                    self.open_script(&id);
                }
            }
            Cmd::OpenScriptPicker => {
                self.picker
                    .open(self.open.as_ref().map(|open| open.id.as_str()));
                // It is drawn from the next frame on.
                ctx.request_repaint();
            }
            Cmd::OpenBundled(indicator) => {
                if let Some(id) = self.copy_bundled(indicator) {
                    self.run(Cmd::Select(id), ctx);
                    ctx.request_repaint();
                }
            }
            Cmd::ToggleFavorite(id) => {
                let favorite = self.script_named(&id).is_some_and(|s| s.is_favorite);
                self.with_store(|store| store.set_favorite(&id, !favorite));
                self.refresh();
            }
            Cmd::BeginRename(id) => {
                if let Some(script) = self.script_named(&id) {
                    self.sheet = Some(Sheet::Rename {
                        name: script.name.clone(),
                        id,
                        error: None,
                        needs_focus: true,
                    });
                }
            }
            Cmd::Duplicate(id) => {
                if let Some(copy) = self.with_store(|store| store.duplicate(&id)) {
                    self.refresh();
                    self.cmds.push(Cmd::Select(copy.id));
                }
            }
            Cmd::RevealFile(id) => {
                if let Some(Some(path)) = self.with_store(|store| store.file_path(&id)) {
                    crate::platform::reveal_in_file_manager(&path);
                }
            }
            Cmd::Export(id) => self.begin_export(ctx, &id),
            Cmd::AskDelete(id) => {
                if let Some(script) = self.script_named(&id) {
                    self.sheet = Some(Sheet::ConfirmDelete {
                        name: script.name.clone(),
                        id,
                    });
                }
            }
            Cmd::NewScript => {
                self.sheet = Some(Sheet::New {
                    name: String::new(),
                    error: None,
                    needs_focus: true,
                });
            }
            Cmd::ConvertToV6 => self.begin_conversion(),
            Cmd::AddExamples => {
                self.with_store(library::demo::add_missing);
                self.refresh();
            }
            Cmd::AddToChart(id) => {
                if let Some(script) = self.script_named(&id) {
                    self.actions.push(PineStudioAction::AddToChart {
                        script_id: script.id.clone(),
                        name: script.name.clone(),
                        source: script.source.clone(),
                    });
                }
            }
            Cmd::CreateAlert(id) => self.open_alert_sheet(&id),
            Cmd::Save => self.save_open(),
            Cmd::Edit(action) => {
                self.edit_command(action);
                // The editor runs it at the start of its next frame, which nothing else asks for.
                ctx.request_repaint();
            }
            Cmd::DiskReload => {
                let text = self
                    .open
                    .as_ref()
                    .and_then(|open| open.watch.conflict.as_ref())
                    .map(|conflict| conflict.text.clone());
                if let Some(text) = text {
                    self.adopt_disk_text(ctx, &text);
                }
            }
            Cmd::DiskKeep => {
                if let Some(open) = self.open.as_mut()
                    && let Some(conflict) = open.watch.conflict.clone()
                {
                    open.editor.rebase_saved(&conflict.text);
                    open.watch.keep();
                }
            }
            Cmd::Reveal(diagnostic) => {
                if let Some(open) = self.open.as_mut() {
                    open.editor.reveal(&diagnostic);
                    // The jump is applied by the editor's next frame; nothing else asks for one.
                    ctx.request_repaint();
                }
            }
            Cmd::ToggleChart => self.prefs.chart_visible = !self.prefs.chart_visible,
            Cmd::SetChartPosition(position) => self.prefs.chart_position = position,
            Cmd::SetDrawerTab(tab) => {
                self.prefs.drawer_tab = tab;
                self.prefs.drawer_open = true;
            }
            Cmd::ToggleDrawer => self.prefs.drawer_open = !self.prefs.drawer_open,
            Cmd::Logs(action) => self.apply_logs_action(action),
            Cmd::Debug(command) => self.debug_command(command, ctx),
            Cmd::DebugPanel(action) => self.debug_action(action, ctx),
            Cmd::Gutter(event) => self.debug_gutter(event),
            Cmd::ToggleDebugPanel => self.prefs.debug_open = !self.prefs.debug_open,
            Cmd::ToggleAiPanel => self.ai_toggle_panel(),
            Cmd::Ai(action) => self.ai_action(action, ctx),
            Cmd::ProfilerToggle => self.profiler_toggle(),
            Cmd::ProfilerRun => self.profiler_start(ctx),
            Cmd::ProfilerCancel => self.profiler.cancel(),
            Cmd::RevealLine(line) => {
                if let Some(open) = self.open.as_mut() {
                    open.editor.show_line(line);
                    ctx.request_repaint();
                }
            }
            Cmd::OpenAlpacaSettings => self.actions.push(PineStudioAction::OpenAlpacaSettings),
            Cmd::SetEditorTheme(selection) => self.themes.select(selection),
            Cmd::OpenThemeSettings => self.actions.push(PineStudioAction::OpenEditorThemeSettings),
        }
        let _ = ctx;
    }

    /// The id of the person's unchanged copy of a bundled indicator, made now if there is none.
    fn copy_bundled(&mut self, indicator: &BundledIndicator) -> Option<ScriptId> {
        if let Some(copy) = library::picker::copy_of(indicator, &self.scripts) {
            return Some(copy.id.clone());
        }
        let source = crate::store::scripts::with_trailing_newline(indicator.source);
        let name = indicator.name.text();
        let created = self
            .with_store(|store| store.create(name, ScriptType::Indicator, Some(&source), true))?;
        self.refresh();
        Some(created.id)
    }

    /// Opens the Create Script Alert sheet for a script, against the focused chart's market.
    fn open_alert_sheet(&mut self, id: &str) {
        let Some(script) = self.script_named(id).cloned() else {
            return;
        };
        let Some(chart) = self.chart.clone() else {
            self.error = Some(
                tr!("Open a chart first: a script alert watches one chart's market and timeframe.")
                    .to_owned(),
            );
            return;
        };
        let matching: Vec<_> = chart
            .instances
            .iter()
            .filter(|instance| instance.script_id.as_deref() == Some(id))
            .cloned()
            .collect();
        let instance = match matching.as_slice() {
            [] => {
                self.error = Some(
                    tr!("Add this script to the focused chart before creating an alert.")
                        .to_owned(),
                );
                return;
            }
            [instance] => instance.clone(),
            _ => {
                self.error = Some(
                    tr!("This script is applied more than once. Remove the duplicate instance or arm it from the chart instance you want to watch.")
                        .to_owned(),
                );
                return;
            }
        };
        let program = compiler::compile(&instance.source, Limits::default(), &LibraryRegistry);
        let call_sites = if program.is_valid() {
            crate::pine::builtins::alert::call::call_sites(&program.statements)
        } else {
            Vec::new()
        };
        let hash = hash_source(&instance.source);
        let (endpoints, duplicate_exists) = self
            .shared
            .lock()
            .map(|store| {
                let duplicate = store.pine_subscriptions().iter().any(|s| {
                    s.source_hash == hash
                        && s.arms(chart.on, instance.id, &chart.symbol_key, &chart.timeframe)
                });
                (store.webhook_endpoints(), duplicate)
            })
            .unwrap_or_default();
        self.sheet = Some(Sheet::Alert(Box::new(AlertSheet {
            chart,
            instance,
            name: script.name,
            source: program.source,
            state: Default::default(),
            call_sites,
            endpoints,
            duplicate_exists,
        })));
    }

    /// Gives the script a new name; the message is what the Rename sheet says when it cannot.
    pub(crate) fn rename_script(&mut self, id: &str, name: &str) -> Result<(), String> {
        let Some(store) = self.script_store.as_mut() else {
            return Err(tr!("The scripts folder isn't available.").to_owned());
        };
        store.rename(id, name).map_err(|error| error.to_string())?;
        self.refresh();
        Ok(())
    }

    pub(super) fn save_open(&mut self) {
        let Some(open) = self.open.as_mut() else {
            return;
        };
        // The file changed under unsaved typing and the person has not said which to keep: saving
        // now would overwrite the outside edit.
        if open.watch.conflict.is_some() {
            return;
        }
        let id = open.id.clone();
        // The editor shows what lands on disk: a saved script always ends in a newline.
        let source = crate::store::scripts::with_trailing_newline(&open.editor.source);
        // What the editor last read from the file. If the file is no longer that, someone else wrote
        // it and this save would overwrite their work.
        let expected = open.editor.saved_source().to_owned();
        let outcome = self
            .script_store
            .as_mut()
            .map(|store| store.save_if_unchanged(&id, &source, &expected));
        match outcome {
            None => {}
            Some(Ok(script)) => {
                if let Some(open) = self.open.as_mut() {
                    open.editor.source.clone_from(&source);
                    open.editor.mark_saved();
                    open.script_type = script.script_type;
                }
                self.refresh();
            }
            Some(Err(crate::store::scripts::ScriptStoreError::ChangedOnDisk)) => {
                // Not saved. Look at the file at once, without waiting for it to settle, so the
                // question appears over the typing.
                if let Some(open) = self.open.as_mut() {
                    open.watch.force = true;
                }
            }
            Some(Err(error)) => self.error = Some(error.to_string()),
        }
    }

    pub(crate) fn delete_script(&mut self, id: &str) {
        if self.open.as_ref().map(|o| o.id.as_str()) == Some(id) {
            self.close_script();
        }
        self.debug.script_deleted(id);
        self.profiler.script_deleted(id);
        self.ai_forget_history(id);
        self.with_store(|store| store.delete(id));
        self.refresh();
    }

    pub(crate) fn create_script(&mut self, name: &str) -> Result<(), String> {
        let Some(store) = self.script_store.as_mut() else {
            return Err(tr!("The scripts folder isn't available.").to_owned());
        };
        match store.create(name, ScriptType::Indicator, None, false) {
            Ok(script) => {
                self.refresh();
                self.cmds.push(Cmd::Select(script.id));
                Ok(())
            }
            Err(error) => Err(error.to_string()),
        }
    }

    /// The save panel runs on the workers that wait on the user; its answer comes back through
    /// `export`.
    fn begin_export(&mut self, ctx: &egui::Context, id: &str) {
        let Some(script) = self.script_named(id) else {
            return;
        };
        let default = format!("{}.pine", script.name);
        let id = id.to_owned();
        let prompt = tr!("Export Script");
        self.export = Some(work_queue::SNAPSHOTS.start(Some(ctx.into()), move || {
            let escape = |text: &str| text.replace('\\', "\\\\").replace('"', "\\\"");
            let script = format!(
                "POSIX path of (choose file name with prompt \"{}\" default name \"{}\")",
                escape(prompt),
                escape(&default)
            );
            let output = std::process::Command::new("osascript")
                .args(["-e", &script])
                .output();
            let path = output
                .ok()
                .filter(|o| o.status.success())
                .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim().to_owned()))
                .filter(|p| !p.as_os_str().is_empty());
            (id, path)
        }));
    }

    /// Whether `raw` is the name the script being renamed already has, which stays as it is.
    fn is_own_name(&self, raw: &str, renaming: Option<&str>) -> bool {
        renaming
            .and_then(|id| self.script_named(id))
            .is_some_and(|script| script.name == raw)
    }

    /// What `raw` will be saved as, when that is not what was typed.
    pub(crate) fn name_note(&self, raw: &str, renaming: Option<&str>) -> Option<String> {
        if self.is_own_name(raw, renaming) {
            return None;
        }
        let name = crate::model::pine::script_name::portable(raw).ok()?;
        (name != raw.trim()).then(|| tr!("Will be saved as “{name}”.", name = name))
    }

    /// What is wrong with `raw` as a script's name, if anything. `renaming` is the script being
    /// renamed: its own name is not taken.
    pub(crate) fn name_problem(&self, raw: &str, renaming: Option<&str>) -> Option<String> {
        if self.is_own_name(raw, renaming) {
            return None;
        }
        match crate::model::pine::script_name::portable(raw) {
            Err(error) => (!raw.trim().is_empty()).then(|| error.to_string()),
            Ok(clean) => self
                .scripts
                .iter()
                .any(|s| {
                    s.name.to_lowercase() == clean.to_lowercase() && Some(s.id.as_str()) != renaming
                })
                .then(|| crate::store::scripts::ScriptStoreError::NameConflict.to_string()),
        }
    }
}
