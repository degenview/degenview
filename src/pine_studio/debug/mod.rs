//! The debugger as the Pine Studio drives it: one session at a time on the open script, the
//! breakpoints and watches saved for each script, and everything the panels show of a stopped
//! script.
//!
//! [`DebugPanel`] holds the parts and the rules between them:
//!
//! - `kept`: the breakpoints and watches, saved as they change (`state` has their rules);
//! - `lines`: how the breakpoints stand in the text on screen;
//! - `run`: the session, and all that is only true while there is one;
//! - `console`: what was asked of stopped scripts;
//! - `bars`: the chart's bars, and the one to stop at.
//!
//! `panel` draws them and returns [`PanelAction`]s, the editor's gutter returns [`GutterEvent`]s,
//! and `host` feeds both back through [`DebugPanel::apply`] and [`DebugPanel::gutter`]. Nothing
//! here touches the interpreter: a [`Run`] sends commands to a session and reads the events that
//! come back.

pub(in crate::pine_studio) mod bars;
mod console;
#[cfg(test)]
pub(in crate::pine_studio) mod gallery;
pub(in crate::pine_studio) mod host;
mod kept;
mod lines;
pub mod marks;
pub(in crate::pine_studio) mod panel;
#[cfg(test)]
mod panel_gallery;
pub mod run;
#[cfg(test)]
mod session_tests;
pub mod state;
#[cfg(test)]
pub(in crate::pine_studio) mod studio_tests;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use crate::i18n::tr;
use crate::store::SharedStore;
use degenview_market_core::market::bucket::Calendar;
use degenview_market_core::{Kline, Timeframe};
use degenview_pine::compiler::LibraryResolver;
use degenview_pine::compiler::program::{ChartTheme, InputValue, SymbolInfo};
use degenview_pine::debug::{BarBreak, DebugCommand, DebugConfig, SourceMap, ValueRef, Watched};

use bars::{BarKey, ChartBars, parse_bar_break};
use console::Console;
use kept::Kept;
use lines::ScriptLines;
use marks::{DebugMarks, GutterEvent};
use panel::PanelUi;
use run::{News, Run, RunLogs, Shown};
pub use state::BreakpointEdit;
use state::ScriptDebugState;

/// What a session is started on: the preview chart's bars as they are now.
pub struct DebugFeed {
    pub bars: Vec<Kline>,
    pub symbol: SymbolInfo,
    pub inputs: HashMap<String, InputValue>,
    pub now_ms: i64,
    /// Open times of the first and last candle the preview shows: what a script reading
    /// `chart.left_visible_bar_time` and `chart.right_visible_bar_time` sees.
    pub visible_range: Option<(i64, i64)>,
    pub theme: ChartTheme,
    /// The preview chart's timeframe.
    pub timeframe: Option<Timeframe>,
    /// "BTCUSDT · 1D": shown beside the bar context.
    pub label: String,
}

impl DebugFeed {
    fn config(self, source: &str, libraries: Box<dyn LibraryResolver + Send>) -> DebugConfig {
        let mut config = DebugConfig::new(source, self.symbol, self.bars, self.now_ms);
        config.inputs = self.inputs;
        config.theme = Some(self.theme);
        config.timeframe = self.timeframe;
        config.visible_range = self.visible_range;
        config.libraries = libraries;
        config.security_data = Some(Box::new(
            crate::host::pine::KlineSecurityDataProvider::default(),
        ));
        config
    }
}

/// How a session begins.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StartMode {
    /// Run to the first breakpoint, or to the end.
    Run,
    /// Stop at the first statement.
    Entry,
}

/// A message under the toolbar, for what a click could not do.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Notice {
    pub text: String,
    pub error: bool,
}

impl Notice {
    /// Something the person should know.
    fn info(text: String) -> Self {
        Self { text, error: false }
    }

    /// Something that did not work.
    fn error(text: String) -> Self {
        Self { text, error: true }
    }
}

/// What the panels ask for.
#[derive(Clone, Debug, PartialEq)]
pub enum PanelAction {
    Command(DebugCommand),
    SelectFrame(usize),
    /// Open or close a row of the variables or watches tree. `key` names it by its path of names,
    /// so it stays open from stop to stop.
    ToggleRow {
        key: String,
        reference: ValueRef,
    },
    LoadMore {
        reference: ValueRef,
    },
    /// A row of the variables tree was picked: the arrow keys move from it.
    Cursor(String),
    AddWatch(String),
    EditWatch {
        index: usize,
        text: String,
    },
    RemoveWatch(usize),
    SetBreakpointEnabled {
        id: u64,
        enabled: bool,
    },
    EditBreakpoint {
        id: u64,
        edit: BreakpointEdit,
    },
    RemoveBreakpoint(u64),
    RemoveAllBreakpoints,
    EnableAllBreakpoints(bool),
    /// Show a source line in the editor.
    GotoLine(usize),
    /// Stop at the start of a bar: `text` is a bar index, or a time `YYYY-MM-DD HH:MM` in UTC.
    BreakOnBar(String),
    ClearBarBreak,
    /// Wait for a click on a candle of the preview chart, and stop at its bar.
    PickBar,
    CancelPickBar,
    Evaluate(String),
    ClearConsole,
    Close,
}

