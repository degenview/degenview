//! The debugger as the Pine Studio drives it: one session at a time on the open script, the
//! breakpoints and watches saved for each script, and everything the panels show of a stopped
//! script.
//!
//! This is the model. It holds no egui types: `ui::pine_debug` draws it and returns
//! [`PanelAction`]s, the editor's gutter returns [`GutterEvent`]s, and the manager feeds both back
//! through [`DebugPanel::apply`]. Nothing here touches the interpreter: it sends commands to a
//! [`DebugSession`] and reads the events that come back.

mod engine;
#[cfg(test)]
pub(in crate::pine_studio) mod gallery;
pub(in crate::pine_studio) mod host;
pub mod marks;
mod model;
#[cfg(test)]
pub(in crate::pine_studio) mod mql_studio_tests;
pub(in crate::pine_studio) mod panel;
pub mod state;
#[cfg(test)]
pub(in crate::pine_studio) mod studio_tests;

pub use engine::{DebugEvent, ScriptDebugSession};
pub use model::{
    BarContext, BreakpointState, BreakpointStatus, DebugCommand, DebugState, FrameInfo, FrameKind,
    Group, HitRule, LineResolution, Outcome, PAGE_LIMIT, PausedSnapshot, ScriptMap, StopReason,
    ValueRef, Variable, VariableGroup, WatchRow, Watched, timeframe_label,
};

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use crate::i18n::tr;
use crate::model::pine::script::ScriptLanguage;
use crate::store::SharedStore;
use degenview_market_core::{Kline, Timeframe};
use degenview_pine::Diagnostic;
use degenview_pine::compiler::program::{ChartTheme, InputValue, SymbolInfo};
use degenview_pine::debug::BarBreak;
use degenview_pine::logs::LogHistory;

use marks::{BreakpointMark, DebugMarks, GutterEvent, MarkKind, StopMark};
use state::{DebugStates, KEY, ScriptDebugState, StoredBreakpoint};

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
    /// The language of the script that will run.
    pub language: ScriptLanguage,
}

/// Extra context an MQL5 debugging session needs to resolve includes and saved custom indicators.
#[derive(Clone, Default)]
pub struct MqlSessionSetup {
    pub scripts_dir: Option<std::path::PathBuf>,
    pub custom_sources: HashMap<String, String>,
    pub custom_files: HashMap<String, String>,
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

/// One line of the debug console.
#[derive(Clone, Debug, PartialEq)]
pub struct ConsoleLine {
    pub input: String,
    pub result: Option<Watched>,
}

/// A change to a breakpoint made in its editor.
#[derive(Clone, Debug, PartialEq)]
pub enum BreakpointEdit {
    Condition(String),
    Hit(HitRule),
    LogMessage(Option<String>),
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

/// Which hit rule the breakpoint editor is composing.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum HitKind {
    #[default]
    Always,
    Equals,
    EveryNth,
    GreaterThan,
}

impl HitKind {
    pub const ALL: [Self; 4] = [
        Self::Always,
        Self::Equals,
        Self::EveryNth,
        Self::GreaterThan,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Always => tr!("Every time"),
            Self::Equals => tr!("On the hit number"),
            Self::EveryNth => tr!("Every nth hit"),
            Self::GreaterThan => tr!("After the nth hit"),
        }
    }

    pub fn of(rule: HitRule) -> (Self, u64) {
        match rule {
            HitRule::Always => (Self::Always, 1),
            HitRule::Equals(n) => (Self::Equals, n),
            HitRule::EveryNth(n) => (Self::EveryNth, n),
            HitRule::GreaterThan(n) => (Self::GreaterThan, n),
        }
    }

    pub fn rule(self, n: u64) -> HitRule {
        match self {
            Self::Always => HitRule::Always,
            Self::Equals => HitRule::Equals(n),
            Self::EveryNth => HitRule::EveryNth(n),
            Self::GreaterThan => HitRule::GreaterThan(n),
        }
    }
}

/// The breakpoint being edited in its popover.
#[derive(Clone, Debug, PartialEq)]
pub struct BreakpointEditor {
    pub id: u64,
    pub condition: String,
    pub hit: HitKind,
    pub count: String,
    pub is_logpoint: bool,
    pub message: String,
}

/// The panel's own state: text being typed, what is open, a popover. Nothing here is the debugger's.
#[derive(Default)]
pub struct PanelUi {
    pub filter: String,
    pub watch_input: String,
    pub editing_watch: Option<(usize, String)>,
    pub console_input: String,
    pub bar_input: String,
    /// The variables row the keyboard is on, by its path of names.
    pub cursor: Option<String>,
    /// The index of the variables line the keyboard just moved to, until it is brought into view.
    pub reveal: Option<usize>,
    /// A scroll offset to apply to the variables list next frame, to bring the cursor into view.
    pub scroll_to: Option<f32>,
    /// The height the variables list scrolls over, as the scroll area measured it last frame.
    pub list_extent: f32,
    pub editor: Option<BreakpointEditor>,
}

