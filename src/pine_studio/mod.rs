//! The Pine Studio window: file-backed Pine script library, editor, preview chart and drawer.
//! A port of DegenView's `PineStudioView` and its view models.
//!
//! Layout (see `workspace.rs`): the bar's script button opens the indicator picker over the scripts, and for the
//! open script the window is a split between the code editor and the preview chart, with the
//! Inputs / Report / Problems drawer under the chart.

pub mod ai;
mod bar;
mod commands;
pub mod debug;
mod dock;
pub mod drawer;
pub mod editor;
pub mod inputs;
pub mod library;
mod menu_bar;
mod migrate_swift;
mod open_script;
mod preview;
pub mod profiler;
mod rail;
pub mod run_bars;
mod sheets;
pub mod theme_preview;
mod workspace;

use crate::host::editor_theme::EditorThemeHost;
use crate::i18n::tr;
use crate::model::alert::pine::{ChartKey, PineAlertSubscription};
use crate::model::indicators::catalog::EntryKey;
use crate::model::pine::instance::PineInstance;
use crate::model::pine::script::{CompileStatus, LocalScript, ScriptId, ScriptType};
use crate::service::work_queue::Pending;
use crate::store::SharedStore;
use crate::store::scripts::ScriptStore;
use crate::store::scripts::registry::LibraryRegistry;
use crate::ui::shortcut;
use crate::ui::theme;
use commands::Cmd;
use degenview_pine::compiler;
use degenview_pine::syntax::token::Limits;
use editor::EditorState;
use eframe::egui::{self, Ui};
use library::picker::Picker;
use library::prefs::LayoutPrefs;
pub use library::unsaved::{ExitDecision, ExitReason};
use library::unsaved::{ExitPrompt, UnsavedChoice, UnsavedScript};
use migrate_swift::swift_scripts_dir;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// What the Pine Studio asks the app to do.
#[derive(Clone, Debug, PartialEq)]
pub enum PineStudioAction {
    /// Add the script to the focused chart.
    AddToChart {
        script_id: String,
        name: String,
        source: String,
    },
    /// Save a Pine alert from the selected script.
    SavePineAlert(Box<PineAlertSubscription>),
    /// Open the market provider's credential settings.
    OpenAlpacaSettings,
    OpenOandaSettings,
    OpenTiingoSettings,
    OpenBitpandaSettings,
    OpenTwelveDataSettings,
    /// Open the webhooks list in Settings.
    OpenWebhookSettings,
    /// Open Settings on the AI Assistant page.
    OpenAiSettings,
    /// Open Settings on the Pine Studio page, where the editor's themes are.
    OpenEditorThemeSettings,
    /// Move the editor docked beside a chart into the Pine Studio tab, in a window of its own
    /// if `new_window`.
    OpenInTab {
        new_window: bool,
    },
    /// Close the editor docked beside a chart.
    CloseDock,
}

impl From<crate::workspace::PineChartTarget> for ChartInfo {
    fn from(target: crate::workspace::PineChartTarget) -> Self {
        let source = target.instrument.source;
        Self {
            on: target.on,
            construction: target.construction,
            title: source.display_symbol(&target.instrument.symbol),
            source_name: source.name_beside(&target.instrument.symbol).to_owned(),
            timeframe: target.timeframe.interval().to_owned(),
            symbol_key: target.symbol_key,
            instances: target.instances,
        }
    }
}

/// The focused chart a script alert would watch: its market and timeframe.
#[derive(Clone, Debug, PartialEq)]
pub struct ChartInfo {
    pub on: ChartKey,
    /// "BTC/USDT".
    pub title: String,
    /// "Binance".
    pub source_name: String,
    /// "1h".
    pub timeframe: String,
    /// `"<SLUG>:<ticker>"`, what a subscription stores.
    pub symbol_key: String,
    pub construction: Option<crate::model::chart::synthetic::Construction>,
    /// Applied scripts on this chart supply starting input values when there is one matching instance.
    pub instances: Vec<PineInstance>,
}

/// How the open editor stands against the file on disk. A write from outside the editor (the
/// MCP server) must honour it the way the editor's own Save does.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct OpenDiskState {
    /// The file's text as the editor last read it.
    pub saved_source: String,
    /// The file changed under unsaved typing and the person has not chosen which to keep.
    pub conflict: bool,
}