/// The sections of the debug panel's second column; each has a bit in `LayoutPrefs::debug_sections`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Section {
    Watches = 1,
    Stack = 2,
    Breakpoints = 4,
    Console = 8,
}

/// The debugger of the open script.
pub struct DebugPanel {
    /// The breakpoints and watches, which outlive every session.
    kept: Kept,
    lines: ScriptLines,
    /// The session, until another takes its place: one that has ended stays to be read.
    run: Option<Run>,
    console: Console,
    /// The preview chart's bars.
    bars: ChartBars,
    /// The bar to stop at, whichever session reaches it.
    bar_break: Option<BarBreak>,
    /// The preview chart is waiting for a click on a candle (set by the host each frame).
    picking_bar: bool,
    notice: Option<Notice>,
    /// What the panel's own controls hold.
    ui: PanelUi,
}

impl DebugPanel {
    pub fn load(shared: &SharedStore) -> Self {
        Self {
            kept: Kept::load(shared),
            lines: ScriptLines::default(),
            run: None,
            console: Console::default(),
            bars: ChartBars::default(),
            bar_break: None,
            picking_bar: false,
            notice: None,
            ui: PanelUi::default(),
        }
    }

    /// Takes the open times of the bars the preview chart shows, and the calendar they follow.
    pub fn set_bars(&mut self, times: Vec<i64>, calendar: Option<Calendar>, key: Option<BarKey>) {
        self.bars = ChartBars::new(times, calendar, key);
    }

    // MARK: Scripts

    /// Another script is open: its breakpoints and watches replace these, and a session on the
    /// old one ends.
    pub fn script_changed(&mut self, id: &str) {
        if !self.kept.open(id) {
            return;
        }
        self.end_session();
        self.lines = ScriptLines::default();
        self.notice = None;
        self.console.clear();
        self.bar_break = None;
        self.ui.stop_editing();
    }

    pub fn script_deleted(&mut self, id: &str) {
        if self.kept.forget(id) {
            self.end_session();
            self.ui.stop_editing();
        }
    }

    // MARK: The text

    /// Keeps the statement map of the editor's text, which says which lines a breakpoint can stop
    /// at. A text that does not compile has none; the last good one stays until the next does.
    pub fn set_map(&mut self, map: Option<SourceMap>) {
        self.lines.set_map(map);
    }

    pub fn has_map(&self) -> bool {
        self.lines.has_map()
    }

    /// The editor's text this frame: breakpoints follow the lines it moves.
    pub fn observe_text(&mut self, text: &str) {
        if let Some(previous) = self.lines.observe(text) {
            self.kept.change(|state| state.follow_edit(&previous, text));
            self.send_breakpoints();
        }
    }

    // MARK: Session

    /// The script was edited after the session started: it is still running the old text.
    pub fn is_out_of_date(&self, current: &str) -> bool {
        self.run
            .as_ref()
            .is_some_and(|run| run.is_out_of_date(current))
    }

    /// Whether the toolbar should offer `command`.
    pub fn allows(&self, command: DebugCommand) -> bool {
        run::allows(self.run.as_ref(), command)
    }

    /// True when `Continue` would start a new run rather than resume one.
    pub fn would_start(&self) -> bool {
        run::would_start(self.run.as_ref())
    }

    pub fn start(
        &mut self,
        source: &str,
        mut feed: DebugFeed,
        mode: StartMode,
        libraries: Box<dyn LibraryResolver + Send>,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) {
        self.end_session();
        self.notice = None;
        let label = std::mem::take(&mut feed.label);
        let state = self.kept.state();
        let mut config = feed.config(source, libraries);
        config.breakpoints = state.specs();
        config.watches = state.watches.clone();
        config.stop_on_entry = mode == StartMode::Entry;
        config.bar_break = self.bar_break;
        match Run::start(config, label, wake) {
            Ok(run) => self.run = Some(run),
            Err(error) => self.notice = Some(Notice::error(error)),
        }
    }

    /// Ends the session and forgets what it showed. Its breakpoints and watches stay.
    pub fn end_session(&mut self) {
        self.run = None;
    }

    /// Applies the toolbar's commands. `Restart` is the manager's, because it needs a fresh feed.
    pub fn command(&mut self, command: DebugCommand) -> bool {
        self.run.as_mut().is_some_and(|run| run.command(command))
    }

