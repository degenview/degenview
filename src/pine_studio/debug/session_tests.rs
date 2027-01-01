//! Whole debugging sessions on the model alone: set, hit, step, edit, stop and run again, what
//! becomes of answers that arrive late, and what is written down. Nothing is read from the session
//! until a test asks, so what is in flight is in the test's hands.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::marks::{GutterEvent, MarkKind};
use super::run::{Run, Shown};
use super::state::{KEY, StoredBreakpoint};
use super::{BreakpointEdit, DebugFeed, DebugPanel, PanelAction, StartMode, studio_tests};
use crate::store::scripts::registry::LibraryRegistry;
use crate::store::{SharedStore, Store};
use degenview_market_core::Timeframe;
use degenview_market_core::market::bucket::{Calendar, Grid};
use degenview_pine::compiler;
use degenview_pine::compiler::program::{ChartTheme, SymbolInfo};
use degenview_pine::debug::{
    DebugCommand, DebugState, HitRule, Outcome, SourceMap, StopReason, ValueRef, Variable, Watched,
};
use degenview_pine::syntax::token::Limits;

/// The first and last bar the chart is said to show.
const VISIBLE: (i64, i64) = (1_700_000_000_000, 1_700_036_000_000);

/// Line 3 is `calculate`; its body is lines 4-6, `levels` is 8, `value = …` 9, the push 10.
pub(super) const SOURCE: &str = "//@version=6
indicator(\"Debug demo\")
calculate(x) =>
    doubled = x * 2
    result = doubled + 10
    result

var levels = array.new_float(0)
value = calculate(close)
array.push(levels, value)
plot(value)
";

/// A panel, the text it debugs and the bars it runs on.
pub(super) struct Desk {
    pub panel: DebugPanel,
    pub shared: SharedStore,
    pub source: String,
    pub bars: usize,
}

impl Desk {
    pub fn new() -> Self {
        let shared: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
        let mut panel = DebugPanel::load(&shared);
        panel.script_changed("one");
        let times: Vec<i64> = studio_tests::bars(40).iter().map(|b| b.open_time).collect();
        let calendar = Calendar {
            grid: Grid::Utc,
            timeframe: Timeframe::HOUR_1,
        };
        let key = Some((times.len(), times[0], times[39]));
        panel.set_bars(times, Some(calendar), key);
        let mut desk = Self {
            panel,
            shared,
            source: String::new(),
            bars: 40,
        };
        desk.write(SOURCE);
        desk
    }

    /// The editor's text becomes `source`, as a frame after the edit tells the panel.
    pub fn write(&mut self, source: &str) {
        self.source = source.to_owned();
        let program = compiler::compile(source, Limits::default(), &LibraryRegistry);
        self.panel.set_map(
            program
                .is_valid()
                .then(|| SourceMap::build(&program.statements)),
        );
        self.panel.observe_text(source);
    }

    pub fn start(&mut self, mode: StartMode) {
        let bars = studio_tests::bars(self.bars);
        let feed = DebugFeed {
            now_ms: bars.last().map_or(0, |bar| bar.close_time),
            bars,
            symbol: SymbolInfo::default(),
            inputs: Default::default(),
            visible_range: Some(VISIBLE),
            theme: ChartTheme::DARK,
            timeframe: Some(Timeframe::HOUR_1),
            label: "TEST · 1h".to_owned(),
        };
        let wake = Arc::new(|| {});
        self.panel
            .start(&self.source, feed, mode, Box::new(LibraryRegistry), wake);
    }

    pub fn act(&mut self, action: PanelAction) -> Option<usize> {
        self.panel.apply(action)
    }

    pub fn toggle(&mut self, line: usize) {
        self.panel.gutter(GutterEvent::Toggle { line });
    }

    pub fn edit(&mut self, id: u64, edit: BreakpointEdit) {
        self.act(PanelAction::EditBreakpoint { id, edit });
    }

    /// Reads the session until `done`.
    pub fn until(&mut self, what: &str, done: impl Fn(&DebugPanel) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while !done(&self.panel) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            self.panel.poll();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    pub fn paused(&mut self) {
        self.until("a stop", DebugPanel::is_paused);
    }

    pub fn ended(&mut self) {
        self.until("the end", |panel| {
            matches!(
                panel.state_of_session(),
                DebugState::Completed | DebugState::Failed
            )
        });
    }

    pub fn step(&mut self, command: DebugCommand) {
        assert!(self.panel.command(command), "{command:?} is accepted");
        self.paused();
    }

    /// The bar of the stop shown.
    pub fn bar_index(&self) -> Option<i64> {
        self.panel.shown().map(|shown| shown.snapshot.bar.bar_index)
    }

    pub fn line(&self) -> Option<usize> {
        let shown = shown(&self.panel)?;
        let frame = shown
            .snapshot
            .stack
            .iter()
            .find(|f| f.index == shown.frame)?;
        frame.location.map(|location| location.line)
    }

    pub fn lines(&self) -> Vec<(usize, bool)> {
        breakpoints(&self.panel)
            .iter()
            .map(|stored| (stored.spec.line, stored.unresolved))
            .collect()
    }

    pub fn ids(&self) -> Vec<u64> {
        breakpoints(&self.panel).iter().map(|b| b.spec.id).collect()
    }

    pub fn variable(&self, name: &str) -> Variable {
        let shown = shown(&self.panel).expect("a stop");
        shown
            .variables
            .iter()
            .flat_map(|group| &group.variables)
            .find(|variable| variable.name == name)
            .unwrap_or_else(|| panic!("{name} is in scope"))
            .clone()
    }

    pub fn reference(&self, name: &str) -> ValueRef {
        self.variable(name).expand.expect("it opens")
    }

    fn open(&mut self, name: &str) -> ValueRef {
        let reference = self.reference(name);
        self.act(PanelAction::ToggleRow {
            key: name.to_owned(),
            reference: reference.clone(),
        });
        reference
    }

    fn saved(&self) -> String {
        let store = self.shared.lock().unwrap();
        store
            .setting::<serde_json::Value>(KEY)
            .map_or_else(String::new, |value| value.to_string())
    }

    fn verified(&mut self) -> Vec<bool> {
        let marks = self.panel.marks();
        marks.breakpoints.iter().map(|m| !m.unverified).collect()
    }
}

// What the tests read of the panel.

fn shown(panel: &DebugPanel) -> Option<&Shown> {
    panel.shown()
}

fn breakpoints(panel: &DebugPanel) -> &[StoredBreakpoint] {
    &panel.kept.state().breakpoints
}

fn watches(panel: &DebugPanel) -> &[String] {
    &panel.kept.state().watches
}

fn outcome(panel: &DebugPanel) -> Option<&Outcome> {
    panel.outcome()
}

fn hits(panel: &DebugPanel) -> &[(u64, u64)] {
    panel.run.as_ref().map_or(&[], Run::all_hits)
}

fn console(panel: &DebugPanel) -> Vec<(String, Option<Watched>)> {
    panel
        .console
        .lines()
        .iter()
        .map(|line| (line.input.clone(), line.result.clone()))
        .collect()
}

fn logged(panel: &DebugPanel) -> Vec<String> {
    let logs = panel.logs().expect("a session");
    let events = logs.history.buffer().iter();
    events.map(|event| event.message.clone()).collect()
}

fn answered(result: &Option<Watched>) -> Option<&str> {
    match result.as_ref()? {
        Watched::Value(variable) => Some(&variable.value),
        Watched::Error(message) => Some(message),
    }
}

#[test]
fn a_session_from_the_first_stop_to_a_second_run() {
    let mut desk = Desk::new();
    assert_eq!(desk.panel.state_of_session(), DebugState::Idle);
    assert!(desk.panel.would_start() && !desk.panel.has_session() && desk.panel.logs().is_none());
    assert_eq!(desk.panel.wants_frames(), None);
    assert!(!desk.panel.command(DebugCommand::Continue), "nothing to go");
    desk.toggle(5);

    desk.start(StartMode::Run);
    assert_eq!(desk.panel.state_of_session(), DebugState::Preparing);
    assert!(desk.panel.wants_frames().is_some() && !desk.panel.would_start());
    desk.paused();
    assert_eq!(desk.line(), Some(5));
    assert_eq!(hits(&desk.panel), [(1, 1)]);
    assert_eq!(desk.panel.take_stop_to_reveal(), Some(5));
    assert_eq!(desk.panel.take_stop_to_reveal(), None, "told once");
    assert_eq!(desk.bar_index(), Some(0));

    desk.step(DebugCommand::StepOver);
    assert_eq!(desk.line(), Some(6));
    desk.step(DebugCommand::StepOut);
    assert_eq!(desk.line(), Some(10));
    desk.step(DebugCommand::Continue);
    assert_eq!((desk.line(), hits(&desk.panel)), (Some(5), &[(1, 2)][..]));
    assert_eq!(desk.variable("doubled").value, "204");

    assert!(desk.panel.command(DebugCommand::Stop));
    desk.ended();
    assert_eq!(desk.panel.state_of_session(), DebugState::Completed);
    assert_eq!(outcome(&desk.panel), Some(&Outcome::Stopped));
    assert!(desk.panel.has_session() && desk.panel.would_start());
    assert!(desk.panel.allows(DebugCommand::Restart) && !desk.panel.allows(DebugCommand::Stop));
    assert_eq!(desk.line(), Some(5), "the last stop stays to be read");
    assert!(desk.panel.marks().stop.is_none(), "but is not where it is");
    assert_eq!(hits(&desk.panel), [(1, 2)]);

    // Again, with nothing to stop it.
    desk.toggle(5);
    desk.start(StartMode::Run);
    assert!(shown(&desk.panel).is_none() && outcome(&desk.panel).is_none());
    assert!(hits(&desk.panel).is_empty(), "counted from zero");
    desk.ended();
    assert_eq!(outcome(&desk.panel), Some(&Outcome::Completed));
    assert!(desk.bar_index().is_none() && desk.panel.stack().is_empty());

    desk.panel.end_session();
    assert_eq!(desk.panel.state_of_session(), DebugState::Idle);
    assert!(!desk.panel.allows(DebugCommand::Restart));
}

#[test]
fn a_run_shows_the_last_stop_until_the_next_one() {
    let mut desk = Desk::new();
    desk.toggle(9);
    desk.start(StartMode::Run);
    desk.paused();
    assert!(desk.panel.marks().stop.is_some());
    assert!(desk.panel.command(DebugCommand::Continue));
    // Nothing was read since: the script runs as far as the panel knows.
    assert_eq!(desk.panel.state_of_session(), DebugState::Running);
    assert_eq!(desk.line(), Some(9));
    let marks = desk.panel.marks();
    assert!(marks.stop.is_none() && marks.values.is_empty());
    assert!(!desk.panel.allows(DebugCommand::StepOver) && desk.panel.allows(DebugCommand::Pause));
    assert!(!desk.panel.command(DebugCommand::StepOver), "not twice");
    desk.paused();
    assert_eq!(desk.bar_index(), Some(1));
}

#[test]
fn a_script_edited_while_it_is_stopped_keeps_its_stop_until_it_is_run_again() {
    let mut desk = Desk::new();
    desk.toggle(5);
    desk.start(StartMode::Run);
    desk.paused();
    let old = desk.source.clone();
    assert!(!desk.panel.is_out_of_date(&old));
    let edited = SOURCE
        .replacen("calculate(x)", "// one\n// two\ncalculate(x)", 1)
        .replace("x * 2", "x * 3");
    desk.write(&edited);
    assert!(desk.panel.is_out_of_date(&edited));
    assert!(!desk.panel.is_out_of_date(&old), "undone, it is current");
    assert_eq!(desk.line(), Some(5), "the stop is the old text's");
    assert_eq!(
        desk.lines(),
        [(7, false)],
        "the breakpoint is the new one's"
    );
    assert!(desk.saved().contains("\"line\":7"), "{}", desk.saved());

    desk.start(StartMode::Run);
    assert!(!desk.panel.is_out_of_date(&edited));
    desk.paused();
    assert_eq!(
        (desk.line(), desk.variable("doubled").value),
        (Some(7), "303".into())
    );

    // A run that ended is of no text any more.
    assert!(desk.panel.command(DebugCommand::Stop));
    desk.ended();
    assert!(!desk.panel.is_out_of_date("something else"));
}

#[test]
fn a_text_that_does_not_compile_keeps_the_last_map_and_refuses_to_start() {
    let mut desk = Desk::new();
    desk.toggle(9);
    desk.start(StartMode::Run);
    desk.paused();
    let broken = SOURCE.replace("calculate(close)", "calculate(");
    desk.write(&broken);
    assert_eq!(desk.verified(), [true], "the last good map still tells");
    desk.start(StartMode::Run);
    assert!(!desk.panel.has_session(), "the old one is over as well");
    assert!(shown(&desk.panel).is_none());
    let notice = desk.panel.notice.clone().expect("a notice");
    assert!(
        notice.error && notice.text.contains("has errors"),
        "{notice:?}"
    );
    assert_eq!(desk.lines(), [(9, false)]);
}

#[test]
fn answers_to_an_earlier_session_or_stop_go_nowhere() {
    let mut desk = Desk::new();
    desk.toggle(10);
    desk.act(PanelAction::AddWatch("value".into()));
    desk.start(StartMode::Run);
    desk.paused();
    // Asked, and the session replaced before anything was read.
    desk.open("levels");
    desk.act(PanelAction::AddWatch("close".into()));
    desk.start(StartMode::Run);
    desk.paused();
    for _ in 0..20 {
        desk.panel.poll();
        std::thread::sleep(Duration::from_millis(2));
    }
    let stop = shown(&desk.panel).unwrap();
    assert!(stop.loaded.is_empty(), "the new session was asked nothing");
    assert_eq!(stop.watches.len(), 2);

    // Asked of a stop the script then left: the next one starts with nothing loaded.
    let reference = desk.reference("levels");
    desk.act(PanelAction::LoadMore { reference });
    desk.step(DebugCommand::Continue);
    assert!(shown(&desk.panel).unwrap().loaded.is_empty());
    // The same row can be asked for again at this stop.
    let reference = desk.reference("levels");
    desk.act(PanelAction::LoadMore {
        reference: reference.clone(),
    });
    desk.until("the array", |panel| {
        shown(panel).is_some_and(|stop| stop.loaded.contains_key(&reference))
    });
    assert_eq!(shown(&desk.panel).unwrap().loaded[&reference].total, 1);
}

#[test]
fn a_row_loads_page_by_page() {
    let mut desk = Desk::new();
    desk.bars = 2;
    desk.write(
        "//@version=6\nindicator(\"Long\")\nlong = array.new_float(450, 1.0)\nplot(array.size(long))\n",
    );
    desk.toggle(4);
    desk.start(StartMode::Run);
    desk.paused();
    let reference = desk.open("long");
    for expected in [200, 400, 450] {
        // Asking twice while the answer is on its way asks once.
        for _ in 0..2 {
            desk.act(PanelAction::LoadMore {
                reference: reference.clone(),
            });
        }
        let wanted = reference.clone();
        desk.until("a page", move |panel| {
            shown(panel).is_some_and(|stop| {
                stop.loaded
                    .get(&wanted)
                    .is_some_and(|rows| rows.items.len() >= expected)
            })
        });
        let rows = &shown(&desk.panel).unwrap().loaded[&reference];
        assert_eq!((rows.items.len(), rows.total), (expected, 450));
    }
    // Closed and opened again, it has its rows.
    desk.open("long");
    desk.open("long");
    let rows = &shown(&desk.panel).unwrap().loaded[&reference];
    assert_eq!(rows.items.len(), 450);
}

#[test]
fn breakpoints_changed_while_stopped_count_for_the_same_run() {
    let mut desk = Desk::new();
    desk.toggle(9);
    desk.start(StartMode::Run);
    desk.paused();
    desk.edit(1, BreakpointEdit::Condition("bar_index == 4".into()));
    desk.step(DebugCommand::Continue);
    assert_eq!(desk.bar_index(), Some(4));
    desk.toggle(10);
    desk.act(PanelAction::SetBreakpointEnabled {
        id: 1,
        enabled: false,
    });
    desk.step(DebugCommand::Continue);
    assert_eq!(desk.line(), Some(10));
    desk.act(PanelAction::EnableAllBreakpoints(false));
    desk.act(PanelAction::BreakOnBar("7".into()));
    desk.step(DebugCommand::Continue);
    let stop = &shown(&desk.panel).unwrap().snapshot.stop;
    assert_eq!((&stop.reason, stop.bar_index), (&StopReason::Bar, 7));
    desk.act(PanelAction::BreakOnBar("9".into()));
    desk.act(PanelAction::ClearBarBreak);
    assert!(desk.panel.command(DebugCommand::Continue));
    desk.ended();
    assert_eq!(outcome(&desk.panel), Some(&Outcome::Completed));
}

#[test]
fn a_logpoint_writes_to_the_runs_logs_and_the_next_run_starts_them_anew() {
    let mut desk = Desk::new();
    desk.bars = 3;
    assert!(
        desk.panel.gutter(GutterEvent::AddLogpoint { line: 9 }),
        "the list is shown, its editor open"
    );
    assert!(
        desk.panel
            .ui
            .editor
            .as_ref()
            .is_some_and(|e| e.is_logpoint && e.id == 1)
    );
    desk.edit(1, BreakpointEdit::LogMessage(Some("at {bar_index}".into())));
    desk.edit(1, BreakpointEdit::Hit(HitRule::GreaterThan(1)));
    for _ in 0..2 {
        desk.start(StartMode::Run);
        assert!(desk.panel.logs().is_some() && logged(&desk.panel).is_empty());
        desk.ended();
        assert_eq!(logged(&desk.panel), ["at 1", "at 2"]);
        assert_eq!(hits(&desk.panel), [(1, 3)]);
    }
    desk.panel.end_session();
    assert!(desk.panel.logs().is_none());
}

#[test]
fn watches_are_evaluated_for_the_frame_looked_at() {
    let mut desk = Desk::new();
    desk.toggle(5);
    desk.act(PanelAction::AddWatch(" close ".into()));
    desk.act(PanelAction::AddWatch("close".into()));
    desk.act(PanelAction::AddWatch("close >".into()));
    assert_eq!(watches(&desk.panel), ["close", "close >"]);
    desk.start(StartMode::Run);
    desk.paused();
    let results = |panel: &DebugPanel| -> Vec<String> {
        let rows = &shown(panel).unwrap().watches;
        rows.iter().map(|row| row.text.clone()).collect()
    };
    assert_eq!(results(&desk.panel), ["close", "close >"]);
    assert!(matches!(
        shown(&desk.panel).unwrap().watches[1].result,
        Watched::Error(_)
    ));
    desk.act(PanelAction::EditWatch {
        index: 1,
        text: "levels".into(),
    });
    desk.until("the edited watch", |panel| {
        results(panel) == ["close", "levels"]
    });
    let caller = desk.panel.stack().last().unwrap().index;
    assert_eq!(
        desk.act(PanelAction::SelectFrame(caller)),
        Some(9),
        "its line"
    );
    assert_eq!(
        desk.act(PanelAction::SelectFrame(99)),
        None,
        "no such frame"
    );
    desk.act(PanelAction::SelectFrame(caller));
    desk.until("the caller's variables", |panel| {
        let stop = shown(panel).unwrap();
        stop.variables
            .iter()
            .any(|group| group.variables.iter().any(|v| v.name == "levels"))
    });
    desk.act(PanelAction::RemoveWatch(0));
    desk.act(PanelAction::RemoveWatch(5));
    desk.until("one watch", |panel| results(panel) == ["levels"]);
}

#[test]
fn the_console_answers_at_a_stop_and_says_why_not_elsewhere() {
    let mut desk = Desk::new();
    desk.act(PanelAction::Evaluate("  ".into()));
    assert!(console(&desk.panel).is_empty());
    desk.act(PanelAction::Evaluate(" close ".into()));
    let lines = console(&desk.panel);
    assert_eq!(lines[0].0, "close");
    assert!(
        answered(&lines[0].1)
            .unwrap()
            .starts_with("Stop the script")
    );
    desk.toggle(9);
    desk.start(StartMode::Run);
    desk.paused();
    desk.act(PanelAction::Evaluate("close * 2".into()));
    assert_eq!(console(&desk.panel)[1].1, None, "on its way");
    desk.until("the answer", |panel| console(panel)[1].1.is_some());
    assert_eq!(answered(&console(&desk.panel)[1].1), Some("202"));
    for index in 0..250 {
        desk.act(PanelAction::Evaluate(format!("{index}")));
        desk.until("the answer", |panel| {
            console(panel).last().unwrap().1.is_some()
        });
    }
    let lines = console(&desk.panel);
    assert_eq!(lines.len(), 200, "the oldest go");
    assert!(lines.iter().all(|(i, r)| answered(r) == Some(i.as_str())));
    desk.act(PanelAction::ClearConsole);
    assert!(console(&desk.panel).is_empty());
}

#[test]
fn a_notice_lasts_until_what_it_was_about_has_passed() {
    let mut desk = Desk::new();
    let notice = |desk: &Desk| desk.panel.notice.as_ref().map(|n| n.error);
    desk.toggle(7);
    assert_eq!(notice(&desk), Some(false), "no code there");
    desk.toggle(9);
    assert_eq!(notice(&desk), None, "a breakpoint was set after all");
    desk.act(PanelAction::BreakOnBar("soon".into()));
    assert_eq!(notice(&desk), Some(true));
    desk.toggle(10);
    assert_eq!(notice(&desk), Some(true), "still not a bar");
    desk.act(PanelAction::BreakOnBar("2".into()));
    assert_eq!(notice(&desk), None);
    desk.act(PanelAction::ClearBarBreak);

    // A condition that cannot be evaluated stops, with a word of why, until the next stop.
    desk.edit(
        1,
        BreakpointEdit::Condition("array.get(levels, 9) > 1".into()),
    );
    desk.start(StartMode::Run);
    desk.paused();
    assert_eq!((desk.line(), notice(&desk)), (Some(9), Some(false)));
    desk.step(DebugCommand::StepOver);
    assert_eq!((desk.line(), notice(&desk)), (Some(10), None));
}

#[test]
fn a_script_that_fails_is_told_by_its_error_to_the_end() {
    let mut desk = Desk::new();
    desk.write(
        "//@version=6\nindicator(\"T\")\narr = array.new_float(1)\nx = array.get(arr, 5)\nplot(x)\n",
    );
    desk.start(StartMode::Run);
    desk.paused();
    let code = desk.panel.failure().expect("an error").code.clone();
    assert!(desk.panel.marks().stop.is_some_and(|stop| stop.error));
    assert!(!desk.panel.command(DebugCommand::Continue));
    assert!(desk.panel.command(DebugCommand::Stop));
    desk.ended();
    assert_eq!(desk.panel.state_of_session(), DebugState::Failed);
    assert!(matches!(outcome(&desk.panel), Some(Outcome::Failed(_))));
    assert_eq!(desk.panel.failure().map(|e| &e.code), Some(&code));
    assert!(desk.panel.notice.is_none(), "the stop showed it already");
}

#[test]
fn breakpoints_and_watches_are_written_as_they_change_and_nothing_else_is() {
    let mut desk = Desk::new();
    assert_eq!(desk.saved(), "");
    desk.toggle(9);
    desk.act(PanelAction::AddWatch("close".into()));
    let written = desk.saved();
    for part in ["\"one\"", "\"line\":9", "\"watches\":[\"close\"]"] {
        assert!(written.contains(part), "{part} in {written}");
    }
    // A session, a stop at a bar, a console line: of the moment.
    desk.act(PanelAction::BreakOnBar("3".into()));
    desk.start(StartMode::Run);
    desk.paused();
    desk.act(PanelAction::Evaluate("close".into()));
    assert_eq!(desk.saved(), written);
    desk.edit(1, BreakpointEdit::Condition("close > 1".into()));
    assert!(desk.saved().contains("close > 1"));
    desk.edit(1, BreakpointEdit::Condition("  ".into()));
    desk.edit(1, BreakpointEdit::LogMessage(Some(String::new())));
    assert_eq!(desk.saved(), written, "an empty one is none");

    // Another script, and back.
    desk.panel.script_changed("two");
    assert!(!desk.panel.has_session() && desk.panel.bar_break.is_none());
    assert!(breakpoints(&desk.panel).is_empty() && console(&desk.panel).is_empty());
    assert!(!desk.panel.has_map());
    desk.panel.script_changed("one");
    assert_eq!(desk.lines(), [(9, false)]);
    assert_eq!(watches(&desk.panel), ["close"]);

    // A new panel over the same store has them; a deleted script's are gone.
    let mut again = DebugPanel::load(&desk.shared);
    again.script_changed("one");
    assert_eq!(breakpoints(&again), breakpoints(&desk.panel));
    again.script_deleted("one");
    assert!(breakpoints(&again).is_empty());
    assert_eq!(desk.saved(), "{}");
}

#[test]
fn a_breakpoint_follows_its_line_and_waits_when_the_line_is_gone() {
    let mut desk = Desk::new();
    desk.toggle(9);
    desk.toggle(10);
    desk.edit(2, BreakpointEdit::Hit(HitRule::EveryNth(2)));
    desk.write(&SOURCE.replacen("value = calculate(close)\n", "", 1));
    assert_eq!(desk.lines(), [(9, true), (9, false)]);
    let marks = desk.panel.marks();
    assert_eq!(marks.breakpoints.len(), 1);
    assert_eq!(
        (marks.breakpoints[0].line, marks.breakpoints[0].kind),
        (9, MarkKind::Conditional)
    );
    desk.write(SOURCE);
    assert_eq!(desk.lines()[0], (9, true), "it does not bind itself again");
    desk.act(PanelAction::RemoveBreakpoint(1));
    desk.toggle(9);
    assert_eq!(desk.lines(), [(9, false), (10, false)]);
    desk.act(PanelAction::RemoveAllBreakpoints);
    assert!(desk.lines().is_empty());
}

#[test]
fn the_counts_of_a_session_are_not_another_scripts() {
    let mut desk = Desk::new();
    desk.toggle(9);
    desk.start(StartMode::Run);
    desk.paused();
    assert_eq!(hits(&desk.panel), [(1, 1)]);
    // The next script's first breakpoint has the same id.
    desk.panel.script_changed("two");
    desk.write(SOURCE);
    desk.toggle(10);
    assert!(hits(&desk.panel).is_empty());
}

#[test]
fn an_editor_left_open_is_not_another_scripts() {
    let mut desk = Desk::new();
    for id in ["two", "one"] {
        desk.panel.script_changed(id);
        desk.write(SOURCE);
        desk.toggle(9);
    }
    desk.panel.gutter(GutterEvent::Edit { line: 9 });
    desk.panel.ui.editing_watch = Some((0, "close".to_owned()));
    // The other script's breakpoint has the same id, and its first watch the same place.
    desk.panel.script_changed("two");
    assert_eq!(desk.ids(), [1]);
    assert!(desk.panel.ui.editor.is_none() && desk.panel.ui.editing_watch.is_none());
}

#[test]
fn a_script_reads_the_range_the_chart_shows() {
    let mut desk = Desk::new();
    desk.write(
        "//@version=6\nindicator(\"T\")\nleft = chart.left_visible_bar_time\nright = chart.right_visible_bar_time\nplot(right - left)\n",
    );
    desk.toggle(5);
    desk.start(StartMode::Run);
    desk.paused();
    let range = ["left", "right"].map(|name| desk.variable(name).value);
    assert_eq!(range, [VISIBLE.0, VISIBLE.1].map(|time| time.to_string()));
}

#[test]
fn a_condition_replaced_by_one_as_long_is_checked_again() {
    let mut desk = Desk::new();
    desk.toggle(9);
    desk.edit(1, BreakpointEdit::Condition("close > ".into()));
    assert_eq!(desk.verified(), [false]);
    desk.edit(1, BreakpointEdit::Condition("close >1".into()));
    assert_eq!(desk.verified(), [true]);
}

#[test]
fn a_row_asked_for_before_and_after_another_frame_was_looked_at_loads_once() {
    let mut desk = Desk::new();
    desk.write(
        &SOURCE
            .replace("calculate(x) =>", "calculate(float[] x) =>")
            .replace("x * 2", "array.size(x) * 2")
            .replace("calculate(close)", "calculate(array.from(1, 2, 3))"),
    );
    desk.toggle(5);
    desk.start(StartMode::Run);
    desk.paused();
    let inner = shown(&desk.panel).unwrap().frame;
    let caller = desk.panel.stack().last().unwrap().index;
    let reference = desk.open("x");
    desk.act(PanelAction::SelectFrame(caller));
    desk.act(PanelAction::SelectFrame(inner));
    desk.act(PanelAction::LoadMore {
        reference: reference.clone(),
    });
    // Evaluated last, answered last: everything asked before it has been read.
    desk.act(PanelAction::Evaluate("1".into()));
    desk.until("the answer", |panel| console(panel)[0].1.is_some());
    assert_eq!(
        shown(&desk.panel).unwrap().loaded[&reference].items.len(),
        3
    );
}

#[test]
fn an_answer_goes_to_the_line_that_asked() {
    let mut desk = Desk::new();
    desk.toggle(9);
    desk.start(StartMode::Run);
    desk.paused();
    // Past the limit with every answer on its way: the lines move up under them.
    for index in 0..210 {
        desk.act(PanelAction::Evaluate(format!("{index}")));
    }
    desk.until("the answers", |panel| {
        console(panel).last().unwrap().1.is_some()
    });
    let lines = console(&desk.panel);
    assert_eq!(lines.len(), 200);
    for (input, result) in &lines {
        assert_eq!(answered(result), Some(input.as_str()));
    }
    // Resumed before the answer was read: it is still that line's.
    desk.act(PanelAction::Evaluate("close".into()));
    desk.step(DebugCommand::Continue);
    assert_eq!(answered(&console(&desk.panel)[199].1), Some("101"));
}