/// The script open in the editor.
pub struct OpenScript {
    pub id: ScriptId,
    pub name: String,
    pub script_type: ScriptType,
    pub editor: EditorState,
    pub has_alerts: bool,
    /// Whether the file is being edited outside the app, and the question that raises.
    pub watch: library::external::Watch,
}

pub(crate) enum Sheet {
    New {
        name: String,
        error: Option<String>,
        needs_focus: bool,
    },
    Rename {
        id: ScriptId,
        name: String,
        error: Option<String>,
        needs_focus: bool,
    },
    ConfirmDelete {
        id: ScriptId,
        name: String,
    },
    /// The Create Script Alert sheet for one script.
    Alert(Box<crate::ui::alert::pine_editor::PineAlertEditorState>),
}

pub struct PineStudio {
    id: u64,
    shared: SharedStore,
    script_store: Option<ScriptStore>,
    pub(crate) scripts: Vec<LocalScript>,
    loaded: bool,
    last_scan: Instant,
    pub(crate) prefs: LayoutPrefs,
    saved_prefs: LayoutPrefs,
    /// The indicator picker over the scripts, which the bar's script button opens.
    picker: Picker,
    pub(crate) open: Option<OpenScript>,
    pub(crate) sheet: Option<Sheet>,
    /// "Save changes?" over a tab close or a quit, while it waits for an answer.
    exit_prompt: Option<ExitPrompt>,
    /// The answer, for the app to read once with `take_exit_decision`.
    exit_decision: Option<ExitDecision>,
    pub(crate) chart: Option<ChartInfo>,
    pub(crate) error: Option<String>,
    pub(crate) cmds: Vec<Cmd>,
    pub(crate) preview: workspace::PreviewState,
    /// The Logs tab's state.
    logs: drawer::logs::LogsPane,
    /// Breakpoints, watches and the debugging session of the open script.
    pub(crate) debug: debug::DebugPanel,
    /// Whether the profiler is on, the run in flight and the profile it made.
    pub(crate) profiler: profiler::Profiler,
    /// The AI assistant's conversation about the open script.
    pub(crate) ai: ai::Assistant,
    /// What the profile on screen would have to be of to be current; kept up to date while the
    /// profiler is on.
    profiler_now: Option<profiler::ProfileKey>,
    pub(crate) problems_copied: Option<Instant>,
    actions: Vec<PineStudioAction>,
    export: Option<Pending<(ScriptId, Option<PathBuf>)>>,
    /// The editor's themes, which the Theme menu lists and chooses from.
    themes: EditorThemeHost,
    /// Set for the editor docked beside a chart: it has no preview chart of its own, and keeps
    /// its own preferences.
    dock: Option<dock::Dock>,
}

impl PineStudio {
    pub fn new(id: u64, shared: SharedStore, themes: EditorThemeHost) -> Self {
        let mut studio = Self {
            themes,
            ..Self::with_script_store(id, shared, ScriptStore::default_location())
        };
        studio.ai.claude = Some(std::sync::Arc::new(crate::host::doji::ClaudeLink::for_app()));
        studio
    }

    pub fn with_script_store(
        id: u64,
        shared: SharedStore,
        script_store: Option<ScriptStore>,
    ) -> Self {
        let prefs = LayoutPrefs::load(&shared);
        Self {
            id,
            picker: Picker::new(shared.clone(), id),
            preview: workspace::PreviewState::load(&shared),
            logs: drawer::logs::LogsPane::load(&shared),
            debug: debug::DebugPanel::load(&shared),
            profiler: profiler::Profiler::default(),
            ai: ai::Assistant::default(),
            profiler_now: None,
            shared,
            script_store,
            scripts: Vec::new(),
            loaded: false,
            last_scan: Instant::now(),
            saved_prefs: prefs.clone(),
            prefs,
            open: None,
            sheet: None,
            exit_prompt: None,
            exit_decision: None,
            chart: None,
            error: None,
            cmds: Vec::new(),
            actions: Vec::new(),
            export: None,
            problems_copied: None,
            dock: None,
            // A placeholder that publishes nothing; the app's host comes through `new`.
            themes: EditorThemeHost::default(),
        }
    }

    fn ensure_loaded(&mut self) {
        if !self.loaded {
            self.first_load();
        }
    }