    /// Reads what the session has said. Returns whether anything changed.
    pub fn poll(&mut self) -> bool {
        let Some(run) = self.run.as_mut() else {
            return false;
        };
        run.poll(|news| match news {
            News::Stopped {
                notice: Some(notice),
            } => self.notice = Some(Notice::info(notice)),
            News::Stopped { notice: None } => drop_info(&mut self.notice),
            News::Answered { line, result } => self.console.answer(line, result),
            News::Died(error) => self.notice = Some(Notice::error(error)),
        })
    }

    /// The messages of the session, while there is one: the Logs tab shows them in place of the
    /// preview chart's.
    pub fn logs(&self) -> Option<&RunLogs> {
        self.run.as_ref().map(|run| &run.logs)
    }

    pub fn clear_logs(&mut self) {
        if let Some(run) = &mut self.run {
            run.logs.history.clear();
        }
    }

    pub fn wants_frames(&self) -> Option<Duration> {
        self.run
            .as_ref()
            .filter(|run| run.is_active())
            .map(|_| Duration::from_millis(100))
    }

    // MARK: Breakpoints from the editor

    /// A click or menu choice in the editor's gutter. Returns whether the breakpoints list should
    /// be shown, because something there is waiting to be edited.
    pub fn gutter(&mut self, event: GutterEvent) -> bool {
        let at = |line| {
            let stored = self.kept.state().breakpoint_at(line);
            stored.map(|stored| stored.spec.id)
        };
        match event {
            GutterEvent::Toggle { line } => {
                if at(line).is_some() || self.allow_line(line) {
                    self.change_breakpoints(|state| {
                        state.toggle(line);
                    });
                }
                false
            }
            GutterEvent::SetEnabled { line, enabled } => {
                let id = at(line);
                self.change_breakpoints(|state| {
                    if let Some(id) = id {
                        state.set_enabled(id, enabled);
                    }
                });
                false
            }
            GutterEvent::Edit { line } => self.edit_line(line, false),
            GutterEvent::AddLogpoint { line } => self.edit_line(line, true),
        }
    }

    /// Opens the editor of the breakpoint on `line`, adding one if there is none. Returns whether
    /// it could.
    fn edit_line(&mut self, line: usize, logpoint: bool) -> bool {
        if self.kept.state().breakpoint_at(line).is_none() {
            if !self.allow_line(line) {
                return false;
            }
            self.change_breakpoints(|state| {
                state.toggle(line);
            });
        }
        if let Some(stored) = self.kept.state().breakpoint_at(line) {
            self.ui.open_editor(stored, logpoint);
        }
        true
    }

    /// Whether a breakpoint may be set on `line`: false, with the reason in the notice, when the
    /// compiled script has no code there.
    fn allow_line(&mut self, line: usize) -> bool {
        let Some(reason) = self.lines.refusal(line) else {
            return true;
        };
        self.notice = Some(Notice::info(tr!(
            "Line {line}: {reason}",
            line = line,
            reason = reason
        )));
        false
    }

    /// Changes the breakpoints: they are saved, and a session has them from now on.
    fn change_breakpoints(&mut self, change: impl FnOnce(&mut ScriptDebugState)) {
        drop_info(&mut self.notice);
        self.kept.change(change);
        self.send_breakpoints();
    }

    fn send_breakpoints(&self) {
        if let Some(run) = &self.run {
            run.set_breakpoints(self.kept.state().specs());
        }
    }

    // MARK: Actions

    /// Applies what a panel asked for. Returns a source line to show, if any.
    pub fn apply(&mut self, action: PanelAction) -> Option<usize> {
        match action {
            PanelAction::GotoLine(line) => return Some(line),
            PanelAction::SelectFrame(frame) => return self.select_frame(frame),
            PanelAction::ToggleRow { key, reference } => self.toggle_row(key, &reference),
            PanelAction::LoadMore { reference } => {
                if let Some(run) = &mut self.run {
                    run.load_more(&reference);
                }
            }
            PanelAction::Cursor(key) => self.ui.cursor = Some(key),
            // A watch that cannot work is kept as well, so its reason shows next to it.
            PanelAction::AddWatch(text) => self.change_watches(|state| state.add_watch(&text)),
            PanelAction::EditWatch { index, text } => {
                self.change_watches(|state| state.edit_watch(index, &text));
            }
            PanelAction::RemoveWatch(index) => {
                self.change_watches(|state| state.remove_watch(index));
            }
            PanelAction::SetBreakpointEnabled { id, enabled } => {
                self.change_breakpoints(|state| state.set_enabled(id, enabled));
            }
            PanelAction::EditBreakpoint { id, edit } => {
                self.change_breakpoints(|state| state.edit(id, edit));
            }
            PanelAction::RemoveBreakpoint(id) => self.change_breakpoints(|state| {
                state.remove(id);
            }),
            PanelAction::RemoveAllBreakpoints => {
                self.change_breakpoints(ScriptDebugState::remove_all);
            }
            PanelAction::EnableAllBreakpoints(enabled) => {
                self.change_breakpoints(|state| state.enable_all(enabled));
            }
            PanelAction::BreakOnBar(text) => self.break_on_bar(&text),
            PanelAction::ClearBarBreak => self.set_bar_break(None),
            PanelAction::Evaluate(text) => self.evaluate(text.trim()),
            PanelAction::ClearConsole => self.console.clear(),
            // The host's.
            PanelAction::Command(_)
            | PanelAction::Close
            | PanelAction::PickBar
            | PanelAction::CancelPickBar => {}
        }
        None
    }