impl PanelUi {
    /// Opens the editor for a breakpoint, or closes it if it is the one open.
    pub fn toggle_editor(&mut self, stored: &StoredBreakpoint) {
        if self
            .editor
            .as_ref()
            .is_some_and(|editor| editor.id == stored.spec.id)
        {
            self.editor = None;
        } else {
            self.open_editor(stored, false);
        }
    }

    /// Opens the editor for a breakpoint; `logpoint` starts it as one that logs a message.
    pub fn open_editor(&mut self, stored: &StoredBreakpoint, logpoint: bool) {
        let (hit, count) = HitKind::of(stored.spec.hit);
        self.editor = Some(BreakpointEditor {
            id: stored.spec.id,
            condition: stored.spec.condition.clone().unwrap_or_default(),
            hit,
            count: count.to_string(),
            is_logpoint: logpoint || stored.spec.log_message.is_some(),
            message: stored.spec.log_message.clone().unwrap_or_default(),
        });
    }
}

/// What a request in flight is for.
#[derive(Debug)]
enum Pending {
    Variables,
    Watches,
    Expand { reference: ValueRef },
    Console { index: usize },
}

/// Rows loaded under one expandable value.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Loaded {
    pub total: usize,
    pub items: Vec<Variable>,
    pub error: Option<String>,
}

/// What the panels show of the script while it is stopped.
pub struct Shown {
    pub snapshot: Box<PausedSnapshot>,
    /// The frame whose variables and watches are shown.
    pub frame: usize,
    pub variables: Vec<VariableGroup>,
    pub watches: Vec<WatchRow>,
    pub loaded: HashMap<ValueRef, Loaded>,
    /// Rows that are open, by path.
    pub open: HashSet<String>,
    requested: HashSet<ValueRef>,
}

pub struct DebugPanel {
    shared: SharedStore,
    states: DebugStates,
    script_id: Option<String>,
    pub state: ScriptDebugState,
    saved: ScriptDebugState,
    session: Option<ScriptDebugSession>,
    /// The text the session was started from.
    started_from: String,
    pub shown: Option<Shown>,
    pub outcome: Option<Outcome>,
    pub notice: Option<Notice>,
    pub logs: LogHistory,
    /// Changes each time a run starts, so the Logs view discards what it kept of the last.
    pub log_epoch: u64,
    pub hits: Vec<(u64, u64)>,
    pub label: String,
    pub language: ScriptLanguage,
    pub bar_break: Option<String>,
    /// The preview chart is waiting for a click on a candle (set by the host each frame).
    pub picking_bar: bool,
    /// The open times of the preview chart's bars, oldest first: the stops the pickers offer.
    pub bar_times: Vec<i64>,
    /// `bar_times` cut into UTC days, and the days' names, for the date picker.
    pub bar_days: Vec<BarDay>,
    pub day_labels: Vec<String>,
    /// Which bars `bar_times` was made from, so it is made again only when they change.
    pub bars_key: Option<(usize, i64, i64)>,
    pub console: Vec<ConsoleLine>,
    /// Rows of the variables tree that stay open across stops.
    open_rows: HashSet<String>,
    pending: HashMap<u64, Pending>,
    /// A stop has arrived that the editor has not been told to bring into view.
    reveal_stop: bool,
    map: Option<Arc<ScriptMap>>,
    /// Counts the maps set, so the statuses are recomputed when there is a new one.
    map_serial: u64,
    /// The text the breakpoints' lines are those of.
    text: Option<String>,
    statuses: Vec<BreakpointStatus>,
    statuses_key: Option<(u64, u64)>,
    pub ui: PanelUi,
}

fn now_epoch() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static EPOCH: AtomicU64 = AtomicU64::new(1 << 40);
    EPOCH.fetch_add(1, Ordering::Relaxed)
}

/// The bars of one UTC day: `first..end` in `DebugPanel::bar_times`.
#[derive(Clone, Debug, PartialEq)]
pub struct BarDay {
    pub first: usize,
    pub end: usize,
}

impl DebugPanel {
    /// Takes the open times of the bars the preview chart shows.
    pub fn set_bars(&mut self, times: Vec<i64>, key: Option<(usize, i64, i64)>) {
        const DAY_MS: i64 = 86_400_000;
        self.bar_days.clear();
        self.day_labels.clear();
        for (index, time) in times.iter().enumerate() {
            let day = time.div_euclid(DAY_MS);
            match self.bar_days.last_mut() {
                Some(last) if times[last.first].div_euclid(DAY_MS) == day => last.end = index + 1,
                _ => {
                    self.bar_days.push(BarDay {
                        first: index,
                        end: index + 1,
                    });
                    self.day_labels
                        .push(panel::bar_time_text(*time)[..10].to_owned());
                }
            }
        }
        self.bar_times = times;
        self.bars_key = key;
    }