    /// Saves the open script on the next frame: the File menu's ⌘S reaches the app, not the
    /// editor, so the app forwards it here.
    pub fn request_save(&mut self) {
        if self.open.is_some() {
            self.cmds.push(Cmd::Save);
        }
    }

    /// What the Edit menu may do for the open script's editor: nothing unless it has the keyboard.
    pub fn edit_menu(&self) -> crate::native_bridge::EditMenu {
        self.open
            .as_ref()
            .map(|open| open.editor.edit_menu())
            .unwrap_or_default()
    }

    /// An Edit-menu item chosen by the app, run by the editor on its next frame.
    pub fn edit_command(&mut self, action: editor::EditAction) {
        if let Some(open) = self.open.as_mut() {
            open.editor.request_edit(action);
        }
    }

    /// Whether File ▸ New Script may run: not while another sheet is up, which it would replace.
    pub fn can_create_script(&self) -> bool {
        self.sheet.is_none()
    }

    /// The New Script button's action, from the menu or the keyboard.
    pub fn new_script(&mut self) {
        if self.can_create_script() {
            self.cmds.push(Cmd::NewScript);
        }
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    // MARK: iCloud Sync

    /// The open script, if its editor holds text that is not saved. Cheap: iCloud Sync asks every
    /// frame so it never overwrites what is being typed.
    pub fn open_unsaved_id(&self) -> Option<String> {
        self.open
            .as_ref()
            .filter(|open| open.editor.is_dirty())
            .map(|open| open.id.clone())
    }

    /// Changes whenever the library does: a script created, saved, renamed, starred or deleted.
    pub fn library_signature(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for script in &self.scripts {
            (
                &script.id,
                &script.name,
                script.modified_at_ms,
                script.is_favorite,
            )
                .hash(&mut hasher);
        }
        hasher.finish()
    }

    // MARK: Unsaved changes

    /// The scripts whose text differs from what is saved: the open editor's, and the drafts kept
    /// for scripts opened earlier.
    pub fn unsaved_scripts(&mut self) -> Vec<UnsavedScript> {
        if !self.loaded {
            return Vec::new();
        }
        let mut found = Vec::new();
        let open_id = self.open.as_ref().map(|open| open.id.clone());
        if let Some(open) = self.open.as_ref().filter(|open| open.editor.is_dirty()) {
            let (added, removed) =
                library::unsaved::lines_changed(open.editor.saved_source(), &open.editor.source);
            found.push(UnsavedScript {
                id: open.id.clone(),
                name: open.name.clone(),
                script_type: open.script_type,
                added,
                removed,
            });
        }
        let others: Vec<LocalScript> = self
            .scripts
            .iter()
            .filter(|script| Some(&script.id) != open_id.as_ref())
            .cloned()
            .collect();
        for script in others {
            let draft = self
                .with_store(|store| store.draft(&script.id))
                .flatten()
                .filter(|draft| draft.source != script.source);
            if let Some(draft) = draft {
                let (added, removed) =
                    library::unsaved::lines_changed(&script.source, &draft.source);
                found.push(UnsavedScript {
                    id: script.id,
                    name: script.name,
                    script_type: script.script_type,
                    added,
                    removed,
                });
            }
        }
        found
    }

    /// Asks before `reason` goes ahead. False when nothing is unsaved (go ahead); true when the
    /// question is up, and `take_exit_decision` reports the answer. Asking again while it is up
    /// keeps the same question.
    pub fn begin_exit(&mut self, reason: ExitReason) -> bool {
        if let Some(prompt) = self.exit_prompt.as_mut() {
            prompt.reason = reason;
            return true;
        }
        let mut scripts = self.unsaved_scripts();
        // Closing a chart tab leaves the drafts of other scripts where they are: only what is in
        // its own editor is asked about.
        if self.dock.is_some() && reason == ExitReason::CloseTab {
            let open = self.open.as_ref().map(|open| open.id.as_str());
            scripts.retain(|script| Some(script.id.as_str()) == open);
        }
        if scripts.is_empty() {
            return false;
        }
        self.exit_prompt = Some(ExitPrompt { reason, scripts });
        true
    }

    /// Drops the question without an answer (the quit it was asked for was called off).
    pub fn cancel_exit(&mut self) {
        self.exit_prompt = None;
    }

    pub fn take_exit_decision(&mut self) -> Option<ExitDecision> {
        self.exit_decision.take()
    }

    fn resolve_exit(&mut self, prompt: &ExitPrompt, choice: UnsavedChoice) {
        let proceed = match choice {
            UnsavedChoice::Save => self.save_unsaved(&prompt.scripts),
            UnsavedChoice::Discard => {
                self.discard_unsaved(&prompt.scripts);
                true
            }
            UnsavedChoice::Cancel => false,
        };
        self.exit_prompt = None;
        self.exit_decision = Some(ExitDecision {
            reason: prompt.reason,
            proceed,
        });
    }

    /// Saves each script's edited text; false if any could not be written (the error alert says
    /// why, and the window stays).
    fn save_unsaved(&mut self, scripts: &[UnsavedScript]) -> bool {
        let mut all_saved = true;
        for script in scripts {
            if self.open.as_ref().is_some_and(|open| open.id == script.id) {
                self.save_open();
                all_saved &= self
                    .open
                    .as_ref()
                    .is_none_or(|open| !open.editor.is_dirty());
                continue;
            }
            let saved = self
                .with_store(|store| {
                    let Some(draft) = store.draft(&script.id)? else {
                        return Ok(());
                    };
                    store.save(&script.id, &draft.source).map(|_| ())
                })
                .is_some();
            all_saved &= saved;
        }
        self.refresh();
        all_saved
    }

    /// Puts each script back to its saved text and forgets the drafts.
    fn discard_unsaved(&mut self, scripts: &[UnsavedScript]) {
        for script in scripts {
            self.with_store(|store| store.discard_draft(&script.id));
            if let Some(open) = self.open.as_mut().filter(|open| open.id == script.id) {
                let saved = open.editor.saved_source().to_owned();
                open.editor.replace_source(&saved, true);
            }
        }
        self.editor_changed();
    }

    /// The window title: the open script's name (and " — Edited" while unsaved).
    pub fn title(&self) -> String {
        match &self.open {
            Some(open) if open.editor.is_dirty() => {
                tr!("{name} — Edited", name = open.name)
            }
            Some(open) => open.name.clone(),
            None => "Pine Studio".to_owned(),
        }
    }

    /// The bars the script is debugged, profiled and tried on: the docked editor's chart's, the
    /// preview chart's in the Pine Studio tab.
    fn run_bars(&self) -> Option<run_bars::RunBars<'_>> {
        match &self.dock {
            Some(dock) => dock.bars(),
            None => Some(self.preview.run_bars()),
        }
    }

