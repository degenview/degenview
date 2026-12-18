//! Persistent Pine execution over a changing candle snapshot. The controller decides when a
//! snapshot is history, a realtime tick, or a close; [`Session`](super::session::Session) remains
//! responsible for evaluating the program. This is the Rust counterpart of Swift's execution
//! controller and scheduler.

use std::collections::HashMap;
use std::sync::{Arc, atomic::AtomicBool};

use degenview_market_core::{Kline, Timeframe};

use super::session::{RunError, Session};
use super::state::AlertEvent;
use super::support::SecurityDataProvider;
use crate::compiler::program::{
    BarEvent, BarPhase, InputValue, ScriptType, SymbolInfo, VisualOutput,
};
use crate::compiler::{self, LibraryResolver};
use crate::logs::LogBatch;
use crate::{Diagnostic, DiagnosticCategory, DiagnosticSeverity, Limits, SourceRange};

#[derive(Clone, Debug)]
pub struct ExecutionUpdate {
    pub output: VisualOutput,
    #[cfg(any(test, feature = "test-support"))]
    pub alerts: Vec<AlertEvent>,
    pub error: Option<Diagnostic>,
    /// True when the complete history had to be replayed rather than applying an incremental
    /// tick/close. Alert routers use this to avoid notifying for the initial snapshot.
    #[cfg(any(test, feature = "test-support"))]
    pub rebuilt: bool,
    /// The `log.*()` messages written during this update; empty unless
    /// [`ExecutionController::with_logs`] was asked for.
    pub logs: LogBatch,
}

/// How far a catch-up reaches back: a bar that closed longer ago than this (beyond its feed's
/// settling time), or before the run last started following the feed, is caught up as history
/// and says nothing. Passes further apart than this mean the run was not following (the computer
/// slept, the worker was held up).
const CATCH_UP_MS: i64 = 5 * 60_000;

/// The times one update goes by.
#[derive(Clone, Copy)]
struct Clock {
    now_ms: i64,
    /// What the bars are known to be current as of, at most `now_ms`: a bar closes by the clock
    /// only once the data covers its close.
    settle_ms: i64,
    /// Since when the run has been following the feed without a break.
    watching_since_ms: i64,
}

/// How a snapshot continues the one the run last saw: `trimmed` of the bars seen are gone from
/// its front, `added` bars follow the newest one seen.
#[derive(Clone, Copy)]
struct Step {
    trimmed: usize,
    added: usize,
}

pub struct ExecutionController {
    session: Session,
    bars: Vec<Kline>,
    visible_range: Option<(i64, i64)>,
    live_open_time: Option<i64>,
    /// A replay was interrupted between bars: its state is partial, and only another replay
    /// continues from it.
    partial: bool,
    /// When the previous update ran, and since when updates have come without a long break.
    last_update_ms: Option<i64>,
    watching_since_ms: i64,
    /// How long after its close the newest bar is still live; `None`: until a newer one arrives.
    settle_delay_ms: Option<i64>,
    /// How the script last failed, until it runs again and succeeds. An update that changes nothing
    /// does not run the script, so it must still say the script is failing: otherwise a failure
    /// would be reported once and then read as a success.
    last_error: Option<Diagnostic>,
}