    pub fn load(shared: &SharedStore) -> Self {
        let states = shared
            .lock()
            .ok()
            .and_then(|store| store.setting::<DebugStates>(KEY))
            .unwrap_or_default();
        Self {
            shared: shared.clone(),
            states,
            script_id: None,
            state: ScriptDebugState::default(),
            saved: ScriptDebugState::default(),
            session: None,
            started_from: String::new(),
            shown: None,
            outcome: None,
            notice: None,
            logs: LogHistory::default(),
            log_epoch: now_epoch(),
            hits: Vec::new(),
            label: String::new(),
            language: ScriptLanguage::Pine,
            bar_break: None,
            picking_bar: false,
            bar_times: Vec::new(),
            bar_days: Vec::new(),
            day_labels: Vec::new(),
            bars_key: None,
            console: Vec::new(),
            open_rows: HashSet::new(),
            pending: HashMap::new(),
            reveal_stop: false,
            map: None,
            map_serial: 0,
            text: None,
            statuses: Vec::new(),
            statuses_key: None,
            ui: PanelUi::default(),
        }
    }

    // MARK: Scripts

    /// Another script is open: its breakpoints and watches replace these, and a session on the
    /// old one ends.
    pub fn script_changed(&mut self, id: &str) {
        if self.script_id.as_deref() == Some(id) {
            return;
        }
        self.save();
        self.end_session();
        self.script_id = Some(id.to_owned());
        self.state = self.states.get(id);
        self.saved = self.state.clone();
        self.map = None;
        self.text = None;
        self.statuses_key = None;
        self.notice = None;
        self.console.clear();
        self.bar_break = None;
        self.open_rows.clear();
        // Filters, inputs and an open breakpoint editor belong to the script just closed.
        self.ui = PanelUi::default();
    }

    /// Records the open script's language, for expression validation and language capabilities.
    pub fn set_language(&mut self, language: ScriptLanguage) {
        self.language = language;
    }

    pub fn script_deleted(&mut self, id: &str) {
        self.states.forget(id);
        self.write_states();
        if self.script_id.as_deref() == Some(id) {
            self.end_session();
            self.script_id = None;
            self.state = ScriptDebugState::default();
            self.saved = ScriptDebugState::default();
        }
    }

    fn write_states(&self) {
        if let Ok(store) = self.shared.lock() {
            let _ = store.set_setting(KEY, &self.states);
        }
    }

    /// Writes this script's breakpoints and watches if they changed.
    pub fn save(&mut self) {
        let Some(id) = self.script_id.clone() else {
            return;
        };
        if self.state != self.saved {
            self.states.set(&id, self.state.clone());
            self.write_states();
            self.saved = self.state.clone();
        }
    }

    /// The text changed from `old` to `new`: breakpoints follow their lines.
    pub fn follow_edit(&mut self, old: &str, new: &str) {
        self.state.follow_edit(old, new);
        self.sync_session_breakpoints();
    }

    // MARK: Compile map

    /// Keeps the statement map of the editor's text, which says which lines a breakpoint can stop
    /// at. A text that does not compile has none; the last good one stays until the next does.
    pub fn set_map(&mut self, map: Option<ScriptMap>) {
        if let Some(map) = map {
            self.map = Some(Arc::new(map));
            self.map_serial += 1;
            self.statuses_key = None;
        }
    }

    /// The editor's text this frame: breakpoints follow the lines it moves.
    pub fn observe_text(&mut self, text: &str) {
        match &self.text {
            Some(previous) if previous == text => {}
            Some(previous) => {
                let previous = previous.clone();
                self.follow_edit(&previous, text);
                self.save();
                self.text = Some(text.to_owned());
            }
            None => self.text = Some(text.to_owned()),
        }
    }

    pub fn map(&self) -> Option<&Arc<ScriptMap>> {
        self.map.as_ref()
    }

    /// What became of each breakpoint against the current text. Recomputed when either changes.
    pub fn statuses(&mut self) -> &[BreakpointStatus] {
        let key = (self.map_serial, self.revision());
        if self.statuses_key != Some(key) {
            self.statuses = match &self.map {
                Some(map) => map.compile_breakpoints(&self.state.specs()).1,
                None => Vec::new(),
            };
            self.statuses_key = Some(key);
        }
        &self.statuses
    }