    /// "Stop at bar": waits for a candle of that chart to be clicked.
    fn begin_bar_pick(&mut self) {
        match self.dock.as_mut() {
            Some(dock) => dock.begin_bar_pick(),
            None => {
                // The chart has to be there to be clicked.
                self.prefs.chart_visible = true;
                self.preview.begin_bar_pick();
            }
        }
    }

    pub fn cancel_bar_pick(&mut self) {
        match self.dock.as_mut() {
            Some(dock) => dock.cancel_bar_pick(),
            None => self.preview.cancel_bar_pick(),
        }
    }

    pub fn is_picking_bar(&self) -> bool {
        match &self.dock {
            Some(dock) => dock.is_picking_bar(),
            None => self.preview.is_picking_bar(),
        }
    }

    fn take_picked_bar(&mut self) -> Option<i64> {
        match self.dock.as_mut() {
            Some(dock) => dock.take_picked_bar(),
            None => self.preview.take_picked_bar(),
        }
    }

    /// The Logs tab's range of bars: waits for a drag over them.
    fn begin_range_pick(&mut self) {
        match self.dock.as_mut() {
            Some(dock) => dock.begin_range_pick(),
            None => {
                // The chart has to be there to be dragged on.
                self.prefs.chart_visible = true;
                self.preview.begin_range_pick();
            }
        }
    }

    pub fn cancel_range_pick(&mut self) {
        match self.dock.as_mut() {
            Some(dock) => dock.cancel_range_pick(),
            None => self.preview.cancel_range_pick(),
        }
    }

    pub fn is_picking_range(&self) -> bool {
        match &self.dock {
            Some(dock) => dock.is_picking_range(),
            None => self.preview.is_picking_range(),
        }
    }