impl ExecutionController {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        source: &str,
        inputs: HashMap<String, InputValue>,
        symbol: SymbolInfo,
        visible_range: Option<(i64, i64)>,
        limits: Limits,
        libraries: &dyn LibraryResolver,
        security_data: Option<Box<dyn SecurityDataProvider>>,
        cancellation: Option<Arc<AtomicBool>>,
    ) -> Result<Self, Diagnostic> {
        let program = compiler::compile(source, limits, libraries);
        if !program.is_valid() || program.statements.is_empty() {
            return Err(program
                .diagnostics
                .iter()
                .find(|diagnostic| diagnostic.severity == DiagnosticSeverity::Error)
                .cloned()
                .unwrap_or_else(|| {
                    Diagnostic::error(
                        "PINE3001",
                        DiagnosticCategory::Semantic,
                        "A script must contain an executable declaration.",
                        SourceRange::ZERO,
                    )
                }));
        }
        let mut session = Session::new(
            program,
            inputs,
            limits,
            None,
            symbol,
            security_data,
            visible_range,
        );
        if let Some(cancellation) = cancellation {
            session.set_cancellation(cancellation);
        }
        Ok(Self {
            session,
            bars: Vec::new(),
            visible_range,
            live_open_time: None,
            partial: false,
            last_update_ms: None,
            watching_since_ms: 0,
            settle_delay_ms: Some(0),
            last_error: None,
        })
    }

    /// Runs the script against a chart with this foreground and background colour.
    pub fn with_theme(mut self, theme: compiler::program::ChartTheme) -> Self {
        self.session.theme = theme;
        self
    }

    /// Keeps the messages of `log.*()` calls and hands them over with each update. Off by default:
    /// a run nobody reads keeps nothing.
    pub fn with_logs(mut self) -> Self {
        self.session.logs.enable();
        self
    }

    /// Makes the run an alert's: `runtime.calculation.mode` reads as the alert mode.
    pub fn with_alert_mode(mut self) -> Self {
        self.session.alert_mode = true;
        self
    }

    /// Says how long the feed may still be changing a bar after its close, on top of the delay its
    /// market is published late by ([`SymbolInfo::data_delay_ms`]), see
    /// [`DataSource::settle_delay_ms`](degenview_market_core::DataSource::settle_delay_ms). Without it a bar
    /// closes by the clock, on the values it has then.
    pub fn with_settle_delay(mut self, delay_ms: Option<i64>) -> Self {
        self.settle_delay_ms = delay_ms;
        self
    }

    /// Makes the run a debugging session: the script stops where the debugger says. Nothing else
    /// installs the hooks, so a controller built without this runs the code it always did.
    pub fn with_debugger(mut self, debug: crate::debug::DebugRuntime) -> Self {
        self.session.attach_debugger(debug);
        self
    }

    /// Makes the run a profiling session: each statement, user function call and bar is timed.
    /// Nothing else installs the hooks, so a controller built without this runs the code it always
    /// did. The recorder times the run on `clock` and reports the bars it has finished to
    /// `progress`.
    pub fn with_profiler(
        mut self,
        progress: Arc<std::sync::atomic::AtomicU64>,
        waited: Arc<std::sync::atomic::AtomicU64>,
        clock: Box<dyn crate::profile::Clock>,
    ) -> Self {
        let table = Arc::new(crate::profile::RegionTable::build(&self.session.program));
        self.session.attach_profiler(
            crate::profile::ProfileRuntime::new(table, clock)
                .report_progress_to(progress)
                .exclude_waiting(waited),
        );
        self
    }

    /// Ends profiling and hands over what was measured; `None` if this run was not profiling.
    pub fn finish_profile(
        &mut self,
        completeness: crate::profile::Completeness,
    ) -> Option<crate::profile::ProfileReport> {
        self.session
            .detach_profiler()
            .map(|runtime| runtime.finish(completeness))
    }

    /// How many candles of requests have something kept for their next live tick.
    #[cfg(test)]
    pub(crate) fn carried_candles(&self) -> usize {
        self.session
            .request_carried
            .values()
            .map(std::collections::HashMap::len)
            .sum()
    }

    /// Fixes the bar length scripts read as `timeframe.in_seconds()`. A price-based chart's bars
    /// follow price, so it cannot be told from their times; the chart passes its source
    /// candles' length.
    pub fn with_bar_seconds(mut self, seconds: f64) -> Self {
        self.session.fixed_bar_seconds = (seconds > 0.0).then_some(seconds);
        self
    }

    /// Tells the script the chart's timeframe (`timeframe.in_seconds()`), so its length is
    /// not read off the gap between bars: a bucket cut short by midnight, a session's first bar
    /// after a night or a weekend would give a length the chart does not have. A price-based chart's
    /// [`with_bar_seconds`](Self::with_bar_seconds) takes precedence.
    pub fn with_timeframe(mut self, timeframe: Timeframe) -> Self {
        self.session.configured_timeframe = Some(timeframe);
        self
    }

    /// Runs a strategy with its `strategy()` settings as `patch` leaves them: capital, order size,
    /// commission and the rest set beside the script rather than in it. A script that is no
    /// strategy is left as it is.
    pub fn with_strategy_settings(
        mut self,
        patch: impl FnOnce(&mut crate::strategy::StrategySettings),
    ) -> Self {
        if let Some(settings) = self.session.program.declaration.strategy.as_mut() {
            patch(settings);
            // The broker was built from the declaration as compiled.
            self.session.working = self.session.fresh_state();
        }
        self
    }

    /// Fills a strategy's orders inside each bar along the lower-timeframe candles `magnifier`
    /// holds for it; a bar it holds none for fills as it would without.
    pub fn with_magnifier(mut self, magnifier: Arc<crate::strategy::magnifier::Magnifier>) -> Self {
        self.session.magnifier = Some(magnifier);
        self
    }

    /// How the script's last run failed; `None` while it runs, and before its first update.
    pub fn error(&self) -> Option<&Diagnostic> {
        self.last_error.as_ref()
    }

    pub fn update(
        &mut self,
        bars: &[Kline],
        visible_range: Option<(i64, i64)>,
        now_ms: i64,
    ) -> ExecutionUpdate {
        let (alerts, error, rebuilt) = self.advance(bars, visible_range, now_ms, None, false);
        self.result(alerts, error, rebuilt)
    }

    /// Advances an alert-only run without materializing plots or a strategy report. `as_of_ms` is
    /// when the bars were last known current (`None`: now). Warm-up and catch-up replays always
    /// discard emitted signals, including those from the forming bar.
    pub fn update_alerts(
        &mut self,
        bars: &[Kline],
        now_ms: i64,
        as_of_ms: Option<i64>,
        replay: bool,
    ) -> Vec<AlertEvent> {
        let (alerts, _, rebuilt) = self.advance(bars, None, now_ms, as_of_ms, replay);
        if rebuilt { Vec::new() } else { alerts }
    }

    fn advance(
        &mut self,
        bars: &[Kline],
        visible_range: Option<(i64, i64)>,
        now_ms: i64,
        as_of_ms: Option<i64>,
        replay: bool,
    ) -> (Vec<AlertEvent>, Option<Diagnostic>, bool) {
        self.session.logs.set_clock(now_ms);
        self.session.now_ms = Some(now_ms);
        if self
            .last_update_ms
            .is_none_or(|last| now_ms.saturating_sub(last) > CATCH_UP_MS)
        {
            self.watching_since_ms = now_ms;
        }
        self.last_update_ms = Some(now_ms);
        let clock = Clock {
            now_ms,
            settle_ms: as_of_ms.map_or(now_ms, |as_of| as_of.min(now_ms)),
            watching_since_ms: self.watching_since_ms,
        };
        let live_bar_has_closed = self.live_open_time.is_some()
            && bars
                .last()
                .is_some_and(|bar| self.has_settled(bar, clock.settle_ms));
        if !replay
            && self.bars == bars
            && self.visible_range == visible_range
            && !live_bar_has_closed
        {
            return (Vec::new(), self.last_error.clone(), false);
        }
        if bars.is_empty() {
            self.bars.clear();
            self.live_open_time = None;
            self.partial = false;
            self.visible_range = visible_range;
            self.session.visible_range = visible_range;
            self.session.reset(None);
            self.last_error = None;
            return (Vec::new(), None, true);
        }

        let keeps_view = !replay && !self.bars.is_empty() && self.visible_range == visible_range;
        self.visible_range = visible_range;
        self.session.visible_range = visible_range;
        // A stopped script runs nothing, so what a live feed does to its newest bars (finishing
        // one after its close, adding the next) is no reason to replay and start it again.
        if keeps_view && self.session.is_halted() && has_same_history(&self.bars, bars) {
            self.note_snapshot(bars, clock.settle_ms);
            return (Vec::new(), self.last_error.clone(), false);
        }
        let Some(step) = keeps_view
            .then(|| self.continuation(bars, clock.settle_ms))
            .flatten()
        else {
            return self.rebuild(bars, clock.settle_ms);
        };
        let (alerts, error) = self.catch_up(bars, step, clock, live_bar_has_closed);
        if step.trimmed > 0 {
            // The window moved on: what fell out of it is no restatement, so the bars that came
            // were run as they came. The run then starts again on the window as it is now, so it
            // holds no more than the window does; that warm-up says nothing.
            let (_, error, _) = self.rebuild(bars, clock.settle_ms);
            return (alerts, error, false);
        }
        (alerts, error, false)
    }

    /// Runs the bars that `step` says follow the ones seen: the forming bar's close if it was
    /// live, then each new bar. A bar that closed is run as a realtime close when the run was
    /// following the feed as it closed ([`Self::delivers_close`]), else as history; the newest,
    /// still forming, as a tick.
    fn catch_up(
        &mut self,
        bars: &[Kline],
        step: Step,
        clock: Clock,
        live_bar_has_closed: bool,
    ) -> (Vec<AlertEvent>, Option<Diagnostic>) {
        let mut alerts = Vec::new();
        let mut error = None;
        // Whether the script ran at all: a tick a strategy skips tells nothing new about a failure.
        let mut ran = false;
        let old_last = self
            .bars
            .last()
            .cloned()
            .expect("a continuation of bars seen");
        let new_last = bars.last().cloned().expect("non-empty snapshot");
        let seen = self.bars.len() - step.trimmed;
        if step.added == 0 {
            // A correction to a finished bar alone is nothing happening to the newest one: the
            // script has no tick to run.
            if new_last != old_last || live_bar_has_closed {
                let (phase, deliver) = if self.has_settled(&new_last, clock.settle_ms) {
                    (
                        BarPhase::RealtimeClose { is_new: false },
                        self.delivers_close(&new_last, clock),
                    )
                } else {
                    (BarPhase::RealtimeTick { is_new: false }, true)
                };
                ran |=
                    self.execute_event(new_last.clone(), phase, deliver, &mut alerts, &mut error);
            }
        } else {
            if self.live_open_time == Some(old_last.open_time) {
                let closed = bars[seen - 1].clone();
                let deliver = self.delivers_close(&closed, clock);
                ran |= self.execute_event(
                    closed,
                    BarPhase::RealtimeClose { is_new: false },
                    deliver,
                    &mut alerts,
                    &mut error,
                );
            }
            for bar in &bars[seen..] {
                if error.is_some() {
                    break;
                }
                let newest = bar.open_time == new_last.open_time;
                let (phase, deliver) = if newest && !self.has_settled(bar, clock.settle_ms) {
                    (BarPhase::RealtimeTick { is_new: true }, true)
                } else if self.delivers_close(bar, clock) {
                    (BarPhase::RealtimeClose { is_new: true }, true)
                } else {
                    (BarPhase::Historical, false)
                };
                ran |=
                    self.execute_bar(bar.clone(), phase, newest, deliver, &mut alerts, &mut error);
            }
        }
        self.note_snapshot(bars, clock.settle_ms);
        if ran {
            self.last_error = error.clone();
        } else {
            error = self.last_error.clone();
        }
        (alerts, error)
    }

    /// Keeps `bars` as the snapshot seen. Which bar is forming is a fact about the snapshot,
    /// whether or not the script ran it: a stopped script must not look like new history on the
    /// next tick, which would replay it.
    fn note_snapshot(&mut self, bars: &[Kline], settle_ms: i64) {
        let newest = bars.last().expect("non-empty snapshot");
        self.live_open_time = (!self.has_settled(newest, settle_ms)).then_some(newest.open_time);
        self.bars = bars.to_vec();
    }

    /// Runs `bars` from the start: history, then the forming bar's tick. Nothing it emits is
    /// delivered, so it leaves no once-per-bar guard behind either: an `alert()` true on the
    /// forming bar is still delivered by the bar's next tick.
    fn rebuild(
        &mut self,
        bars: &[Kline],
        settle_ms: i64,
    ) -> (Vec<AlertEvent>, Option<Diagnostic>, bool) {
        let mut alerts = Vec::new();
        let mut error = None;
        let last_is_live = bars
            .last()
            .is_some_and(|bar| !self.has_settled(bar, settle_ms));
        let history_len = bars.len().saturating_sub(usize::from(last_is_live));
        let live = bars.last().filter(|_| last_is_live);
        let history = &bars[..history_len];
        let seed = bars
            .last()
            .map(|bar| (bar.close_time - bar.open_time).max(0) as f64 / 1000.0);
        let replayed = self.session.load_history(history, live, seed);
        // A replay interrupted between bars leaves a partial state that only another replay can
        // continue from; one that finished, or stopped the script, takes ticks.
        let takes_ticks = replayed.is_ok() || self.session.is_halted();
        match replayed {
            Err(run_error) => error = script_error(run_error),
            Ok(_) => {
                if let Some(live) = live {
                    self.execute_event(
                        live.clone(),
                        BarPhase::RealtimeTick { is_new: true },
                        true,
                        &mut alerts,
                        &mut error,
                    );
                    self.session.once_per_bar_ledger.clear();
                }
            }
        }
        // An interrupted replay is run again, so it has not yet said what the script reads.
        if takes_ticks && let Some(provider) = &self.session.security_data {
            provider.replay_finished();
        }
        self.partial = !takes_ticks;
        self.live_open_time = live.map(|bar| bar.open_time).filter(|_| takes_ticks);
        self.bars = bars.to_vec();
        self.last_error = error.clone();
        (alerts, error, true)
    }

    /// Whether a closed bar is still within the time its feed takes to be done with it. A bar that
    /// has not closed is not one: a price-based chart's bars built from the forming candle close at
    /// no set time, and can be taken back.
    fn may_still_change(&self, bar: &Kline, settle_ms: i64) -> bool {
        bar.close_time <= self.session.symbol.market_time_ms(settle_ms)
            && self.settle_delay_ms.is_some()
            && !self.has_settled(bar, settle_ms)
    }

    /// Whether the newest bar, with nothing newer to go by, is finished by `settle_ms`.
    fn has_settled(&self, bar: &Kline, settle_ms: i64) -> bool {
        let market_ms = self.session.symbol.market_time_ms(settle_ms);
        self.settle_delay_ms
            .is_some_and(|delay| bar.close_time.saturating_add(delay) <= market_ms)
    }

    /// Whether the close of `bar` is news: the run has been following the feed since before the
    /// bar closed, and it closed no longer than [`CATCH_UP_MS`] ago (past its settling time). A
    /// close that comes later than that (the computer slept, the feed stalled) is caught up
    /// silently, as is any bar that closed before the run started or resumed.
    fn delivers_close(&self, bar: &Kline, clock: Clock) -> bool {
        let symbol = &self.session.symbol;
        let grace = CATCH_UP_MS.saturating_add(self.settle_delay_ms.unwrap_or(0));
        symbol.market_time_ms(clock.watching_since_ms) <= bar.close_time
            && symbol
                .market_time_ms(clock.now_ms)
                .saturating_sub(bar.close_time)
                <= grace
    }

    /// How `next` continues the bars this run saw, if it does: it starts at one of them (bars
    /// may have dropped out of the front of the window), holds every later one up to the newest
    /// seen, and agrees with them ([`Self::agrees_with`]); the newest seen may differ only while
    /// it was forming. Anything else is another history, replayed from the start.
    fn continuation(&self, next: &[Kline], settle_ms: i64) -> Option<Step> {
        if self.partial {
            return None;
        }
        let first = next.first()?.open_time;
        let trimmed = self.bars.partition_point(|bar| bar.open_time < first);
        let seen = &self.bars[trimmed..];
        let (old_last, before) = seen.split_last()?;
        if seen[0].open_time != first {
            return None;
        }
        let now_last = next.get(before.len())?;
        if now_last.open_time != old_last.open_time
            || !self.agrees_with(before, &next[..before.len()], settle_ms)
        {
            return None;
        }
        let added = next.len() - seen.len();
        let was_forming = self.live_open_time == Some(old_last.open_time);
        (was_forming || (added > 0 && now_last == old_last)).then_some(Step { trimmed, added })
    }

    /// Whether `next` has the bars `seen`, pairwise. A bar the feed may still be correcting counts
    /// whatever its values: the script keeps what it saw of it, as it would on a chart left open,
    /// instead of starting over.
    fn agrees_with(&self, seen: &[Kline], next: &[Kline], settle_ms: i64) -> bool {
        seen.iter().zip(next).all(|(seen, now)| {
            seen == now
                || (seen.open_time == now.open_time && self.may_still_change(seen, settle_ms))
        })
    }

    /// Runs the newest bar's `phase`; see [`Self::execute_bar`].
    fn execute_event(
        &mut self,
        candle: Kline,
        phase: BarPhase,
        deliver: bool,
        alerts: &mut Vec<AlertEvent>,
        error: &mut Option<Diagnostic>,
    ) -> bool {
        self.execute_bar(candle, phase, true, deliver, alerts, error)
    }

    /// Runs one bar's `phase`, and keeps what it emits in `alerts` if it is to be `deliver`ed.
    /// A realtime bar is the last there is as it runs; a bar caught up as history is the last
    /// only if it is the newest. Says whether the script ran.
    fn execute_bar(
        &mut self,
        candle: Kline,
        phase: BarPhase,
        newest: bool,
        deliver: bool,
        alerts: &mut Vec<AlertEvent>,
        error: &mut Option<Diagnostic>,
    ) -> bool {
        if !should_execute(&self.session, phase) {
            return false;
        }
        let is_last = newest || phase.is_realtime();
        match self
            .session
            .execute(BarEvent { candle, phase }, is_last, None)
        {
            Ok(_) if deliver => alerts.extend(self.session.emitted_alerts.clone()),
            Ok(_) => {}
            Err(run_error) => *error = script_error(run_error),
        }
        true
    }

    fn result(
        &mut self,
        alerts: Vec<AlertEvent>,
        error: Option<Diagnostic>,
        rebuilt: bool,
    ) -> ExecutionUpdate {
        #[cfg(not(any(test, feature = "test-support")))]
        let _ = (alerts, rebuilt);
        ExecutionUpdate {
            output: self.session.output(),
            #[cfg(any(test, feature = "test-support"))]
            alerts,
            error,
            #[cfg(any(test, feature = "test-support"))]
            rebuilt,
            logs: self.session.logs.take(),
        }
    }
}

