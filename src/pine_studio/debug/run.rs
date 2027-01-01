//! One debugging session from its start until another takes its place: the engine's handle and
//! everything that is only true of it. What the session asked of the script, what it was told and
//! how it ended go when it goes, so nothing of one session can show in the next.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use degenview_pine::Diagnostic;
use degenview_pine::debug::{
    BarBreak, BreakpointSpec, DebugCommand, DebugConfig, DebugEvent, DebugSession, DebugState,
    FrameInfo, Outcome, PAGE_LIMIT, PausedSnapshot, StopReason, ValueRef, Variable, VariableGroup,
    WatchRow, Watched,
};
use degenview_pine::logs::LogHistory;

use super::marks::StopMark;

/// Rows loaded under one expandable value.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Loaded {
    pub total: usize,
    pub items: Vec<Variable>,
    pub error: Option<String>,
}

/// What the panels show of the script while it is stopped, and of its last stop after that.
pub struct Shown {
    pub snapshot: Box<PausedSnapshot>,
    /// The frame whose variables and watches are shown.
    pub frame: usize,
    pub variables: Vec<VariableGroup>,
    pub watches: Vec<WatchRow>,
    pub loaded: HashMap<ValueRef, Loaded>,
}

impl Shown {
    fn new(snapshot: Box<PausedSnapshot>) -> Self {
        Self {
            variables: snapshot.variables.clone(),
            watches: snapshot.watches.clone(),
            frame: snapshot.frame,
            snapshot,
            loaded: HashMap::new(),
        }
    }

    /// The frame looked at, as the call stack lists it.
    pub fn frame_info(&self) -> Option<&FrameInfo> {
        self.snapshot
            .stack
            .iter()
            .find(|frame| frame.index == self.frame)
    }

    /// The one-based line the script is at in the frame looked at.
    pub fn line(&self) -> Option<usize> {
        self.frame_info()?.location.map(|location| location.line)
    }

    /// The stopped line, for the editor.
    pub fn mark(&self) -> Option<StopMark> {
        let innermost = self.snapshot.stack.first().map(|frame| frame.index);
        Some(StopMark {
            line: self.line()?,
            innermost: innermost == Some(self.frame),
            error: self.exception().is_some(),
        })
    }

    /// Name → (value, type) of the variables that have one, for the editor.
    pub fn values(&self) -> HashMap<String, (String, String)> {
        self.variables
            .iter()
            .flat_map(|group| &group.variables)
            .filter(|variable| variable.assigned)
            .map(|variable| {
                (
                    variable.name.clone(),
                    (variable.value.clone(), variable.type_name.clone()),
                )
            })
            .collect()
    }

    fn exception(&self) -> Option<&Diagnostic> {
        match &self.snapshot.stop.reason {
            StopReason::Exception(error) => Some(error),
            _ => None,
        }
    }
}