    fn take_picked_range(&mut self) -> Option<(i64, i64)> {
        match self.dock.as_mut() {
            Some(dock) => dock.take_picked_range(),
            None => self.preview.take_picked_range(),
        }
    }

    /// The inputs `id` runs with: those of the one instance of it among `instances`, else the
    /// stored ones.
    fn inputs_for(
        &self,
        id: &str,
        instances: &[crate::model::pine::instance::PineInstance],
    ) -> std::collections::HashMap<String, crate::model::pine::instance::StoredInput> {
        let mut matching = instances
            .iter()
            .filter(|instance| instance.script_id.as_deref() == Some(id));
        let instance = matching.next().filter(|_| matching.next().is_none());
        instance.map_or_else(
            || self.preview.alert_inputs(id),
            |instance| instance.inputs.clone(),
        )
    }

    // MARK: Frame

    pub fn ui(&mut self, ui: &mut Ui, chart: Option<ChartInfo>) -> Vec<PineStudioAction> {
        self.chart = chart;
        let ctx = ui.ctx().clone();
        self.begin_frame(&ctx);
        self.shortcuts(&ctx);
        if !self.under_picker() {
            self.debug_shortcuts(&ctx);
            self.profiler_shortcuts(&ctx);
        }
        self.debug_frame(&ctx);
        self.profiler_frame(&ctx);
        // Before the toolbar and the editor: a picker takes the arrows, Return and Escape
        // before either sees them.
        self.picker_ui(&ctx);
        if let Some(source) = self.preview.market_picker(&ctx) {
            self.open_market_settings(source);
        }

        egui::Panel::top("pine-studio-toolbar")
            .exact_size(crate::ui::kit::bar::HEIGHT)
            .resizable(false)
            .frame(egui::Frame::new().fill(theme::chrome()))
            .show(ui, |ui| self.show_bar(ui));

        self.sync_logs_range();
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::background()))
            .show(ui, |ui| self.detail_ui(ui));

        self.sheets_ui(&ctx);
        self.apply_cmds(&ctx);
        self.save_logs_prefs();
        self.end_frame(&ctx);
        std::mem::take(&mut self.actions)
    }

    fn begin_frame(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let mut scanned = false;
        if !self.loaded {
            self.first_load();
        } else if self.last_scan.elapsed() > Duration::from_millis(1500) {
            // Files edited, added or renamed outside the app show up.
            self.refresh();
            scanned = true;
        } else if self.external_scan_due(now) {
            // The open script's own file moved: look at it now, not at the next full scan.
            self.refresh();
            scanned = true;
        }
        if scanned {
            self.reconcile_open(ctx, now);
        }
        // A script being open is a file to follow, a little more often than the full scan.
        ctx.request_repaint_after(if self.open.is_some() {
            library::external::FAST_POLL
        } else {
            Duration::from_millis(1500)
        });
        self.ai_begin_frame(ctx);
        let exported = self.export.as_mut().and_then(Pending::poll);
        if self
            .export
            .as_ref()
            .is_some_and(|export| !export.is_pending())
        {
            self.export = None;
        }
        if let Some((id, Some(path))) = exported {
            self.with_store(|store| store.export(&id, &path));
        }
    }

    /// Whether the script picker or the market picker covers the studio.
    fn under_picker(&self) -> bool {
        self.picker.is_open() || self.preview.picking_market()
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let (save, picker, chart, new_script) = ctx.input(|i| {
            (
                shortcut::SAVE.peek(i),
                shortcut::OPEN_SCRIPT_PICKER.peek(i),
                shortcut::TOGGLE_PREVIEW_CHART.peek(i),
                // macOS owns New Script in its File menu (`NativeCommand::NewScript`).
                !shortcut::is_mac() && shortcut::NEW_SCRIPT.peek(i),
            )
        });
        if new_script {
            self.new_script();
        }
        if save && self.open.is_some() {
            self.cmds.push(Cmd::Save);
        }
        // Under an open picker these would change what cannot be seen.
        if self.under_picker() {
            return;
        }
        if picker {
            self.cmds.push(Cmd::OpenScriptPicker);
        }
        if chart {
            self.cmds.push(Cmd::ToggleChart);
        }
    }

    fn picker_ui(&mut self, ctx: &egui::Context) {
        if !self.picker.is_open() {
            return;
        }
        // A question the studio has to ask comes first.
        if self.sheet.is_some()
            || self.error.is_some()
            || self.exit_prompt.is_some()
            || self.ai.review.is_some()
        {
            self.picker.close();
            return;
        }
        let open_id = self.open.as_ref().map(|open| open.id.as_str());
        self.picker
            .show(ctx, &self.scripts, open_id, &mut self.cmds);
    }

    /// Puts a script the person opened first among the picker's recents.
    fn used_script(&self, id: &str) {
        if let Ok(store) = self.shared.lock() {
            let _ = store.record_recent_indicator(&EntryKey::Script(id.to_owned()));
        }
    }

    fn end_frame(&mut self, ctx: &egui::Context) {
        if let Some(open) = self.open.as_mut()
            && open.editor.take_draft_due(Instant::now())
        {
            self.write_draft();
        }
        // Compile once typing pauses, not on every keystroke.
        if let Some(open) = self.open.as_ref() {
            if open.editor.compile_due(Instant::now()) {
                self.editor_changed();
            } else if open.editor.compile_pending() {
                ctx.request_repaint_after(editor::COMPILE_DELAY);
            }
        }
        self.preview.tick(ctx);
        self.save_prefs();
    }

    fn save_prefs(&mut self) {
        if let Some(dock) = self.dock.as_mut() {
            dock.save(&self.shared, &self.prefs);
        } else if self.prefs != self.saved_prefs {
            self.prefs.save(&self.shared);
            self.saved_prefs = self.prefs.clone();
        }
    }

    // MARK: Store

    /// Runs a store operation; a failure becomes the alert.
    fn with_store<T>(
        &mut self,
        operation: impl FnOnce(&mut ScriptStore) -> Result<T, crate::store::scripts::ScriptStoreError>,
    ) -> Option<T> {
        let store = self.script_store.as_mut()?;
        match operation(store) {
            Ok(value) => Some(value),
            Err(error) => {
                self.error = Some(error.to_string());
                None
            }
        }
    }

    fn first_load(&mut self) {
        self.loaded = true;
        let seeded: bool = self
            .shared
            .lock()
            .ok()
            .and_then(|s| s.setting(library::demo::SEEDED_KEY))
            .unwrap_or(false);
        if !seeded
            && self
                .with_store(|store| {
                    // A user who already has scripts is not offered the examples again; one
                    // coming from the Swift app first gets their own scripts.
                    if store.all_scripts()?.is_empty() {
                        let brought = match swift_scripts_dir() {
                            Some(folder) if folder.is_dir() => store.import_folder(&folder)?,
                            _ => 0,
                        };
                        if brought == 0 {
                            library::demo::add_missing(store)?;
                        }
                    }
                    Ok(())
                })
                .is_some()
            && let Ok(shared) = self.shared.lock()
        {
            let _ = shared.set_setting(library::demo::SEEDED_KEY, &true);
        }
        self.refresh();
        self.import_swift_inputs();
        // Reopen where the user left off.
        if let Some(id) = self.prefs.selected_script_id.clone()
            && self.scripts.iter().any(|s| s.id == id)
        {
            self.open_script(&id);
        }
    }

    pub(crate) fn refresh(&mut self) {
        self.last_scan = Instant::now();
        let Some(scripts) = self.with_store(|store| store.all_scripts()) else {
            return;
        };
        self.scripts = scripts;
        // The open script vanished (deleted in Finder): close it.
        if let Some(open) = &self.open
            && !self.scripts.iter().any(|s| s.id == open.id)
        {
            self.close_script();
        } else if let Some(open) = self.open.as_mut()
            && let Some(script) = self.scripts.iter().find(|s| s.id == open.id)
        {
            open.name = script.name.clone();
            open.script_type = script.script_type;
        }
    }

    pub(crate) fn script_named(&self, id: &str) -> Option<&LocalScript> {
        self.scripts.iter().find(|s| s.id == id)
    }
}

/// Compiles the editor's text and stores the diagnostics and status the chip and Problems read.
fn compile_into(editor: &mut EditorState) {
    let program = compiler::compile(&editor.source, Limits::default(), &LibraryRegistry);
    editor.status = CompileStatus::of(&program.diagnostics);
    editor.diagnostics = program.diagnostics;
    editor.compiled();
}

#[cfg(test)]
mod tests;