    fn select_frame(&mut self, frame: usize) -> Option<usize> {
        let run = self.run.as_mut()?;
        run.select_frame(frame);
        run.shown()?.line()
    }

    fn toggle_row(&mut self, key: String, reference: &ValueRef) {
        if self.ui.toggle_row(key)
            && let Some(run) = &mut self.run
        {
            run.load_rows(reference);
        }
    }

    /// Changes the watches with `change`, which returns whether it did.
    fn change_watches(&mut self, change: impl FnOnce(&mut ScriptDebugState) -> bool) {
        if self.kept.change(change)
            && let Some(run) = &mut self.run
        {
            run.set_watches(self.kept.state().watches.clone());
        }
    }

    fn break_on_bar(&mut self, text: &str) {
        match parse_bar_break(text) {
            Some(target) => {
                self.set_bar_break(Some(target));
                self.notice = None;
            }
            None => {
                self.notice = Some(Notice::error(
                    tr!("Enter a bar index, or a time like 2026-10-24 12:00 (UTC).").to_owned(),
                ));
            }
        }
    }

    fn set_bar_break(&mut self, target: Option<BarBreak>) {
        self.bar_break = target;
        if let Some(run) = &self.run {
            run.set_bar_break(target);
        }
    }

    fn evaluate(&mut self, input: &str) {
        if input.is_empty() {
            return;
        }
        let line = self.console.ask(input);
        let asked = self
            .run
            .as_mut()
            .is_some_and(|run| run.evaluate(line, input));
        if !asked {
            let refusal = tr!("Stop the script at a breakpoint to evaluate expressions.");
            self.console
                .answer(line, Watched::Error(refusal.to_owned()));
        }
    }

    // MARK: For the editor

    /// The breakpoint markers and the stopped line to draw, and the values for hovering.
    pub fn marks(&mut self) -> DebugMarks {
        let state = self.kept.state();
        self.lines.check(state);
        let stop = self.run.as_ref().and_then(Run::stop);
        DebugMarks {
            breakpoints: self.lines.marks(state),
            stop: stop.and_then(Shown::mark),
            values: stop.map(Shown::values).unwrap_or_default(),
        }
    }

    /// The one-based line of a stop that has arrived since this was last asked, once: the editor
    /// brings it into view.
    pub fn take_stop_to_reveal(&mut self) -> Option<usize> {
        self.run.as_mut()?.take_stop_to_reveal()
    }
}

/// Drops a notice that only informs: what it was about has passed. An error stays.
fn drop_info(notice: &mut Option<Notice>) {
    notice.take_if(|notice| !notice.error);
}

/// What the tests read of a session.
#[cfg(test)]
impl DebugPanel {
    pub fn state_of_session(&self) -> degenview_pine::debug::DebugState {
        self.run
            .as_ref()
            .map_or(degenview_pine::debug::DebugState::Idle, Run::state)
    }

    /// Whether there is a session, running or ended.
    pub fn has_session(&self) -> bool {
        self.run.is_some()
    }

    pub fn is_paused(&self) -> bool {
        self.run.as_ref().is_some_and(Run::is_paused)
    }

    /// A handle that outlives the session, to watch its thread end.
    pub fn liveness(&self) -> Option<std::sync::Weak<()>> {
        self.run.as_ref().map(Run::liveness)
    }

    pub fn paused_on_error(&self) -> bool {
        self.run.as_ref().is_some_and(Run::paused_on_error)
    }

    pub fn shown(&self) -> Option<&Shown> {
        self.run.as_ref()?.shown()
    }

    pub fn outcome(&self) -> Option<&degenview_pine::debug::Outcome> {
        self.run.as_ref()?.outcome()
    }

    /// The error that stopped the script.
    pub fn failure(&self) -> Option<&degenview_pine::Diagnostic> {
        self.run.as_ref()?.failure()
    }

    /// The call stack, innermost first.
    pub fn stack(&self) -> &[degenview_pine::debug::FrameInfo] {
        self.shown()
            .map_or(&[], |shown| shown.snapshot.stack.as_slice())
    }
}