fn should_execute(session: &Session, phase: BarPhase) -> bool {
    if session.program.declaration.script_type != ScriptType::Strategy
        || !phase.is_realtime()
        || phase.is_confirmed()
    {
        return true;
    }
    session
        .program
        .declaration
        .strategy
        .as_ref()
        .is_some_and(|settings| settings.calc_on_every_tick)
}

fn script_error(error: RunError) -> Option<Diagnostic> {
    match error {
        RunError::Script(diagnostic) => Some(diagnostic),
        RunError::Rejection => None,
    }
}

/// Whether `next` is the history `seen` was, at most with its two newest bars changed or bars added
/// after them.
fn has_same_history(seen: &[Kline], next: &[Kline]) -> bool {
    let settled = seen.len().saturating_sub(2);
    next.len() >= seen.len()
        && seen.first().map(|bar| bar.open_time) == next.first().map(|bar| bar.open_time)
        && seen[..settled] == next[..settled]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builtins::alert::frequency::AlertFrequency;
    use crate::compiler::NoLibraries;

    fn bar(open_time: i64, close: f64) -> Kline {
        Kline {
            open_time,
            close_time: open_time + 60_000,
            open: close,
            high: close,
            low: close,
            close,
            volume: 1.0,
        }
    }

    fn controller(source: &str) -> ExecutionController {
        ExecutionController::new(
            source,
            HashMap::new(),
            SymbolInfo::default(),
            None,
            Limits::default(),
            &NoLibraries,
            None,
            None,
        )
        .expect("valid controller")
    }

    #[test]
    fn a_strategy_runs_with_its_settings_as_patched() {
        let source = "//@version=6\nstrategy(\"S\", initial_capital = 1000)\n\
            if bar_index == 0\n    strategy.entry(\"L\", strategy.long)";
        let bars: Vec<Kline> = (0..3).map(|index| bar(index * 60_000, 10.0)).collect();
        let report = |controller: ExecutionController| {
            let mut controller = controller;
            let update = controller.update(&bars, None, 10_000_000);
            update.output.strategy.expect("a strategy reports")
        };
        let declared = report(controller(source));
        assert_eq!(declared.settings.initial_capital, 1000.0);
        let patched = report(controller(source).with_strategy_settings(|settings| {
            settings.initial_capital = 5000.0;
            settings.pyramiding = 4;
        }));
        assert_eq!(patched.settings.initial_capital, 5000.0);
        assert_eq!(patched.settings.pyramiding, 4);
        // An indicator has no settings to patch, and is left alone.
        let indicator = controller("//@version=6\nindicator(\"T\")\nplot(close)")
            .with_strategy_settings(|_| panic!("not a strategy"));
        assert!(indicator.session.program.declaration.strategy.is_none());
    }

    #[test]
    fn forming_bar_updates_recompute_output_without_growing_history() {
        let mut controller = controller("//@version=6\nindicator(\"T\")\nplot(close)");
        let first = controller.update(&[bar(0, 10.0)], None, 30_000);
        assert!(first.rebuilt);
        assert_eq!(first.output.plots[0].values.last(), Some(&Some(10.0)));

        let second = controller.update(&[bar(0, 20.0)], None, 40_000);
        assert!(!second.rebuilt);
        assert_eq!(second.output.bar_count, 1);
        assert_eq!(second.output.plots[0].values.last(), Some(&Some(20.0)));
    }

    #[test]
    fn alerts_follow_tick_once_per_bar_and_close_frequency() {
        let source = "//@version=6\nindicator(\"T\")\n\
            alert(\"all\", alert.freq_all)\n\
            alert(\"once\", alert.freq_once_per_bar)\n\
            alert(\"close\", alert.freq_once_per_bar_close)";
        let mut controller = controller(source);
        let initial = controller.update(&[bar(0, 10.0)], None, 10_000);
        assert_eq!(initial.alerts.len(), 2);

        // The first run is a warm-up, never delivered: it leaves the once-per-bar slot free.
        let tick = controller.update(&[bar(0, 11.0)], None, 20_000);
        assert_eq!(tick.alerts.len(), 2);
        let tick = controller.update(&[bar(0, 11.5)], None, 30_000);
        assert_eq!(tick.alerts.len(), 1);
        assert_eq!(tick.alerts[0].frequency, AlertFrequency::All);

        let close = controller.update(&[bar(0, 12.0)], None, 60_000);
        assert_eq!(close.alerts.len(), 2);
        assert!(close.alerts.iter().any(|alert| {
            alert.frequency == AlertFrequency::OncePerBarClose && alert.is_confirmed
        }));
    }

    #[test]
    fn default_strategies_skip_ticks_but_run_on_close() {
        let mut controller =
            controller("//@version=6\nstrategy(\"T\", calc_on_every_tick = false)\nplot(close)");
        let tick = controller.update(&[bar(0, 10.0)], None, 10_000);
        assert!(tick.output.plots.is_empty());
        let close = controller.update(&[bar(0, 12.0)], None, 60_000);
        assert_eq!(close.output.plots[0].values.last(), Some(&Some(12.0)));
    }

    /// 60-second bars, `count` of them, all long closed by the time `AFTER` comes.
    fn history(count: i64) -> Vec<Kline> {
        (0..count)
            .map(|i| bar(i * 60_000, 10.0 + i as f64))
            .collect()
    }

    /// Ten minutes after the clock passed a late market's bar its values are still coming: it is
    /// a tick, not a closed bar, until the quarter hour is over.
    #[test]
    fn a_late_markets_bar_closes_when_its_data_gets_there() {
        let mut controller = ExecutionController::new(
            "//@version=6\nindicator(\"T\")\nplot(barstate.isconfirmed ? 1 : 0)",
            HashMap::new(),
            SymbolInfo {
                data_delay_ms: 900_000,
                ..SymbolInfo::default()
            },
            None,
            Limits::default(),
            &NoLibraries,
            None,
            None,
        )
        .expect("valid controller");
        let confirmed = |update: &ExecutionUpdate| update.output.plots[0].values.last().copied();

        let loaded = controller.update(&[bar(0, 10.0)], None, 660_000);
        assert_eq!(confirmed(&loaded), Some(Some(0.0)), "still forming");
        let later = controller.update(&[bar(0, 11.0)], None, 670_000);
        assert!(!later.rebuilt, "a tick, not another history");
        assert_eq!(confirmed(&later), Some(Some(0.0)));
        let done = controller.update(&[bar(0, 11.0)], None, 960_000);
        assert_eq!(confirmed(&done), Some(Some(1.0)));
    }

    /// A feed that corrects bars for a while after they closed: the script keeps what it saw,
    /// as it would on a chart left open, and nothing is replayed. Past the feed's settling time a
    /// different bar is a different history.
    #[test]
    fn a_late_correction_to_a_bar_not_yet_settled_is_not_new_history() {
        let mut controller =
            controller("//@version=6\nindicator(\"T\")\nalert(\"bar\", alert.freq_all)")
                .with_settle_delay(Some(120_000));
        let mut bars = history(3);
        controller.update(&bars, None, 150_000);
        // The next bar arrives, and with it other values for the two before the last.
        bars.push(bar(180_000, 13.0));
        bars[1].low -= 0.5;
        bars[2].low -= 0.5;
        let update = controller.update(&bars, None, 185_000);
        assert!(!update.rebuilt);
        // One for the bar that closed, one for the one that opened.
        assert_eq!(update.alerts.len(), 2);
        // A correction between two bars is no replay either, and no tick of the forming one.
        bars[2].low -= 0.5;
        let update = controller.update(&bars, None, 190_000);
        assert!(!update.rebuilt);
        assert!(update.alerts.is_empty());
        // The first bar closed over two minutes ago: that one is history.
        bars[0].low -= 0.5;
        assert!(controller.update(&bars, None, 200_000).rebuilt);
    }

    /// A price-based chart's bars built from the forming candle close at no set time, and one can
    /// be taken back: that is another series, not a late correction.
    #[test]
    fn a_retracted_constructed_bar_is_replayed() {
        let mut controller = controller("//@version=6\nindicator(\"T\")\nplot(close)");
        let mut bars = history(4);
        for forming in &mut bars[2..] {
            forming.close_time = degenview_bars::synthetic::UNCONFIRMED_CLOSE_TIME;
        }
        controller.update(&bars, None, 200_000);
        bars[2].close = 5.0;
        assert!(controller.update(&bars, None, 210_000).rebuilt);
    }

    /// A run's yearly growth is over the time it covers: of a bar still forming, what has passed.
    #[test]
    fn a_forming_bar_counts_as_far_as_the_market_has_got() {
        const DAY: i64 = 86_400_000;
        let mut controller = controller(
            "//@version=6\nstrategy(\"T\", initial_capital = 1000, default_qty_type = strategy.fixed, \
             default_qty_value = 1, calc_on_every_tick = true)\nif bar_index == 0\n    \
             strategy.entry(\"L\", strategy.long)",
        );
        let month = |index: i64, open: f64, close: f64| Kline {
            open_time: index * 30 * DAY,
            close_time: (index + 1) * 30 * DAY - 1,
            open,
            high: open.max(close),
            low: open.min(close),
            close,
            volume: 1.0,
        };
        let mut bars = vec![
            month(0, 100.0, 100.0),
            month(1, 100.0, 100.0),
            month(2, 100.0, 200.0),
            month(3, 200.0, 300.0),
        ];
        // One contract bought at 100 makes 200 on an account of 1000.
        let mut assert_growth = |bars: &mut [Kline], now: i64, days: f64| {
            // Something traded, or there is nothing to run.
            bars[3].volume += 1.0;
            let update = controller.update(bars, None, now);
            let risk = update.output.strategy.as_ref().expect("a strategy").risk;
            let growth = risk.annual_return.expect("over 30 days");
            assert!(
                (growth - (1.2_f64.powf(365.0 / days) - 1.0)).abs() < 1e-9,
                "{growth}"
            );
        };
        assert_growth(&mut bars, 91 * DAY, 91.0);
        assert_growth(&mut bars, 100 * DAY, 100.0);
        // A constructed bar closes at no set time.
        bars[3].close_time = degenview_bars::synthetic::UNCONFIRMED_CLOSE_TIME;
        assert_growth(&mut bars, 101 * DAY, 90.0);
        // Closed, it counts whole.
        bars[3].close_time = 120 * DAY - 1;
        assert_growth(&mut bars, 121 * DAY, 120.0);
    }

    const AFTER: i64 = 1_000_000_000;
    const FAILS_ON_THE_LAST_BAR: &str = "//@version=6\nindicator(\"T\")\nif barstate.islast\n    runtime.error(\"boom\")\nplot(close)";

    #[test]
    fn a_failure_is_still_reported_by_an_update_that_changes_nothing() {
        let mut controller = controller(FAILS_ON_THE_LAST_BAR);
        let bars = history(3);
        let first = controller.update(&bars, None, AFTER);
        assert_eq!(
            first.error.as_ref().map(|e| e.message.as_str()),
            Some("boom")
        );
        // The same bars again: nothing runs, and the script is still failing.
        let again = controller.update(&bars, None, AFTER);
        assert_eq!(
            again.error.as_ref().map(|e| e.message.as_str()),
            Some("boom")
        );
        let and_again = controller.update(&bars, None, AFTER);
        assert!(and_again.error.is_some());
    }

    #[test]
    fn a_failed_script_stays_stopped_and_keeps_the_bars_before_it() {
        let mut controller = controller(
            "//@version=6\nindicator(\"T\")\nif bar_index == 1\n    runtime.error(\"boom\")\nplot(close)",
        );
        let failed = controller.update(&history(2), None, AFTER);
        assert_eq!(
            failed.error.as_ref().map(|e| e.message.as_str()),
            Some("boom")
        );
        // The bar it failed on is not shown; the one before it is.
        assert_eq!(failed.output.bar_count, 1);
        assert_eq!(failed.output.plots[0].values, [Some(10.0)]);
        // Another closed bar arrives: the script does not run again, and it still says why.
        let next = controller.update(&history(3), None, AFTER);
        assert_eq!(
            next.error.as_ref().map(|e| e.message.as_str()),
            Some("boom")
        );
        assert_eq!(next.output.bar_count, 1);
        assert_eq!(next.output.plots[0].values, [Some(10.0)]);
        assert!(!next.rebuilt);
    }

    #[test]
    fn a_script_that_fails_on_a_live_tick_does_not_start_again() {
        let mut controller = controller(
            "//@version=6\nindicator(\"T\")\nif barstate.isrealtime and close > 12\n    runtime.error(\"late\")\nplot(close)",
        );
        let with_live = |close: f64| {
            let mut bars = history(3);
            bars.push(bar(3 * 60_000, close));
            bars
        };
        // Three closed bars, then a live one that is fine.
        let first = controller.update(&with_live(11.0), None, 200_000);
        assert!(first.error.is_none(), "{:?}", first.error);
        // A tick that makes it fail.
        let failed = controller.update(&with_live(13.0), None, 210_000);
        assert_eq!(
            failed.error.as_ref().map(|e| e.message.as_str()),
            Some("late")
        );
        assert_eq!(failed.output.bar_count, 3);
        // The price comes back, so the condition is false again, and then the bar closes: the
        // script stays stopped.
        let back = controller.update(&with_live(11.0), None, 220_000);
        assert_eq!(
            back.error.as_ref().map(|e| e.message.as_str()),
            Some("late")
        );
        let closed = controller.update(&with_live(11.0), None, 240_000);
        assert_eq!(
            closed.error.as_ref().map(|e| e.message.as_str()),
            Some("late")
        );
        assert_eq!(closed.output.bar_count, 3);
    }

    /// A new tick of the same forming bar is not new history: nothing is replayed, so nothing can
    /// start the stopped script again.
    fn assert_stays_stopped(controller: &mut ExecutionController, mut bars: Vec<Kline>, now: i64) {
        for tick in 0..2 {
            bars.last_mut().expect("forming bar").close += 0.1;
            let update = controller.update(&bars, None, now + tick);
            assert!(!update.rebuilt, "tick {tick}");
            assert!(update.error.is_some(), "tick {tick}");
            assert!(update.alerts.is_empty(), "tick {tick}");
        }
    }

    #[test]
    fn a_script_that_fails_when_a_live_bar_closes_does_not_start_again() {
        let mut controller = controller(
            "//@version=6\nindicator(\"T\")\nalert(\"hi\", alert.freq_all)\n\
            if barstate.isrealtime and barstate.isconfirmed\n    runtime.error(\"on close\")",
        );
        let mut bars = history(4);
        assert!(controller.update(&bars, None, 200_000).error.is_none());
        // The forming bar closes as the next one arrives.
        bars.push(bar(4 * 60_000, 14.0));
        assert!(controller.update(&bars, None, 250_000).error.is_some());
        assert_stays_stopped(&mut controller, bars, 260_000);
    }

    #[test]
    fn a_script_that_failed_on_history_is_not_replayed_by_a_live_tick() {
        let mut controller = controller(
            "//@version=6\nindicator(\"T\")\nif bar_index == 1\n    runtime.error(\"early\")",
        );
        let bars = history(4);
        assert!(controller.update(&bars, None, 200_000).error.is_some());
        assert_stays_stopped(&mut controller, bars, 210_000);
    }

    #[test]
    fn a_strategy_that_fails_when_a_live_bar_closes_does_not_start_again() {
        let mut controller = controller(
            "//@version=6\nstrategy(\"S\")\n\
            if barstate.isrealtime and barstate.isconfirmed\n    runtime.error(\"on close\")",
        );
        let mut bars = history(4);
        assert!(controller.update(&bars, None, 200_000).error.is_none());
        bars.push(bar(4 * 60_000, 14.0));
        // The close is the first realtime run: the strategy skips the ticks before it, and after
        // it, so only the standing error says it is stopped.
        assert!(controller.update(&bars, None, 250_000).error.is_some());
        assert_stays_stopped(&mut controller, bars, 260_000);
    }

    /// A live feed finishes a bar after the script has already run its close, and may do so once
    /// the next bar is forming. That is the same history.
    #[test]
    fn the_feed_finishing_a_closed_bar_does_not_start_a_stopped_script() {
        let mut controller = controller(
            "//@version=6\nindicator(\"T\")\n\
            if barstate.isrealtime and barstate.isconfirmed\n    runtime.error(\"on close\")",
        );
        let mut bars = history(4);
        assert!(controller.update(&bars, None, 200_000).error.is_none());
        assert!(controller.update(&bars, None, 250_000).error.is_some());
        let stopped = |controller: &mut ExecutionController, bars: &[Kline], now: i64| {
            let update = controller.update(bars, None, now);
            assert!(!update.rebuilt, "at {now}");
            assert!(update.error.is_some(), "at {now}");
        };
        bars[3].close += 0.1;
        stopped(&mut controller, &bars, 251_000);
        bars.push(bar(4 * 60_000, 14.0));
        stopped(&mut controller, &bars, 252_000);
        bars[3].close += 0.1;
        stopped(&mut controller, &bars, 253_000);

        // Older bars replaced: a new history, replayed from the start.
        bars[0].close += 1.0;
        let update = controller.update(&bars, None, 254_000);
        assert!(update.rebuilt);
        assert!(update.error.is_none(), "{:?}", update.error);
    }

    #[test]
    fn an_interrupted_replay_is_replayed_by_the_next_tick() {
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let mut controller = ExecutionController::new(
            "//@version=6\nindicator(\"T\")\nplot(close)",
            HashMap::new(),
            SymbolInfo::default(),
            None,
            Limits::default(),
            &NoLibraries,
            None,
            Some(Arc::clone(&cancel)),
        )
        .expect("valid controller");
        let mut bars = history(4);
        assert!(controller.update(&bars, None, 200_000).error.is_some());

        cancel.store(false, std::sync::atomic::Ordering::Release);
        bars[3].close += 0.1;
        let update = controller.update(&bars, None, 210_000);
        assert!(update.rebuilt, "a partial history takes no tick");
        assert!(update.error.is_none(), "{:?}", update.error);
        assert_eq!(update.output.bar_count, 4);
    }

    #[test]
    fn an_empty_snapshot_forgets_the_failure() {
        let mut controller = controller(FAILS_ON_THE_LAST_BAR);
        assert!(controller.update(&history(3), None, AFTER).error.is_some());
        assert!(controller.update(&[], None, AFTER).error.is_none());
        assert!(controller.update(&[], None, AFTER).error.is_none());
    }

    #[test]
    fn a_rebuild_replaces_the_standing_failure() {
        let mut controller = controller(
            "//@version=6\nindicator(\"T\")\nif barstate.islast and bar_index > 2\n    runtime.error(\"boom\")\nplot(close)",
        );
        // Three bars: the last has index 2, so the script is fine.
        assert!(controller.update(&history(3), None, AFTER).error.is_none());
        // Five bars is a different snapshot, rebuilt: the last bar fails now.
        assert!(controller.update(&history(5), None, AFTER).error.is_some());
        // Back to three bars: rebuilt, and fine again.
        assert!(controller.update(&history(3), None, AFTER).error.is_none());
    }

    /// Drawings, markers, alerts and (for a strategy) a fill that bar 2 produced; bar 3 does the same and
    /// then fails.
    const EFFECTS_BEFORE_THE_ERROR: &str = "//@version=6\nindicator(\"T\")\n\
        if bar_index >= 2\n    label.new(bar_index, close, \"x\")\n    line.new(bar_index, close, bar_index + 1, close)\n    alert(\"hi\", alert.freq_all)\n\
        plotshape(bar_index >= 2, style = shape.circle)\n\
        bgcolor(bar_index >= 2 ? color.red : na)\n\
        if bar_index == 3\n    runtime.error(\"boom\")\n\
        plot(close)";

    fn assert_only_bars_before_the_failure_are_left(update: &ExecutionUpdate) {
        let output = &update.output;
        assert_eq!(output.bar_count, 3);
        assert_eq!(output.labels.len(), 1, "labels");
        assert_eq!(output.lines.len(), 1, "lines");
        assert_eq!(output.alerts.len(), 1, "alerts");
        assert_eq!(output.markers[0].values, [false, false, true], "markers");
        assert_eq!(output.backgrounds[0].colors.len(), 3, "backgrounds");
        assert_eq!(output.plots[0].values.len(), 3, "plots");
    }

    #[test]
    fn a_failed_history_bar_leaves_none_of_its_effects_in_the_output() {
        let mut controller = controller(EFFECTS_BEFORE_THE_ERROR);
        let failed = controller.update(&history(5), None, AFTER);
        assert!(failed.error.is_some());
        assert_only_bars_before_the_failure_are_left(&failed);
    }

    #[test]
    fn a_closed_bar_that_fails_when_it_arrives_leaves_none_of_its_effects_in_the_output() {
        // The history is fine; the bar that arrives afterwards runs on its own, not in a replay.
        let mut controller = controller(EFFECTS_BEFORE_THE_ERROR);
        assert!(controller.update(&history(3), None, AFTER).error.is_none());
        let failed = controller.update(&history(4), None, AFTER);
        assert!(!failed.rebuilt);
        assert!(failed.error.is_some());
        assert_only_bars_before_the_failure_are_left(&failed);
    }

    #[test]
    fn a_fill_on_the_failing_bar_is_not_in_the_strategy_report() {
        // The order bar 2 places fills at the open of bar 3, before the script runs there and fails.
        let source = "//@version=6\nstrategy(\"S\")\n\
            if bar_index == 2\n    strategy.entry(\"L\", strategy.long)\n\
            if bar_index == 3\n    runtime.error(\"boom\")\n\
            plot(close)";
        let mut controller = controller(source);
        let failed = controller.update(&history(5), None, AFTER);
        assert!(failed.error.is_some());
        let report = failed.output.strategy.expect("a strategy report");
        assert!(report.open_trades.is_empty(), "{:?}", report.open_trades);
        assert_eq!(report.equity.len(), 3);
    }
    /// 15-minute candles of the symbol, from midnight to 4:30.
    struct Quarter;
    impl crate::runtime::support::SecurityDataProvider for Quarter {
        fn candles(&self, key: &crate::runtime::support::SecurityKey) -> Option<Vec<Kline>> {
            (key.interval == 900.0).then(|| {
                (0..19)
                    .map(|i| Kline {
                        open_time: i * 900_000,
                        close_time: i * 900_000 + 899_999,
                        open: 1.0,
                        high: 1.0,
                        low: 1.0,
                        close: 1.0,
                        volume: 1.0,
                    })
                    .collect()
            })
        }
    }

    #[test]
    fn a_live_bar_splits_a_finer_request_at_the_clock_the_app_passes() {
        // The app's update path (`now_ms`), not a hand-built session: 4:40 lies inside the live bar
        // 4:00-5:00, so of the 15m candles the 4:15 one is the last confirmed history one, and the
        // 4:30 one forming now the last and the realtime one (TradingView probe S2).
        let hour = 3_600_000;
        let mut controller = ExecutionController::new(
            "//@version=6\nindicator(\"T\")\n\
             plot(array.indexof(request.security_lower_tf(syminfo.tickerid, \"15\", barstate.islastconfirmedhistory ? 1.0 : 0.0), 1.0))\n\
             plot(array.indexof(request.security_lower_tf(syminfo.tickerid, \"15\", barstate.islast ? 1.0 : 0.0), 1.0))\n\
             plot(array.indexof(request.security_lower_tf(syminfo.tickerid, \"15\", barstate.isrealtime ? 1.0 : 0.0), 1.0))",
            HashMap::new(),
            SymbolInfo::default(),
            None,
            Limits::default(),
            &NoLibraries,
            Some(Box::new(Quarter)),
            None,
        )
        .expect("valid controller")
        .with_bar_seconds(3600.0);
        let bars: Vec<Kline> = (0..5)
            .map(|h| Kline {
                open_time: h * hour,
                close_time: h * hour + hour - 1,
                open: 1.0,
                high: 1.0,
                low: 1.0,
                close: 1.0,
                volume: 1.0,
            })
            .collect();
        let update = controller.update(&bars, None, 4 * hour + 40 * 60_000);
        let at = |plot: usize, bar: usize| update.output.plots[plot].values[bar];
        for plot in 0..3 {
            assert_eq!(at(plot, 3), Some(-1.0), "the last history bar, plot {plot}");
        }
        assert_eq!(at(0, 4), Some(1.0), "last confirmed history");
        assert_eq!(at(1, 4), Some(2.0), "last");
        assert_eq!(at(2, 4), Some(2.0), "realtime");
    }

    #[test]
    fn a_candle_still_forming_on_a_live_bar_is_not_confirmed() {
        // TradingView probe S4 (BTCUSDT 1h, 5m request, 13:07 in the bar opened at 13:00): the 13:00
        // candle read `54` (confirmed, last confirmed history), the forming 13:05 one `9` (last,
        // realtime, not confirmed). Here the 15m candles of the bar opened at 4:00, read at 4:40.
        let hour = 3_600_000;
        let mut controller = ExecutionController::new(
            "//@version=6\nindicator(\"T\")\n\
             plot(array.indexof(request.security_lower_tf(syminfo.tickerid, \"15\", barstate.isconfirmed ? 0.0 : 1.0), 1.0))\n\
             plot(array.size(request.security_lower_tf(syminfo.tickerid, \"15\", barstate.isconfirmed ? 0.0 : 1.0)))",
            HashMap::new(),
            SymbolInfo::default(),
            None,
            Limits::default(),
            &NoLibraries,
            Some(Box::new(Quarter)),
            None,
        )
        .expect("valid controller")
        .with_bar_seconds(3600.0);
        let bars: Vec<Kline> = (0..5)
            .map(|h| Kline {
                open_time: h * hour,
                close_time: h * hour + hour - 1,
                open: 1.0,
                high: 1.0,
                low: 1.0,
                close: 1.0,
                volume: 1.0,
            })
            .collect();
        let update = controller.update(&bars, None, 4 * hour + 40 * 60_000);
        let at = |plot: usize, bar: usize| update.output.plots[plot].values[bar];
        assert_eq!(
            at(0, 3),
            Some(-1.0),
            "every candle of a closed bar is confirmed"
        );
        assert_eq!(at(1, 4), Some(3.0), "4:00, 4:15 and the 4:30 one forming");
        assert_eq!(at(0, 4), Some(2.0), "only the forming one is unconfirmed");
    }

    #[test]
    fn a_finer_request_to_another_symbol_reads_the_intrabars_like_the_charts_own() {
        // TradingView probe S5 (a live BTCUSDT 1h bar at 13:18): ETHUSDT `"5"` reads the 13:15 candle
        // (`9`, forming) and, with `lookahead_on`, the 13:00 one, as the chart's own symbol does.
        // Here the 15m candles of "OTHER" under a 1h chart read at 4:40.
        let hour = 3_600_000;
        let mut controller = ExecutionController::new(
            "//@version=6\nindicator(\"T\")\n\
             plot(request.security(\"OTHER\", \"15\", time))\n\
             plot(request.security(\"OTHER\", \"15\", time, lookahead = barmerge.lookahead_on))\n\
             plot(request.security(\"OTHER\", \"15\", barstate.isconfirmed ? 1.0 : 0.0))",
            HashMap::new(),
            SymbolInfo::default(),
            None,
            Limits::default(),
            &NoLibraries,
            Some(Box::new(Quarter)),
            None,
        )
        .expect("valid controller")
        .with_bar_seconds(3600.0);
        let bars: Vec<Kline> = (0..5)
            .map(|h| Kline {
                open_time: h * hour,
                close_time: h * hour + hour - 1,
                open: 1.0,
                high: 1.0,
                low: 1.0,
                close: 1.0,
                volume: 1.0,
            })
            .collect();
        let update = controller.update(&bars, None, 4 * hour + 40 * 60_000);
        assert!(update.error.is_none(), "{:?}", update.error);
        let at = |plot: usize, bar: usize| update.output.plots[plot].values[bar];
        let quarter = 900_000.0;
        assert_eq!(
            at(0, 3),
            Some(3.0 * 3_600_000.0 + 3.0 * quarter),
            "history: the last"
        );
        assert_eq!(
            at(1, 3),
            Some(3.0 * 3_600_000.0),
            "history, lookahead_on: the first"
        );
        assert_eq!(
            at(0, 4),
            Some(4.0 * 3_600_000.0 + 2.0 * quarter),
            "live: the forming one"
        );
        assert_eq!(
            at(1, 4),
            Some(4.0 * 3_600_000.0),
            "live, lookahead_on: the first"
        );
        assert_eq!(at(2, 4), Some(0.0), "the forming candle is not confirmed");
    }

    /// Candles of the requested length from midnight to 12:00, for any symbol.
    struct Uniform;
    impl crate::runtime::support::SecurityDataProvider for Uniform {
        fn candles(&self, key: &crate::runtime::support::SecurityKey) -> Option<Vec<Kline>> {
            let step = (key.interval * 1000.0) as i64;
            Some(
                (0..43_200_000 / step)
                    .map(|i| Kline {
                        open_time: i * step,
                        close_time: i * step + step - 1,
                        open: 1.0,
                        high: 1.0,
                        low: 1.0,
                        close: 1.0,
                        volume: 1.0,
                    })
                    .collect(),
            )
        }
    }

    /// 15-minute candles up to 4:30 for the first ask, up to 4:45 for every later one: the provider
    /// of a live chart, whose newest candle opens between two asks.
    struct Growing(std::sync::atomic::AtomicUsize);
    impl crate::runtime::support::SecurityDataProvider for Growing {
        fn candles(&self, key: &crate::runtime::support::SecurityKey) -> Option<Vec<Kline>> {
            if key.interval != 900.0 {
                return None;
            }
            let asked = self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let count = if asked == 0 { 19 } else { 20 };
            Some(
                (0..count)
                    .map(|i| Kline {
                        open_time: i * 900_000,
                        close_time: i * 900_000 + 899_999,
                        open: 1.0,
                        high: 1.0,
                        low: 1.0,
                        close: 1.0,
                        volume: 1.0,
                    })
                    .collect(),
            )
        }
    }

    #[test]
    fn a_live_bars_intrabars_grow_as_candles_open_after_the_series_was_fetched() {
        // Real window, BTCUSDT 5m with a "1" request at 14:20: a bar that opened after the run began
        // read an empty list, and the live bar's list never grew. TradingView counts the candles as
        // they open.
        let hour = 3_600_000;
        let mut controller = ExecutionController::new(
            "//@version=6\nindicator(\"T\")\n\
             plot(array.size(request.security_lower_tf(syminfo.tickerid, \"15\", close)))",
            HashMap::new(),
            SymbolInfo::default(),
            None,
            Limits::default(),
            &NoLibraries,
            Some(Box::new(Growing(std::sync::atomic::AtomicUsize::new(0)))),
            None,
        )
        .expect("valid controller")
        .with_bar_seconds(3600.0);
        let mut bars: Vec<Kline> = (0..5)
            .map(|h| Kline {
                open_time: h * hour,
                close_time: h * hour + hour - 1,
                open: 1.0,
                high: 1.0,
                low: 1.0,
                close: 1.0,
                volume: 1.0,
            })
            .collect();
        let update = controller.update(&bars, None, 4 * hour + 40 * 60_000);
        assert_eq!(
            update.output.plots[0].values.last(),
            Some(&Some(3.0)),
            "4:00, 4:15 and 4:30 at the load"
        );
        // 4:50: the 4:45 candle has opened, the bar's price has moved, and the series is old enough.
        controller.session.security_live_refresh = std::time::Duration::ZERO;
        bars[4].close = 2.0;
        let update = controller.update(&bars, None, 4 * hour + 50 * 60_000);
        assert_eq!(
            update.output.plots[0].values.last(),
            Some(&Some(4.0)),
            "the candle that opened since is counted"
        );
    }

    #[test]
    fn gaps_on_gives_a_bar_its_value_where_the_candle_closes_or_with_lookahead_where_it_opens() {
        // TradingView probe S6b (BTCUSDT 1h live at 13:31, a 120 request, own symbol and ETHUSDT
        // alike): with `gaps_on` the value sits on the last chart bar of the candle, the live bar's
        // being the developing candle's; with `gaps_on` and `lookahead_on` on the first chart bar.
        let hour = 3_600_000;
        let bars: Vec<Kline> = (0..6)
            .map(|h| Kline {
                open_time: h * hour,
                close_time: h * hour + hour - 1,
                open: 1.0,
                high: 1.0,
                low: 1.0,
                close: 1.0,
                volume: 1.0,
            })
            .collect();
        for symbol in ["syminfo.tickerid", "\"OTHER\""] {
            let source = format!(
                "//@version=6\nindicator(\"T\")\n\
                 plot(request.security({symbol}, \"120\", time, gaps = barmerge.gaps_on))\n\
                 plot(request.security({symbol}, \"120\", time, gaps = barmerge.gaps_on, lookahead = barmerge.lookahead_on))"
            );
            let mut controller = ExecutionController::new(
                &source,
                HashMap::new(),
                SymbolInfo::default(),
                None,
                Limits::default(),
                &NoLibraries,
                Some(Box::new(Uniform)),
                None,
            )
            .expect("valid controller")
            .with_bar_seconds(3600.0);
            // 5:40: the bar opened at 5:00 is live and the last of the candle 4:00-6:00.
            let update = controller.update(&bars, None, 5 * hour + 40 * 60_000);
            assert!(update.error.is_none(), "{symbol}: {:?}", update.error);
            let plotted =
                |plot: usize| -> Vec<Option<f64>> { update.output.plots[plot].values.clone() };
            let two = 2.0 * hour as f64;
            assert_eq!(
                plotted(0),
                [None, Some(0.0), None, Some(two), None, Some(2.0 * two)],
                "{symbol}: the closing bar, the live one included"
            );
            assert_eq!(
                plotted(1),
                [Some(0.0), None, Some(two), None, Some(2.0 * two), None],
                "{symbol}, lookahead_on: the opening bar"
            );
        }
    }

    const HOUR: i64 = 3_600_000;

    fn hours(count: i64) -> Vec<Kline> {
        (0..count)
            .map(|h| Kline {
                close_time: h * HOUR + HOUR - 1,
                ..bar(h * HOUR, h as f64)
            })
            .collect()
    }

    /// Hourly candles closing at their hour number, only as far as the chart reaches, as the app's
    /// provider answers during a bar replay.
    struct UpToTheChart;
    impl crate::runtime::support::SecurityDataProvider for UpToTheChart {
        fn candles(&self, _key: &crate::runtime::support::SecurityKey) -> Option<Vec<Kline>> {
            None
        }

        fn candles_over(
            &self,
            _key: &crate::runtime::support::SecurityKey,
            chart: crate::runtime::support::ChartSpan,
        ) -> Option<Vec<Kline>> {
            Some(hours(chart.end_ms / HOUR))
        }
    }

    #[test]
    fn a_requested_series_grows_as_history_bars_are_added_one_at_a_time() {
        // A bar replay: each step adds one history bar, applied without a rebuild.
        let mut controller = ExecutionController::new(
            "//@version=6\nindicator(\"T\")\n\
             plot(request.security(\"OTHER\", \"60\", close))\n\
             plot(array.size(request.security_lower_tf(\"OTHER\", \"60\", close)))\n\
             plot(array.sum(request.security_lower_tf(\"OTHER\", \"60\", barstate.isconfirmed ? 1.0 : 0.0)))",
            HashMap::new(),
            SymbolInfo::default(),
            None,
            Limits::default(),
            &NoLibraries,
            Some(Box::new(UpToTheChart)),
            None,
        )
        .expect("valid controller")
        .with_bar_seconds(3600.0);
        let mut update = controller.update(&hours(11), None, AFTER);
        for count in 12..=14 {
            update = controller.update(&hours(count), None, AFTER);
            assert!(!update.rebuilt);
        }
        assert!(update.error.is_none(), "{:?}", update.error);
        let last = |plot: usize| update.output.plots[plot].values[10..].to_vec();
        assert_eq!(last(0), [Some(10.0), Some(11.0), Some(12.0), Some(13.0)]);
        assert_eq!(last(1), [Some(1.0); 4]);
        assert_eq!(last(2), [Some(1.0); 4], "an added history bar is confirmed");
    }

    /// Daily candles closing at 100, 101, ..., as far as the chart reaches; counts the asks, and
    /// fails the one numbered `failing`.
    struct Days {
        asked: Arc<std::sync::atomic::AtomicUsize>,
        failing: Option<usize>,
    }
    impl crate::runtime::support::SecurityDataProvider for Days {
        fn candles(&self, _key: &crate::runtime::support::SecurityKey) -> Option<Vec<Kline>> {
            None
        }

        fn candles_over(
            &self,
            _key: &crate::runtime::support::SecurityKey,
            chart: crate::runtime::support::ChartSpan,
        ) -> Option<Vec<Kline>> {
            let asked = self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let day = 24 * HOUR;
            (self.failing != Some(asked)).then(|| {
                (0..(chart.end_ms + day - 1) / day)
                    .map(|index| Kline {
                        close_time: (index + 1) * day - 1,
                        ..bar(index * day, 100.0 + index as f64)
                    })
                    .collect()
            })
        }
    }

    fn daily_on_hourly(days: Days) -> ExecutionController {
        ExecutionController::new(
            "//@version=6\nindicator(\"T\")\n\
             plot(request.security(\"OTHER\", \"1D\", close))\n\
             plot(request.security(\"OTHER\", \"1D\", close, lookahead = barmerge.lookahead_on))",
            HashMap::new(),
            SymbolInfo::default(),
            None,
            Limits::default(),
            &NoLibraries,
            Some(Box::new(days)),
            None,
        )
        .expect("valid controller")
        .with_bar_seconds(3600.0)
    }

    /// Loads hours 0 to 21 and steps to hour `last`, one bar at a time.
    fn stepped_to(controller: &mut ExecutionController, last: i64) -> ExecutionUpdate {
        let mut update = controller.update(&hours(22), None, AFTER);
        for count in 23..=last + 1 {
            update = controller.update(&hours(count), None, AFTER);
            assert!(!update.rebuilt);
        }
        assert!(update.error.is_none(), "{:?}", update.error);
        update
    }

    #[test]
    fn a_higher_timeframe_series_is_asked_for_again_only_past_its_newest_candle() {
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut controller = daily_on_hourly(Days {
            asked: asked.clone(),
            failing: None,
        });
        let update = stepped_to(&mut controller, 25);
        let last = |plot: usize| update.output.plots[plot].values[21..].to_vec();
        assert_eq!(
            last(0),
            [None, None, Some(100.0), Some(100.0), Some(100.0)],
            "a day's close from the bar that closes it"
        );
        assert_eq!(
            last(1),
            [
                Some(100.0),
                Some(100.0),
                Some(100.0),
                Some(101.0),
                Some(101.0)
            ],
            "lookahead_on: the whole day's, as TradingView's Bar Replay shows it"
        );
        assert_eq!(
            asked.load(std::sync::atomic::Ordering::SeqCst),
            3,
            "the load, the hour that closes the first day, and the first of the second"
        );
    }

    #[test]
    fn a_series_that_could_not_be_extended_is_kept_and_asked_for_again() {
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut controller = daily_on_hourly(Days {
            asked: asked.clone(),
            failing: Some(1),
        });
        // Hour 23 closes the first day, and the ask for it fails.
        let update = stepped_to(&mut controller, 24);
        assert_eq!(update.output.plots[1].values[24], Some(100.0), "kept");
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 2);
        controller.session.security_retry_after = std::time::Duration::ZERO;
        let update = controller.update(&hours(26), None, AFTER);
        assert_eq!(
            update.output.plots[1].values[25],
            Some(101.0),
            "asked again"
        );
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 3);
    }

    /// One hourly request of "OTHER" over a chart stepped from 11 bars to 15, one at a time: the
    /// values of the stepped bars.
    fn stepped(
        timeframe: &str,
        provider: Box<dyn crate::runtime::support::SecurityDataProvider>,
    ) -> Vec<Option<f64>> {
        stepping(timeframe, provider).1
    }

    /// [`stepped`], with the controller to step further.
    fn stepping(
        timeframe: &str,
        provider: Box<dyn crate::runtime::support::SecurityDataProvider>,
    ) -> (ExecutionController, Vec<Option<f64>>) {
        let mut controller = ExecutionController::new(
            &format!(
                "//@version=6\nindicator(\"T\")\n\
                 plot(request.security(\"OTHER\", \"{timeframe}\", close))"
            ),
            HashMap::new(),
            SymbolInfo::default(),
            None,
            Limits::default(),
            &NoLibraries,
            Some(provider),
            None,
        )
        .expect("valid controller")
        .with_bar_seconds(3600.0);
        let mut update = controller.update(&hours(11), None, AFTER);
        for count in 12..=15 {
            update = controller.update(&hours(count), None, AFTER);
            assert!(!update.rebuilt);
        }
        assert!(update.error.is_none(), "{:?}", update.error);
        let values = update.output.plots[0].values[10..].to_vec();
        (controller, values)
    }

    /// 5h candles folded from the hours the chart reaches, so the newest is only half formed.
    struct FoldedToTheChart;
    impl crate::runtime::support::SecurityDataProvider for FoldedToTheChart {
        fn candles(&self, _key: &crate::runtime::support::SecurityKey) -> Option<Vec<Kline>> {
            None
        }

        fn candles_over(
            &self,
            _key: &crate::runtime::support::SecurityKey,
            chart: crate::runtime::support::ChartSpan,
        ) -> Option<Vec<Kline>> {
            let reached = chart.end_ms / HOUR;
            let candle = |first: i64| Kline {
                close_time: (first + 5) * HOUR - 1,
                ..bar(first * HOUR, (reached.min(first + 5) - 1) as f64)
            };
            Some((0..reached).step_by(5).map(candle).collect())
        }
    }

    #[test]
    fn a_half_formed_candle_is_asked_for_again_on_the_bar_that_closes_it() {
        // The chart opens inside the third bucket; its last bar, hour 14, closes it.
        assert_eq!(
            stepped("300", Box::new(FoldedToTheChart)),
            [Some(9.0), Some(9.0), Some(9.0), Some(9.0), Some(14.0)]
        );
    }

    /// [`FoldedToTheChart`], not answering the second time it is asked.
    struct FailsTheSecondAsk(std::sync::atomic::AtomicUsize);
    impl crate::runtime::support::SecurityDataProvider for FailsTheSecondAsk {
        fn candles(&self, _key: &crate::runtime::support::SecurityKey) -> Option<Vec<Kline>> {
            None
        }

        fn candles_over(
            &self,
            key: &crate::runtime::support::SecurityKey,
            chart: crate::runtime::support::ChartSpan,
        ) -> Option<Vec<Kline>> {
            if self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 1 {
                return None;
            }
            FoldedToTheChart.candles_over(key, chart)
        }
    }

    #[test]
    fn a_half_formed_candle_is_not_committed_when_it_cannot_be_asked_for_again() {
        // The ask on hour 14, which closes the third bucket, fails: its half-formed candle is not
        // the bucket's close.
        let (mut controller, values) =
            stepping("300", Box::new(FailsTheSecondAsk(Default::default())));
        assert_eq!(values, [Some(9.0); 5]);
        controller.session.security_retry_after = std::time::Duration::ZERO;
        let update = controller.update(&hours(16), None, AFTER);
        assert_eq!(update.output.plots[0].values[15], Some(14.0), "once it is");
    }

    /// Only the newest three hourly candles the chart reaches.
    struct NewestThree;
    impl crate::runtime::support::SecurityDataProvider for NewestThree {
        fn candles(&self, _key: &crate::runtime::support::SecurityKey) -> Option<Vec<Kline>> {
            None
        }

        fn candles_over(
            &self,
            _key: &crate::runtime::support::SecurityKey,
            chart: crate::runtime::support::ChartSpan,
        ) -> Option<Vec<Kline>> {
            let all = hours(chart.end_ms / HOUR);
            Some(all[all.len().saturating_sub(3)..].to_vec())
        }
    }

    #[test]
    fn a_series_whose_oldest_candle_drops_out_still_moves_on() {
        assert_eq!(
            stepped("60", Box::new(NewestThree)),
            [Some(10.0), Some(11.0), Some(12.0), Some(13.0), Some(14.0)]
        );
    }

    /// Says when a replay starts and ends, and what is asked for between.
    struct Telling(Arc<std::sync::Mutex<Vec<&'static str>>>);
    impl crate::runtime::support::SecurityDataProvider for Telling {
        fn candles(&self, _key: &crate::runtime::support::SecurityKey) -> Option<Vec<Kline>> {
            self.0.lock().unwrap().push("ask");
            Some(hours(20))
        }

        fn replay_started(&self) {
            self.0.lock().unwrap().push("started");
        }

        fn replay_finished(&self) {
            self.0.lock().unwrap().push("finished");
        }
    }

    #[test]
    fn a_replay_tells_the_provider_what_it_reads_and_a_tick_does_not() {
        let said = Arc::default();
        let provider = Box::new(Telling(Arc::clone(&said)));
        let (mut controller, _) = stepping("60", provider);
        let heard = std::mem::take(&mut *said.lock().unwrap());
        assert_eq!(heard.first(), Some(&"started"));
        let finished = heard.iter().position(|word| *word == "finished");
        let finished = finished.expect("the first run is a replay");
        assert!(heard[..finished].contains(&"ask"));
        assert!(heard[finished + 1..].iter().all(|word| *word == "ask"));

        // Another history: the run starts over.
        said.lock().unwrap().clear();
        let mut other = hours(18);
        other[0].close += 1.0;
        controller.update(&other, None, AFTER);
        let heard = said.lock().unwrap().clone();
        assert_eq!(heard, ["started", "ask", "finished"]);
    }

    /// A minute chart on a feed that settles its bars 30 seconds after their close.
    fn alerting(source: &str) -> ExecutionController {
        controller(source).with_settle_delay(Some(30_000))
    }

    fn closes(alerts: &[AlertEvent]) -> Vec<i64> {
        alerts
            .iter()
            .filter(|alert| alert.frequency == AlertFrequency::OncePerBarClose)
            .map(|alert| {
                assert!(alert.is_realtime && alert.is_confirmed);
                alert.time
            })
            .collect()
    }

    const ON_CLOSE: &str =
        "//@version=6\nindicator(\"T\")\nalert(str.tostring(close), alert.freq_once_per_bar_close)";

    /// The alert market cuts a full window back by a page as a bar arrives. That is the window
    /// moving on, not another history: the bar the arrival closes still says so.
    #[test]
    fn a_window_cut_back_as_a_bar_arrives_still_delivers_that_bars_close() {
        let mut controller = alerting(ON_CLOSE);
        let mut bars = history(10);
        assert!(
            controller
                .update_alerts(&bars, 590_000, None, false)
                .is_empty()
        );
        bars.push(bar(600_000, 20.0));
        let cut = &bars[4..];
        let alerts = controller.update_alerts(cut, 605_000, None, false);
        assert_eq!(closes(&alerts), [540_000]);
        assert_eq!(alerts[0].message, "19");
        // The run started again on the cut window, silently, and goes on taking ticks.
        let mut ticked = cut.to_vec();
        ticked.last_mut().unwrap().close = 21.0;
        let update = controller.update(&ticked, None, 610_000);
        assert!(!update.rebuilt);
        assert!(update.alerts.is_empty());
    }

    /// The forming bar's tick in a warm-up is discarded; it must not use up the bar's
    /// once-per-bar slot, or `alert()` stays silent for the rest of the bar.
    #[test]
    fn alert_once_per_bar_fires_on_the_tick_after_a_warm_up() {
        let mut controller = alerting("//@version=6\nindicator(\"T\")\nalert(\"x\")");
        let mut bars = history(5);
        assert!(
            controller
                .update_alerts(&bars, 250_000, None, false)
                .is_empty()
        );
        bars[4].close += 1.0;
        let alerts = controller.update_alerts(&bars, 251_000, None, false);
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].frequency, AlertFrequency::OncePerBar);
        bars[4].close += 1.0;
        assert!(
            controller
                .update_alerts(&bars, 252_000, None, false)
                .is_empty()
        );
        // A restatement warms up again in the same bar: the slot is free again too. The store's
        // claim keeps a second delivery for the same bar from going out.
        assert!(
            controller
                .update_alerts(&bars, 253_000, None, true)
                .is_empty()
        );
        bars[4].close += 1.0;
        assert_eq!(
            controller.update_alerts(&bars, 254_000, None, false).len(),
            1
        );
    }

    /// The clock says the bar has closed, the data does not reach that far (the machine woke, the
    /// first answer is still out): the bar is not closed on the values from before.
    #[test]
    fn a_bar_does_not_close_on_data_older_than_its_close() {
        let mut controller = alerting(ON_CLOSE);
        let mut bars = history(5);
        let as_of = Some(250_000);
        assert!(
            controller
                .update_alerts(&bars, 250_000, as_of, false)
                .is_empty()
        );
        assert!(
            controller
                .update_alerts(&bars, 400_000, as_of, false)
                .is_empty()
        );
        assert!(
            controller
                .update_alerts(&bars, 401_000, as_of, false)
                .is_empty()
        );
        // The answer asked for after the close arrives, with the bar as it ended.
        bars[4].close = 99.0;
        let alerts = controller.update_alerts(&bars, 402_000, Some(401_000), false);
        assert_eq!(closes(&alerts), [240_000]);
        assert_eq!(alerts[0].message, "99");
    }

    /// After a sleep the run did not follow the feed: a close that only shows up then is old
    /// news, caught up silently.
    #[test]
    fn a_close_that_shows_up_only_after_a_sleep_is_caught_up_silently() {
        let mut controller = alerting(ON_CLOSE);
        let mut bars = history(5);
        assert!(
            controller
                .update_alerts(&bars, 250_000, Some(250_000), false)
                .is_empty()
        );
        let woke = 250_000 + 8 * HOUR;
        assert!(
            controller
                .update_alerts(&bars, woke, Some(250_000), false)
                .is_empty()
        );
        bars[4].close = 99.0;
        bars.push(bar(300_000, 30.0));
        let update = controller.update(&bars, None, woke + 1_000);
        assert!(!update.rebuilt, "the bars still continue the ones seen");
        assert!(closes(&update.alerts).is_empty());
    }

    /// A slow poll sees several new bars at once: each that closed meanwhile is run as a close,
    /// once, rather than the run starting over and saying nothing.
    #[test]
    fn several_new_bars_at_once_deliver_each_close_once() {
        let mut controller = alerting(ON_CLOSE);
        let mut bars = history(5);
        assert!(
            controller
                .update_alerts(&bars, 250_000, None, false)
                .is_empty()
        );
        bars.extend([bar(300_000, 30.0), bar(360_000, 31.0), bar(420_000, 32.0)]);
        let update = controller.update(&bars, None, 430_000);
        assert!(!update.rebuilt);
        assert_eq!(closes(&update.alerts), [240_000, 300_000, 360_000]);
        assert_eq!(update.output.bar_count, 8);
        assert!(
            controller
                .update_alerts(&bars, 431_000, None, false)
                .is_empty()
        );
        // The newest closes, with no next bar yet: once more, and only once.
        let closed = controller.update_alerts(&bars, 515_000, None, false);
        assert_eq!(closes(&closed), [420_000]);
        assert!(
            controller
                .update_alerts(&bars, 516_000, None, false)
                .is_empty()
        );
    }

    /// A bar that closed longer ago than the catch-up reaches (a feed that stalled for a while)
    /// is caught up as history.
    #[test]
    fn bars_that_closed_long_before_they_arrived_are_caught_up_as_history() {
        let mut controller = alerting(ON_CLOSE);
        let mut bars = history(5);
        let mut now = 250_000;
        assert!(controller.update_alerts(&bars, now, None, false).is_empty());
        // The run keeps polling while the feed sends nothing new.
        while now < 250_000 + 20 * 60_000 {
            now += 60_000;
            controller.update_alerts(&bars, now, Some(250_000), false);
        }
        let last = bars.last().unwrap().open_time;
        bars.extend((1..=19).map(|i| bar(last + i * 60_000, 40.0)));
        let update = controller.update(&bars, None, now + 1_000);
        assert!(!update.rebuilt);
        let delivered = closes(&update.alerts);
        assert!(!delivered.is_empty());
        assert!(
            delivered
                .iter()
                .all(|time| now - (time + 60_000) <= CATCH_UP_MS + 30_000),
            "{delivered:?}"
        );
        assert!(!delivered.contains(&240_000), "{delivered:?}");
    }
}