/// Where a session is, with what is only known there.
pub enum Phase<'a> {
    /// There is none.
    Idle,
    Starting,
    Running,
    Pausing,
    Paused(&'a Shown),
    Stopping,
    /// The person ended it.
    Stopped,
    /// The script ran to the end of the bars.
    Finished,
    /// The script failed, with the error if it is known.
    Failed(Option<&'a Diagnostic>),
}

impl<'a> Phase<'a> {
    pub fn of(run: Option<&'a Run>) -> Self {
        run.map_or(Self::Idle, Run::phase)
    }
}

/// True when going on would start a new session rather than resume this one.
pub fn would_start(run: Option<&Run>) -> bool {
    !run.is_some_and(Run::is_active)
}

/// Whether the toolbar should offer `command`: the session accepts it, or it would start one.
pub fn allows(run: Option<&Run>, command: DebugCommand) -> bool {
    match run {
        Some(run) if run.is_active() => run.session.allows(command),
        _ => match command {
            DebugCommand::Continue | DebugCommand::StepInto | DebugCommand::StepOver => true,
            DebugCommand::Restart => run.is_some(),
            _ => false,
        },
    }
}

/// The messages of a session's script and logpoints.
pub struct RunLogs {
    /// Another for every session, so the Logs view discards what it kept of the last.
    pub epoch: u64,
    pub history: LogHistory,
}

impl RunLogs {
    fn new() -> Self {
        static EPOCH: AtomicU64 = AtomicU64::new(1 << 40);
        Self {
            epoch: EPOCH.fetch_add(1, Ordering::Relaxed),
            history: LogHistory::default(),
        }
    }
}

/// What a session has to tell beyond itself.
pub enum News {
    /// The script stopped, with something to say of the stop or nothing.
    Stopped { notice: Option<String> },
    /// The answer to the console's line with this id.
    Answered { line: u64, result: Watched },
    /// The script failed without a stop to show why.
    Died(String),
}

/// What a request in flight is for.
enum Pending {
    Variables,
    Watches,
    Expand {
        reference: ValueRef,
    },
    /// The console's line with this id.
    Console {
        line: u64,
    },
}

/// A session and what it has said so far.
pub struct Run {
    session: DebugSession,
    /// "BTCUSDT · 1D": what it runs on.
    pub label: String,
    pub logs: RunLogs,
    /// How often each breakpoint was hit, by its id.
    hits: Vec<(u64, u64)>,
    shown: Option<Shown>,
    /// A stop has arrived that the editor has not been told to bring into view.
    reveal_stop: bool,
    outcome: Option<Outcome>,
    pending: HashMap<u64, Pending>,
}

impl Run {
    /// Starts one, or says why the script cannot be run.
    pub fn start(
        config: DebugConfig,
        label: String,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Self, String> {
        Ok(Self {
            session: DebugSession::start(config, wake).map_err(|error| error.to_string())?,
            label,
            logs: RunLogs::new(),
            hits: Vec::new(),
            shown: None,
            reveal_stop: false,
            outcome: None,
            pending: HashMap::new(),
        })
    }

    // MARK: Where it is

    fn phase(&self) -> Phase<'_> {
        match self.session.state() {
            DebugState::Idle | DebugState::Preparing => Phase::Starting,
            DebugState::Running => Phase::Running,
            DebugState::Pausing => Phase::Pausing,
            // The snapshot arrives with the state; there is no stop without one.
            DebugState::Paused => self.shown.as_ref().map_or(Phase::Pausing, Phase::Paused),
            DebugState::Stopping => Phase::Stopping,
            DebugState::Completed if self.outcome == Some(Outcome::Stopped) => Phase::Stopped,
            DebugState::Completed => Phase::Finished,
            DebugState::Failed => Phase::Failed(self.failure()),
        }
    }

    /// The script has not ended.
    pub fn is_active(&self) -> bool {
        self.session.state().is_active()
    }

    pub fn is_paused(&self) -> bool {
        self.session.is_paused()
    }

    /// It runs another text than `current`, and has not been heard to end.
    pub fn is_out_of_date(&self, current: &str) -> bool {
        (self.is_active() || self.outcome.is_none()) && !self.session.is_for_source(current)
    }

    /// The last stop, which stays to be read while the script runs on and after its end.
    pub fn shown(&self) -> Option<&Shown> {
        self.shown.as_ref()
    }

    /// The stop the script is at now.
    pub fn stop(&self) -> Option<&Shown> {
        self.shown.as_ref().filter(|_| self.is_paused())
    }

    pub fn hits(&self, breakpoint: u64) -> u64 {
        self.hits
            .iter()
            .find(|(id, _)| *id == breakpoint)
            .map_or(0, |(_, hits)| *hits)
    }

    /// The error that stopped the script.
    pub fn failure(&self) -> Option<&Diagnostic> {
        match (&self.shown, &self.outcome) {
            (Some(shown), _) => shown.exception(),
            (None, Some(Outcome::Failed(error))) => Some(error),
            _ => None,
        }
    }

    /// The one-based line of a stop that has arrived since this was last asked, once.
    pub fn take_stop_to_reveal(&mut self) -> Option<usize> {
        if !std::mem::take(&mut self.reveal_stop) {
            return None;
        }
        self.shown.as_ref()?.line()
    }

    // MARK: Telling it

    /// Passes a command on. Returns whether the session took it.
    pub fn command(&mut self, command: DebugCommand) -> bool {
        let accepted = self.session.command(command).is_ok();
        if accepted && !matches!(command, DebugCommand::Pause | DebugCommand::Stop) {
            // The panels keep showing the last stop, dimmed, until the next one arrives.
            self.forget_inspections();
        }
        accepted
    }

    pub fn set_breakpoints(&self, breakpoints: Vec<BreakpointSpec>) {
        self.session.set_breakpoints(breakpoints);
    }

    pub fn set_bar_break(&self, target: Option<BarBreak>) {
        self.session.set_bar_break(target);
    }

    /// Replaces the watches, and asks for their values at the stop shown.
    pub fn set_watches(&mut self, watches: Vec<String>) {
        self.session.set_watches(watches);
        if let Some(shown) = &self.shown
            && let Some(token) = self.session.request_watches(shown.frame)
        {
            self.pending.insert(token, Pending::Watches);
        }
    }

    // MARK: Asking it

    /// Looks at another frame of the stop.
    pub fn select_frame(&mut self, frame: usize) {
        let Some(shown) = self.shown.as_mut().filter(|shown| shown.frame != frame) else {
            return;
        };
        shown.frame = frame;
        shown.loaded.clear();
        self.forget_inspections();
        if let Some(token) = self.session.request_variables(frame) {
            self.pending.insert(token, Pending::Variables);
        }
        if let Some(token) = self.session.request_watches(frame) {
            self.pending.insert(token, Pending::Watches);
        }
    }

    /// Asks for the first rows under a value, unless it has some.
    pub fn load_rows(&mut self, reference: &ValueRef) {
        if self.loaded(reference).is_none() {
            self.request_rows(reference, 0);
        }
    }

    /// Asks for the rows after those a value has; an empty one is not asked again.
    pub fn load_more(&mut self, reference: &ValueRef) {
        match self.loaded(reference).map(|rows| rows.items.len()) {
            Some(0) => {}
            loaded => self.request_rows(reference, loaded.unwrap_or(0)),
        }
    }

    fn loaded(&self, reference: &ValueRef) -> Option<&Loaded> {
        self.shown.as_ref()?.loaded.get(reference)
    }

    fn request_rows(&mut self, reference: &ValueRef, start: usize) {
        let asked = self.pending.values().any(
            |pending| matches!(pending, Pending::Expand { reference: asked } if asked == reference),
        );
        if asked || self.shown.is_none() {
            return;
        }
        if let Some(token) = self
            .session
            .request_expand(reference.clone(), start, PAGE_LIMIT)
        {
            let reference = reference.clone();
            self.pending.insert(token, Pending::Expand { reference });
        }
    }

    /// Evaluates what the console's line `line` says, in the frame looked at. Returns whether the
    /// script is stopped, so that an answer will come.
    pub fn evaluate(&mut self, line: u64, text: &str) -> bool {
        let token = self
            .shown
            .as_ref()
            .and_then(|shown| self.session.request_evaluate(shown.frame, text.to_owned()));
        if let Some(token) = token {
            self.pending.insert(token, Pending::Console { line });
        }
        token.is_some()
    }

    /// Drops the questions about a stop or a frame that is no longer looked at, so that an answer
    /// still on its way is not taken for one to a later question. What the console asked stands.
    fn forget_inspections(&mut self) {
        self.pending
            .retain(|_, pending| matches!(pending, Pending::Console { .. }));
    }

    // MARK: Hearing it

    /// Reads what the session has said and hands on what concerns others. Returns whether there was
    /// anything.
    pub fn poll(&mut self, mut tell: impl FnMut(News)) -> bool {
        let events = self.session.poll();
        let changed = !events.is_empty();
        for event in events {
            if let Some(news) = self.receive(event) {
                tell(news);
            }
        }
        changed
    }

    fn receive(&mut self, event: DebugEvent) -> Option<News> {
        match event {
            DebugEvent::Started => None,
            DebugEvent::Paused(snapshot) => {
                self.reveal_stop = true;
                self.hits.clone_from(&snapshot.hits);
                self.forget_inspections();
                let notice = snapshot.stop.notice.clone();
                self.shown = Some(Shown::new(snapshot));
                Some(News::Stopped { notice })
            }
            DebugEvent::Variables {
                token,
                frame,
                groups,
            } => {
                if let Some(Pending::Variables) = self.pending.remove(&token)
                    && let Some(shown) = self.shown.as_mut().filter(|shown| shown.frame == frame)
                {
                    shown.variables = groups;
                }
                None
            }
            DebugEvent::Watches { token, frame, rows } => {
                if let Some(Pending::Watches) = self.pending.remove(&token)
                    && let Some(shown) = self.shown.as_mut().filter(|shown| shown.frame == frame)
                {
                    shown.watches = rows;
                }
                None
            }
            DebugEvent::Expanded { token, result } => {
                if let Some(Pending::Expand { reference }) = self.pending.remove(&token)
                    && let Some(shown) = self.shown.as_mut()
                {
                    let rows = shown.loaded.entry(reference).or_default();
                    match result {
                        Ok(page) => {
                            rows.total = page.total;
                            rows.error = None;
                            rows.items.extend(page.items);
                        }
                        Err(error) => rows.error = Some(error.to_string()),
                    }
                }
                None
            }
            DebugEvent::Evaluated { token, result } => match self.pending.remove(&token) {
                Some(Pending::Console { line }) => Some(News::Answered { line, result }),
                _ => None,
            },
            DebugEvent::Stale { token } => {
                self.pending.remove(&token);
                None
            }
            DebugEvent::Logs(batch) => {
                self.logs.history.apply(batch);
                None
            }
            DebugEvent::Finished { outcome, hits } => {
                self.hits = hits;
                let died = match &outcome {
                    Outcome::Failed(error) if self.shown.is_none() => {
                        Some(News::Died(error.message.clone()))
                    }
                    _ => None,
                };
                self.outcome = Some(outcome);
                died
            }
        }
    }
}

#[cfg(test)]
impl Run {
    pub fn state(&self) -> DebugState {
        self.session.state()
    }

    /// A handle that outlives the session, to watch its thread end.
    pub fn liveness(&self) -> std::sync::Weak<()> {
        self.session.liveness()
    }

    pub fn paused_on_error(&self) -> bool {
        self.session.paused_on_error()
    }

    pub fn outcome(&self) -> Option<&Outcome> {
        self.outcome.as_ref()
    }

    pub fn all_hits(&self) -> &[(u64, u64)] {
        &self.hits
    }
}