    fn revision(&self) -> u64 {
        // The breakpoints' content, cheaply: any edit changes the serialised length or order.
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for stored in &self.state.breakpoints {
            for part in [
                stored.spec.id,
                stored.spec.line as u64,
                u64::from(stored.spec.enabled),
                stored
                    .spec
                    .condition
                    .as_ref()
                    .map_or(0, |c| c.len() as u64 + 1),
                stored
                    .spec
                    .log_message
                    .as_ref()
                    .map_or(0, |m| m.len() as u64 + 1),
                match stored.spec.hit {
                    HitRule::Always => 0,
                    HitRule::Equals(n) => 1 + (n << 3),
                    HitRule::EveryNth(n) => 2 + (n << 3),
                    HitRule::GreaterThan(n) => 3 + (n << 3),
                },
            ] {
                hash ^= part;
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        hash
    }

    // MARK: Session

    pub fn state_of_session(&self) -> DebugState {
        self.session
            .as_ref()
            .map_or(DebugState::Idle, ScriptDebugSession::state)
    }

    pub fn has_session(&self) -> bool {
        self.session.is_some()
    }

    /// A handle that outlives the session, to watch its thread end.
    #[cfg(test)]
    pub fn liveness(&self) -> Option<std::sync::Weak<()>> {
        self.session.as_ref().and_then(ScriptDebugSession::liveness)
    }

    pub fn is_paused(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(ScriptDebugSession::is_paused)
    }

    #[cfg(test)]
    pub fn paused_on_error(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(ScriptDebugSession::paused_on_error)
    }

    /// The script was edited after the session started: it is still running the old text.
    pub fn is_out_of_date(&self, current: &str) -> bool {
        self.session
            .as_ref()
            .is_some_and(|session| session.state().is_active() && !session.is_for_source(current))
            || (self.session.is_some() && self.started_from != current && self.outcome.is_none())
    }

    /// Whether the toolbar should offer `command`: the session accepts it, or there is none and it
    /// would start one.
    pub fn allows(&self, command: DebugCommand) -> bool {
        match &self.session {
            Some(session) if session.state().is_active() => session.allows(command),
            _ => {
                matches!(
                    command,
                    DebugCommand::Continue | DebugCommand::StepInto | DebugCommand::StepOver
                ) || (command == DebugCommand::Restart && self.session.is_some())
            }
        }
    }

    /// True when `Continue` would start a new run rather than resume one.
    pub fn would_start(&self) -> bool {
        self.session
            .as_ref()
            .is_none_or(|session| !session.state().is_active())
    }

    pub fn start(
        &mut self,
        source: &str,
        feed: DebugFeed,
        mode: StartMode,
        libraries: Box<dyn degenview_pine::compiler::LibraryResolver + Send>,
        setup: Option<MqlSessionSetup>,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) {
        self.end_session();
        self.notice = None;
        self.outcome = None;
        let language = feed.language;
        self.language = language;
        let started = match language {
            ScriptLanguage::Pine => {
                let mut config = degenview_pine::debug::DebugConfig::new(
                    source,
                    feed.symbol,
                    feed.bars,
                    feed.now_ms,
                );
                config.inputs = feed.inputs;
                config.theme = Some(feed.theme);
                config.timeframe = feed.timeframe;
                config.libraries = libraries;
                config.security_data = Some(Box::new(
                    crate::host::pine::KlineSecurityDataProvider::default(),
                ));
                config.breakpoints = self.state.specs().iter().map(model::pine_spec).collect();
                config.watches = self.state.watches.clone();
                config.stop_on_entry = mode == StartMode::Entry;
                config.bar_break = self.bar_break.as_deref().and_then(parse_bar_break);
                ScriptDebugSession::start_pine(config, wake)
            }
            ScriptLanguage::Mql5 => {
                let setup = setup.unwrap_or_default();
                let resolver = |path: &str, _including: &str| -> Option<String> {
                    let name = path
                        .rsplit(['/', '\\'])
                        .next()
                        .filter(|name| !name.is_empty())?;
                    setup
                        .scripts_dir
                        .as_ref()
                        .and_then(|dir| std::fs::read_to_string(dir.join(name)).ok())
                };
                let options = degenview_mql::ParseOptions {
                    files: &resolver,
                    root_name: "indicator.mq5",
                    ..degenview_mql::ParseOptions::default()
                };
                let parsed = degenview_mql::parse(source, &options);
                let checked = parsed.check();
                let first_error = parsed
                    .diagnostics
                    .iter()
                    .chain(checked.diagnostics.iter())
                    .find(|diagnostic| diagnostic.is_error())
                    .cloned();
                if let Some(error) = first_error {
                    let mapped = crate::host::mql::compile::map_diagnostic(
                        &error,
                        &parsed.source_map,
                        source,
                    );
                    self.notice = Some(Notice {
                        text: mapped.message,
                        error: true,
                    });
                    return;
                }
                let lowered = degenview_mql::lower(checked.program);
                let metadata = lowered.indicator.clone();
                let host = crate::host::mql::build_session_host(
                    &feed.bars,
                    source,
                    &feed.symbol,
                    feed.timeframe,
                    feed.now_ms,
                    &feed.inputs,
                    setup.custom_sources,
                    setup.custom_files,
                );
                let mut config = degenview_mql::debug::DebugConfig::new(
                    source,
                    lowered,
                    parsed.source_map,
                    host,
                );
                config.inputs = crate::host::mql::debug_inputs(&metadata, &feed.inputs);
                config.breakpoints = self.state.specs().iter().map(model::mql_spec).collect();
                config.watches = self.state.watches.clone();
                config.stop_on_entry = mode == StartMode::Entry;
                ScriptDebugSession::start_mql(config, feed.now_ms, &feed.bars, wake)
            }
        };
        match started {
            Ok(session) => {
                self.session = Some(session);
                self.started_from = source.to_owned();
                self.label = feed.label;
                self.logs = LogHistory::default();
                self.log_epoch = now_epoch();
                self.hits.clear();
            }
            Err(error) => {
                self.notice = Some(Notice {
                    text: error,
                    error: true,
                });
            }
        }
    }

    /// Ends the session and forgets what it showed. Its breakpoints and watches stay.
    pub fn end_session(&mut self) {
        self.session = None;
        self.shown = None;
        self.pending.clear();
        self.reveal_stop = false;
    }

    /// Applies the toolbar's commands. `Restart` is the manager's, because it needs a fresh feed.
    pub fn command(&mut self, command: DebugCommand) -> bool {
        let Some(session) = self.session.as_mut() else {
            return false;
        };
        let accepted = session.command(command);
        let resuming = matches!(
            command,
            DebugCommand::Continue
                | DebugCommand::StepInto
                | DebugCommand::StepOver
                | DebugCommand::StepOut
                | DebugCommand::StepBar
        );
        if accepted && resuming {
            self.pending.clear();
            if let Some(shown) = self.shown.as_mut() {
                // The panels keep showing the last stop, dimmed, until the next one arrives.
                shown.requested.clear();
            }
        }
        accepted
    }

    /// Reads what the session has said. Returns whether anything changed.
    pub fn poll(&mut self) -> bool {
        let Some(session) = self.session.as_mut() else {
            return false;
        };
        let events = session.poll();
        let changed = !events.is_empty();
        for event in events {
            self.receive(event);
        }
        changed
    }

    fn receive(&mut self, event: DebugEvent) {
        match event {
            DebugEvent::Started => {}
            DebugEvent::Paused(snapshot) => {
                self.reveal_stop = true;
                self.hits.clone_from(&snapshot.hits);
                self.pending.clear();
                if let Some(notice) = &snapshot.stop.notice {
                    self.notice = Some(Notice {
                        text: notice.clone(),
                        error: false,
                    });
                } else if self.notice.as_ref().is_some_and(|n| !n.error) {
                    self.notice = None;
                }
                let frame = snapshot.frame;
                self.shown = Some(Shown {
                    variables: snapshot.variables.clone(),
                    watches: snapshot.watches.clone(),
                    frame,
                    snapshot,
                    loaded: HashMap::new(),
                    open: self.open_rows.clone(),
                    requested: HashSet::new(),
                });
            }
            DebugEvent::Variables {
                token,
                frame,
                groups,
            } => {
                if let Some(Pending::Variables) = self.pending.remove(&token)
                    && let Some(shown) = self.shown.as_mut()
                    && shown.frame == frame
                {
                    shown.variables = groups;
                }
            }
            DebugEvent::Watches { token, frame, rows } => {
                if let Some(Pending::Watches) = self.pending.remove(&token)
                    && let Some(shown) = self.shown.as_mut()
                    && shown.frame == frame
                {
                    shown.watches = rows;
                }
            }
            DebugEvent::Expanded { token, result } => {
                if let Some(Pending::Expand { reference }) = self.pending.remove(&token)
                    && let Some(shown) = self.shown.as_mut()
                {
                    let entry = shown.loaded.entry(reference.clone()).or_default();
                    match result {
                        Ok(page) => {
                            entry.total = page.total;
                            entry.error = None;
                            entry.items.extend(page.items);
                        }
                        Err(error) => entry.error = Some(error.to_string()),
                    }
                    shown.requested.remove(&reference);
                }
            }
            DebugEvent::Evaluated { token, result } => {
                if let Some(Pending::Console { index }) = self.pending.remove(&token)
                    && let Some(line) = self.console.get_mut(index)
                {
                    line.result = Some(result);
                }
            }
            DebugEvent::Stale { token } => {
                self.pending.remove(&token);
            }
            DebugEvent::Logs(batch) => self.logs.apply(batch),
            DebugEvent::Finished { outcome, hits } => {
                self.hits = hits;
                if let Outcome::Failed(error) = &outcome
                    && self.shown.is_none()
                {
                    self.notice = Some(Notice {
                        text: error.message.clone(),
                        error: true,
                    });
                }
                self.outcome = Some(outcome);
            }
        }
    }

    /// Whether the Logs tab should show this panel's run rather than the preview chart's.
    pub fn has_logs(&self) -> bool {
        self.session.is_some()
    }

    pub fn wants_frames(&self) -> Option<Duration> {
        self.session
            .as_ref()
            .filter(|s| s.state().is_active())
            .map(|_| Duration::from_millis(100))
    }

    // MARK: Breakpoints from the editor

    /// A click or menu choice in the editor's gutter. Returns whether the breakpoints list should
    /// be shown, because something there is waiting to be edited.
    pub fn gutter(&mut self, event: GutterEvent) -> bool {
        match event {
            GutterEvent::Toggle { line } => {
                if self.state.breakpoint_at(line).is_none() && !self.allow_line(line) {
                    return false;
                }
                self.state.toggle(line);
                self.after_breakpoints_changed();
                false
            }
            GutterEvent::SetEnabled { line, enabled } => {
                if let Some(id) = self.state.breakpoint_at(line).map(|b| b.spec.id)
                    && let Some(stored) = self.state.breakpoint_mut(id)
                {
                    stored.spec.enabled = enabled;
                }
                self.after_breakpoints_changed();
                false
            }
            GutterEvent::Edit { line } | GutterEvent::AddLogpoint { line } => {
                let logpoint = matches!(event, GutterEvent::AddLogpoint { .. });
                if self.state.breakpoint_at(line).is_none() {
                    if !self.allow_line(line) {
                        return false;
                    }
                    self.state.toggle(line);
                    self.after_breakpoints_changed();
                }
                if let Some(stored) = self.state.breakpoint_at(line).cloned() {
                    self.ui.open_editor(&stored, logpoint);
                }
                true
            }
        }
    }

    /// Whether a breakpoint may be set on `line`: false, with the reason in the notice, when the
    /// compiled script has no code there.
    fn allow_line(&mut self, line: usize) -> bool {
        if let Some(map) = &self.map
            && let LineResolution::NotExecutable(reason) = map.resolve_line(line)
        {
            self.notice = Some(Notice {
                text: tr!(
                    "Line {line}: {reason}",
                    line = line,
                    reason = reason.describe()
                ),
                error: false,
            });
            return false;
        }
        true
    }

    fn after_breakpoints_changed(&mut self) {
        self.notice = self.notice.take().filter(|n| n.error);
        self.save();
        self.sync_session_breakpoints();
    }

    fn sync_session_breakpoints(&self) {
        if let Some(session) = &self.session {
            session.set_breakpoints(self.state.specs());
        }
    }

    // MARK: Actions

    /// Applies what a panel asked for. Returns a source line to show, if any.
    pub fn apply(&mut self, action: PanelAction) -> Option<usize> {
        match action {
            PanelAction::Command(_)
            | PanelAction::Close
            | PanelAction::PickBar
            | PanelAction::CancelPickBar => None,
            PanelAction::SelectFrame(frame) => {
                self.select_frame(frame);
                self.shown
                    .as_ref()
                    .and_then(|shown| shown.snapshot.stack.iter().find(|f| f.index == frame))
                    .and_then(|f| f.location.map(|l| l.line))
            }
            PanelAction::ToggleRow { key, reference } => {
                let opening = self.open_rows.insert(key.clone());
                if !opening {
                    self.open_rows.remove(&key);
                }
                if let Some(shown) = self.shown.as_mut() {
                    if opening {
                        shown.open.insert(key);
                    } else {
                        shown.open.remove(&key);
                    }
                }
                if opening {
                    self.request_rows(&reference, 0);
                }
                None
            }
            PanelAction::Cursor(key) => {
                self.ui.cursor = Some(key);
                None
            }
            PanelAction::LoadMore { reference } => {
                let loaded = self
                    .shown
                    .as_ref()
                    .and_then(|shown| shown.loaded.get(&reference))
                    .map_or(0, |loaded| loaded.items.len());
                self.request_rows(&reference, loaded);
                None
            }
            PanelAction::AddWatch(text) => {
                // A watch that cannot work is still kept, so its reason shows next to it.
                if self.state.add_watch(&text) {
                    self.watches_changed();
                }
                None
            }
            PanelAction::EditWatch { index, text } => {
                if self.state.edit_watch(index, &text) {
                    self.watches_changed();
                }
                None
            }
            PanelAction::RemoveWatch(index) => {
                if self.state.remove_watch(index) {
                    self.watches_changed();
                }
                None
            }
            PanelAction::SetBreakpointEnabled { id, enabled } => {
                if let Some(stored) = self.state.breakpoint_mut(id) {
                    stored.spec.enabled = enabled;
                }
                self.after_breakpoints_changed();
                None
            }
            PanelAction::EditBreakpoint { id, edit } => {
                if let Some(stored) = self.state.breakpoint_mut(id) {
                    match edit {
                        BreakpointEdit::Condition(text) => {
                            stored.spec.condition = Some(text).filter(|t| !t.trim().is_empty());
                        }
                        BreakpointEdit::Hit(rule) => stored.spec.hit = rule,
                        BreakpointEdit::LogMessage(message) => {
                            stored.spec.log_message = message.filter(|m| !m.is_empty());
                        }
                    }
                }
                self.after_breakpoints_changed();
                None
            }
            PanelAction::RemoveBreakpoint(id) => {
                self.state.remove(id);
                self.after_breakpoints_changed();
                None
            }
            PanelAction::RemoveAllBreakpoints => {
                self.state.remove_all();
                self.after_breakpoints_changed();
                None
            }
            PanelAction::EnableAllBreakpoints(enabled) => {
                self.state.enable_all(enabled);
                self.after_breakpoints_changed();
                None
            }
            PanelAction::GotoLine(line) => Some(line),
            PanelAction::BreakOnBar(text) => {
                match parse_bar_break(&text) {
                    Some(target) => {
                        self.bar_break = Some(text.trim().to_owned());
                        if let Some(session) = &self.session {
                            session.set_bar_break(Some(target));
                        }
                        self.notice = None;
                    }
                    None => {
                        self.notice = Some(Notice {
                            text: tr!("Enter a bar index, or a time like 2026-10-24 12:00 (UTC).")
                                .to_owned(),
                            error: true,
                        });
                    }
                }
                None
            }
            PanelAction::ClearBarBreak => {
                self.bar_break = None;
                if let Some(session) = &self.session {
                    session.set_bar_break(None);
                }
                None
            }
            PanelAction::Evaluate(text) => {
                self.evaluate(text);
                None
            }
            PanelAction::ClearConsole => {
                self.console.clear();
                None
            }
        }
    }

    fn watches_changed(&mut self) {
        self.save();
        if let Some(session) = &self.session {
            session.set_watches(self.state.watches.clone());
        }
        // The rows shown are the old list; ask for them again.
        let frame = self.shown.as_ref().map(|shown| shown.frame);
        if let (Some(frame), Some(session)) = (frame, self.session.as_mut())
            && session.is_paused()
            && let Some(token) = session.request_watches(frame)
        {
            self.pending.insert(token, Pending::Watches);
        }
    }

    fn select_frame(&mut self, frame: usize) {
        let Some(shown) = self.shown.as_mut() else {
            return;
        };
        if shown.frame == frame {
            return;
        }
        shown.frame = frame;
        shown.loaded.clear();
        shown.requested.clear();
        let Some(session) = self.session.as_mut() else {
            return;
        };
        if let Some(token) = session.request_variables(frame) {
            self.pending.insert(token, Pending::Variables);
        }
        if let Some(token) = session.request_watches(frame) {
            self.pending.insert(token, Pending::Watches);
        }
    }

    fn request_rows(&mut self, reference: &ValueRef, start: usize) {
        let (Some(shown), Some(session)) = (self.shown.as_mut(), self.session.as_mut()) else {
            return;
        };
        if shown.requested.contains(reference) {
            return;
        }
        if start == 0 && shown.loaded.contains_key(reference) {
            return;
        }
        if let Some(token) = session.request_expand(reference.clone(), start, PAGE_LIMIT) {
            shown.requested.insert(reference.clone());
            self.pending.insert(
                token,
                Pending::Expand {
                    reference: reference.clone(),
                },
            );
        }
    }

    fn evaluate(&mut self, text: String) {
        let text = text.trim().to_owned();
        if text.is_empty() {
            return;
        }
        let index = self.console.len();
        self.console.push(ConsoleLine {
            input: text.clone(),
            result: None,
        });
        if self.console.len() > 200 {
            self.console.remove(0);
        }
        let index = index.min(self.console.len() - 1);
        let frame = self.shown.as_ref().map(|shown| shown.frame);
        let requested = match (frame, self.session.as_mut()) {
            (Some(frame), Some(session)) => session.request_evaluate(frame, text),
            _ => None,
        };
        match requested {
            Some(token) => {
                self.pending.insert(token, Pending::Console { index });
            }
            None => {
                self.console[index].result = Some(Watched::Error(
                    tr!("Stop the script at a breakpoint to evaluate expressions.").to_owned(),
                ));
            }
        }
    }

    // MARK: For the editor

    /// The breakpoint markers and the stopped line to draw, and the values for hovering.
    pub fn marks(&mut self) -> DebugMarks {
        let resolved = self.map.is_some();
        let statuses: HashMap<u64, bool> = self
            .statuses()
            .iter()
            .map(|status| {
                (
                    status.id,
                    matches!(status.state, BreakpointState::Verified { .. }),
                )
            })
            .collect();
        let breakpoints = self
            .state
            .breakpoints
            .iter()
            .filter(|stored| !stored.unresolved)
            .map(|stored| BreakpointMark {
                line: stored.spec.line,
                kind: if stored.spec.log_message.is_some() {
                    MarkKind::Logpoint
                } else if stored.spec.condition.is_some() || stored.spec.hit != HitRule::Always {
                    MarkKind::Conditional
                } else {
                    MarkKind::Line
                },
                enabled: stored.spec.enabled,
                unverified: !resolved || !statuses.get(&stored.spec.id).copied().unwrap_or(false),
            })
            .collect();
        let mut marks = DebugMarks {
            breakpoints,
            ..DebugMarks::default()
        };
        if let Some(shown) = &self.shown
            && self.is_paused()
        {
            let innermost = shown.snapshot.stack.first().map(|f| f.index);
            let line = shown
                .snapshot
                .stack
                .iter()
                .find(|frame| frame.index == shown.frame)
                .and_then(|frame| frame.location.map(|l| l.line));
            if let Some(line) = line {
                marks.stop = Some(StopMark {
                    line,
                    innermost: innermost == Some(shown.frame),
                    error: matches!(shown.snapshot.stop.reason, StopReason::Exception(_)),
                });
            }
            for group in &shown.variables {
                for variable in &group.variables {
                    if variable.assigned {
                        marks.values.insert(
                            variable.name.clone(),
                            (variable.value.clone(), variable.type_name.clone()),
                        );
                    }
                }
            }
        }
        marks
    }

    /// The one-based line of a stop that has arrived since this was last asked, once: the editor
    /// brings it into view.
    pub fn take_stop_to_reveal(&mut self) -> Option<usize> {
        if !std::mem::take(&mut self.reveal_stop) {
            return None;
        }
        let shown = self.shown.as_ref()?;
        shown
            .snapshot
            .stack
            .iter()
            .find(|frame| frame.index == shown.frame)
            .and_then(|frame| frame.location.map(|location| location.line))
    }

    /// Checks an expression for the current language, as the breakpoint editor does.
    pub fn parse_expression(&self, text: &str) -> Result<(), String> {
        match self.language {
            ScriptLanguage::Pine => degenview_pine::debug::parse_expression(text)
                .map(|_| ())
                .map_err(|error| error.message),
            ScriptLanguage::Mql5 => degenview_mql::debug::parse_expression(text)
                .map(|_| ())
                .map_err(|error| error.message),
        }
    }

    /// Checks a logpoint message template for the current language.
    pub fn parse_template(&self, text: &str) -> Result<(), String> {
        match self.language {
            ScriptLanguage::Pine => {
                // Pine templates are compiled by the Pine breakpoint compiler; parse the message
                // through a probe breakpoint so the same rules apply.
                let source = "//@version=6\nindicator(\"t\")\nplot(close)\n";
                let program = degenview_pine::compiler::compile(
                    source,
                    degenview_pine::syntax::token::Limits::default(),
                    &crate::store::scripts::registry::LibraryRegistry,
                );
                let map = degenview_pine::debug::SourceMap::build(&program.statements);
                let spec = degenview_pine::debug::BreakpointSpec {
                    log_message: Some(text.to_owned()),
                    ..degenview_pine::debug::BreakpointSpec::line(1, 3)
                };
                let (_, statuses) = degenview_pine::debug::compile_breakpoints(&[spec], &map);
                match statuses.first().map(|status| &status.state) {
                    Some(degenview_pine::debug::BreakpointState::Invalid(reason)) => {
                        Err(reason.clone())
                    }
                    _ => Ok(()),
                }
            }
            ScriptLanguage::Mql5 => degenview_mql::debug::Template::parse(text).map(|_| ()),
        }
    }

    /// Whether the current language has the Pine bar-stop and step-bar controls.
    pub fn has_bar_controls(&self) -> bool {
        self.language == ScriptLanguage::Pine
    }

    /// The call stack, innermost first, when stopped.
    pub fn stack(&self) -> &[FrameInfo] {
        self.shown
            .as_ref()
            .map_or(&[], |shown| shown.snapshot.stack.as_slice())
    }

    pub fn bar(&self) -> Option<&BarContext> {
        self.shown
            .as_ref()
            .and_then(|shown| shown.snapshot.bar.as_ref())
    }

    /// An error that stopped the script.
    pub fn failure(&self) -> Option<&Diagnostic> {
        match (&self.shown, &self.outcome) {
            (Some(shown), _) => match &shown.snapshot.stop.reason {
                StopReason::Exception(error) => Some(error),
                _ => None,
            },
            (None, Some(Outcome::Failed(error))) => Some(error),
            _ => None,
        }
    }
}

impl Drop for DebugPanel {
    fn drop(&mut self) {
        self.save();
    }
}

/// A bar index (`500`), or a UTC time (`2026-10-24 12:00`, `2026-10-24T12:00`, `2026-10-24`).
pub fn parse_bar_break(text: &str) -> Option<BarBreak> {
    let text = text.trim();
    if let Ok(index) = text.parse::<i64>() {
        return (index >= 0).then_some(BarBreak::Index(index));
    }
    let (date, time) = match text.split_once([' ', 'T']) {
        Some((date, time)) => (date, time.trim_end_matches('Z')),
        None => (text, "00:00"),
    };
    let mut parts = date.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut clock = time.split(':');
    let hour: i64 = clock.next()?.parse().ok()?;
    let minute: i64 = clock.next().map_or(Some(0), |m| m.parse().ok())?;
    let second: i64 = clock.next().map_or(Some(0), |s| s.parse().ok())?;
    if !(0..24).contains(&hour) || !(0..60).contains(&minute) || !(0..60).contains(&second) {
        return None;
    }
    // Days since 1970-01-01 (Howard Hinnant's civil-from-days, inverted).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let year_of_era = y - era * 400;
    let month_index = (month + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    Some(BarBreak::Time(
        (days * 86_400 + hour * 3_600 + minute * 60 + second) * 1_000,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bar_break_is_an_index_or_a_utc_time() {
        assert_eq!(parse_bar_break("500"), Some(BarBreak::Index(500)));
        assert_eq!(parse_bar_break(" 0 "), Some(BarBreak::Index(0)));
        assert_eq!(parse_bar_break("-3"), None);
        assert_eq!(
            parse_bar_break("1970-01-02 00:00"),
            Some(BarBreak::Time(86_400_000))
        );
        assert_eq!(
            parse_bar_break("2026-10-24 12:00"),
            Some(BarBreak::Time(1_792_843_200_000))
        );
        assert_eq!(
            parse_bar_break("2026-10-24T12:00:30Z"),
            Some(BarBreak::Time(1_792_843_230_000))
        );
        assert_eq!(
            parse_bar_break("2000-03-01"),
            Some(BarBreak::Time(951_868_800_000))
        );
        assert_eq!(parse_bar_break("2026-13-01"), None);
        assert_eq!(parse_bar_break("2026-10-24 25:00"), None);
        assert_eq!(parse_bar_break("soon"), None);
        assert_eq!(parse_bar_break(""), None);
    }
}
